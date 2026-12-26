//! SH: the photo library's floating box: a small window above every tab, the programs docked in
//! them too (windows of their own over SH's, so nothing SH draws itself shows there). A picture
//! dragged onto it, from a web page, a program or a folder, goes into the library ("Kho Ảnh"),
//! whether its tab is open or not. A press on it opens that tab, a drag moves it, and its menu
//! takes a copied picture, for programs a picture can't be dragged out of.
//!
//! It has a thread of its own: a source that is slow to hand over a picture holds up the box, never
//! SH's windows.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_WORDBREAK, DeleteDC,
    DeleteObject, DrawTextW, FW_NORMAL, FW_SEMIBOLD, GdiFlush, GetMonitorInfoW, HBITMAP, HDC,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow, OUT_DEFAULT_PRECIS,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    CF_DIB, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget,
    OleGetClipboard, RegisterDragDrop,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GWL_STYLE, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, HWND_TOPMOST, IDC_HAND, KillTimer, LoadCursorW, MA_NOACTIVATE, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WM_APP, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{HSTRING, Owned, PCWSTR, w};

use crate::photo_add::{Added, Picture, add, is_picture, pictures};
use crate::types::OpProgress;
use crate::windows::brave_dock::{DockApp, set_photos_exe};
use crate::windows::virtual_drop::{
    ComThread, VirtualDrop, bytes_of, listed_files, query, registered,
};

/// What the box says; the app gives the words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Says {
    /// On the small box.
    Name,
    /// With something dragged over it.
    Drop,
    /// Pictures on their way: how many are done, of how many (0 while they are read).
    Saving(usize, usize),
    /// How many are new in the library, were in it already, and couldn't be taken, with why.
    Done(usize, usize, usize, String),
    /// Nothing in the drop or the copy was a picture.
    NoPicture,
    /// The library doesn't start or answer.
    NoLibrary,
    /// The library is from before it took pictures from outside.
    OldLibrary,
    /// Its menu's lines.
    MenuOpen,
    /// Takes the copied picture.
    MenuPaste,
    /// Puts the box away.
    MenuHide,
}

/// What the user did with the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxEvent {
    /// Pressed: the library's tab, please.
    Open,
    /// Moved: its left and top on the screen.
    Moved(i32, i32),
    /// Put away from its menu.
    Hide,
}

const CLASS: PCWSTR = w!("SHPhotoBox");
/// A change of what it says, from another thread.
const WM_SAYS: u32 = WM_APP + 1;
/// Looks whether it should be in sight.
const LOOK: usize = 1;
const LOOK_EVERY: u32 = 600;
/// The last word goes and the box is small again.
const REST: usize = 2;
/// Its sizes, at 100 %.
const SMALL: (i32, i32) = (64, 64);
const LARGE: (i32, i32) = (232, 140);
/// Drawn this much larger and brought down, for smooth letters on any background.
const FINER: i32 = 3;
/// How far the mouse goes before a press is a move.
const SLACK: i32 = 5;
/// Looks between two searches for the program on this computer's drives.
const SEARCH_EVERY: u32 = 500;
/// How many pictures are sent at a time (as the library's own page does).
const AT_A_TIME: usize = 3;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static WANTED: AtomicBool = AtomicBool::new(false);
static SAYS: Mutex<Option<Says>> = Mutex::new(None);
/// Drops being taken.
static BUSY: AtomicUsize = AtomicUsize::new(0);

struct State {
    words: fn(&Says) -> String,
    events: flume::Sender<BoxEvent>,
    /// The small box's left and top; `None` until it was first shown.
    at: Option<(i32, i32)>,
    /// The program is on this computer.
    found: bool,
    looks: u32,
    shown: bool,
    /// Something is dragged over it.
    hot: bool,
    says: Option<Says>,
    /// A press: where the mouse and the box were, and whether it moved since.
    press: Option<(POINT, (i32, i32), bool)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Shows the box (where `at` says, else beside the right edge) or puts it away. The first call
/// that shows it gives what the user does with it.
pub fn show(
    on: bool,
    at: Option<(i32, i32)>,
    words: fn(&Says) -> String,
) -> Option<flume::Receiver<BoxEvent>> {
    static STARTED: AtomicBool = AtomicBool::new(false);
    WANTED.store(on, Ordering::Relaxed);
    if !on || STARTED.swap(true, Ordering::Relaxed) {
        // It looks by itself; sooner is nicer.
        post(WM_TIMER, LOOK);
        return None;
    }
    let (events, received) = flume::unbounded();
    std::thread::Builder::new()
        .name("photo-box".into())
        .spawn(move || run(at, words, events))
        .inspect_err(|e| log::warn!("photo box: no thread: {e}"))
        .ok()?;
    Some(received)
}

/// Whether `window` is the box.
pub fn is_box(window: isize) -> bool {
    window != 0 && window == WINDOW.load(Ordering::Relaxed)
}

fn post(message: u32, word: usize) {
    let window = WINDOW.load(Ordering::Relaxed);
    if window != 0 {
        // SAFETY: a posted message; a window gone meanwhile is an error, ignored.
        let _ = unsafe { PostMessageW(Some(hwnd(window)), message, WPARAM(word), LPARAM(0)) };
    }
}

const fn hwnd(window: isize) -> HWND {
    HWND(window as *mut _)
}

fn run(at: Option<(i32, i32)>, words: fn(&Says) -> String, events: flume::Sender<BoxEvent>) {
    let _ole = ComThread::ole();
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            words,
            events,
            at,
            found: false,
            looks: 0,
            shown: false,
            hot: false,
            says: None,
            press: None,
        });
    });
    let window = match create() {
        Ok(window) => window,
        Err(e) => {
            log::warn!("photo box: no window: {e}");
            return;
        }
    };
    WINDOW.store(window.0 as isize, Ordering::Relaxed);
    let target: IDropTarget = Target.into();
    // SAFETY: OLE is set up on this thread, which owns the window; the window lives as long as SH.
    if let Err(e) = unsafe { RegisterDragDrop(window, &target) } {
        log::warn!("photo box: takes no drops: {e}");
    }
    look(window);
    // SAFETY: a timer of a window of this thread.
    unsafe { SetTimer(Some(window), LOOK, LOOK_EVERY, None) };
    let mut msg = MSG::default();
    // SAFETY: the message loop of this thread, with a valid out pointer.
    while unsafe { GetMessageW(&raw mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: the message GetMessageW filled.
        let _ = unsafe { TranslateMessage(&raw const msg) };
        // SAFETY: the message GetMessageW filled.
        unsafe { DispatchMessageW(&raw const msg) };
    }
}

fn create() -> windows::core::Result<HWND> {
    // SAFETY: this program's own module.
    let module = unsafe { GetModuleHandleW(None) }?;
    // SAFETY: a cursor of the system's.
    let cursor = unsafe { LoadCursorW(None, IDC_HAND) }?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        hInstance: module.into(),
        lpszClassName: CLASS,
        hCursor: cursor,
        ..Default::default()
    };
    // SAFETY: a filled class, its name a static string.
    unsafe { RegisterClassW(&raw const class) };
    // An owner, never shown: without one the box, in front of all, passes for SH's main window
    // with programs that look for it.
    // SAFETY: a class of the system's; no pointers are passed on.
    let owner = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Static"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
    }?;
    // No title: SH's own windows are told by theirs (`taskbar::in_sight`).
    // SAFETY: the class registered above; no pointers are passed on.
    unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            None,
            WS_POPUP,
            0,
            0,
            SMALL.0,
            SMALL.1,
            Some(owner),
            None,
            Some(module.into()),
            None,
        )
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if wparam.0 == LOOK => look(window),
        WM_TIMER if wparam.0 == REST => {
            // SAFETY: a timer of this window.
            let _ = unsafe { KillTimer(Some(window), REST) };
            if BUSY.load(Ordering::Relaxed) == 0 {
                with(|s| s.says = None);
                draw(window);
            }
        }
        WM_SAYS => {
            let said = SAYS.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(said) = said {
                say(window, said);
            }
        }
        WM_LBUTTONDOWN => {
            let mouse = cursor();
            with(|s| s.press = s.at.map(|at| (mouse, at, false)));
            // SAFETY: a window of this thread.
            unsafe { SetCapture(window) };
        }
        WM_MOUSEMOVE => {
            let mouse = cursor();
            let moved = with(|s| {
                let (from, at, moved) = s.press.as_mut()?;
                let by = (mouse.x - from.x, mouse.y - from.y);
                *moved |= by.0.abs() > SLACK || by.1.abs() > SLACK;
                if *moved {
                    s.at = Some((at.0 + by.0, at.1 + by.1));
                }
                moved.then_some(())
            });
            if moved.flatten().is_some() {
                draw(window);
            }
        }
        WM_LBUTTONUP => {
            let press = with(|s| s.press.take()).flatten();
            // SAFETY: gives back the capture taken on the press.
            let _ = unsafe { ReleaseCapture() };
            if let Some((.., moved)) = press {
                with(|s| {
                    let event = match s.at {
                        Some((x, y)) if moved => BoxEvent::Moved(x, y),
                        _ => BoxEvent::Open,
                    };
                    let _ = s.events.send(event);
                });
            }
        }
        // Another window took the mouse in the middle of a press.
        WM_CAPTURECHANGED => {
            with(|s| s.press = None);
        }
        WM_RBUTTONUP => menu(window),
        // SAFETY: the message's own arguments, passed on.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn cursor() -> POINT {
    let mut at = POINT::default();
    // SAFETY: a plain query with a valid out pointer.
    let _ = unsafe { GetCursorPos(&raw mut at) };
    at
}

/// The box is in sight while SH has a window that is, the program is on this computer, and
/// nothing fills the screen (a film, a game, slides).
fn look(window: HWND) {
    let wanted = WANTED.load(Ordering::Relaxed);
    let search = with(|s| {
        let search = wanted && !s.found && s.looks.is_multiple_of(SEARCH_EVERY);
        if wanted && !s.found {
            s.looks = s.looks.wrapping_add(1);
        }
        search
    });
    if search == Some(true) {
        let found = DockApp::Photos.exe().is_some();
        with(|s| s.found = found);
    }
    let want =
        wanted && with(|s| s.found) == Some(true) && super::taskbar::in_sight() && !screen_filled();
    let Some(shown) = with(|s| std::mem::replace(&mut s.shown, want)) else {
        return;
    };
    if want {
        // Drawn again where a screen went or changed its size; else nothing changes.
        if !shown || moved_in() {
            draw(window);
        }
        if !shown {
            // SAFETY: a window of this thread.
            let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            // SAFETY: a window of this thread.
            let _ = unsafe { SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
        }
    } else if shown {
        // SAFETY: a window of this thread.
        let _ = unsafe { ShowWindow(window, SW_HIDE) };
    }
}

/// Whether the window in front fills its screen without a title bar, SH's own and the desktop
/// aside.
fn screen_filled() -> bool {
    // SAFETY: a plain query.
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return false;
    }
    // SAFETY: a plain query on a window; one gone meanwhile gives 0.
    let style = unsafe { GetWindowLongPtrW(front, GWL_STYLE) } as u32;
    if style & WS_CAPTION.0 == WS_CAPTION.0 {
        return false;
    }
    let mut class = [0u16; 64];
    // SAFETY: a plain query into a buffer of the given size.
    let len = unsafe { GetClassNameW(front, &mut class) };
    let class = String::from_utf16_lossy(&class[..usize::try_from(len).unwrap_or(0)]);
    if matches!(class.as_str(), "SHWindow" | "Progman" | "WorkerW") {
        return false;
    }
    let mut rect = RECT::default();
    // SAFETY: a valid out pointer.
    if unsafe { GetWindowRect(front, &raw mut rect) }.is_err() {
        return false;
    }
    // SAFETY: a plain query.
    let monitor = unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) };
    let Some(info) = info(monitor) else {
        return false;
    };
    let all = info.rcMonitor;
    rect.left <= all.left
        && rect.top <= all.top
        && rect.right >= all.right
        && rect.bottom >= all.bottom
}

fn info(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a valid out pointer with its size filled in.
    unsafe { GetMonitorInfoW(monitor, &raw mut info) }
        .as_bool()
        .then_some(info)
}

/// The room and the scale of the screen at `at` (the nearest, when none is there).
fn screen(at: (i32, i32)) -> (RECT, i32) {
    let point = POINT {
        x: at.0 + SMALL.0 / 2,
        y: at.1 + SMALL.1 / 2,
    };
    // SAFETY: a plain query.
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: valid out pointers.
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut dpi_y) };
    let room = info(monitor).map_or(
        RECT {
            right: 1024,
            bottom: 768,
            ..Default::default()
        },
        |info| info.rcWork,
    );
    (room, i32::try_from(dpi).unwrap_or(96))
}

/// `at` moved so that a box of `size` is wholly in `room`.
fn inside(at: (i32, i32), size: (i32, i32), room: &RECT) -> (i32, i32) {
    (
        at.0.min(room.right - size.0).max(room.left),
        at.1.min(room.bottom - size.1).max(room.top),
    )
}

/// Where the small box goes the first time: at the right edge, clear of the text fields at the
/// bottom of the chat pages and of the scroll bars.
fn first_place(room: &RECT, dpi: i32) -> (i32, i32) {
    (
        room.right - (SMALL.0 + 28) * dpi / 96,
        room.top + (room.bottom - room.top) * 3 / 5,
    )
}

/// The box lay outside the screens; it is brought back in.
fn moved_in() -> bool {
    with(|s| {
        if s.press.is_some() {
            return false;
        }
        let Some(at) = s.at else {
            return false;
        };
        let (room, dpi) = screen(at);
        let now = inside(at, scaled(SMALL, dpi), &room);
        s.at = Some(now);
        now != at
    })
    .unwrap_or(false)
}

const fn scaled(size: (i32, i32), dpi: i32) -> (i32, i32) {
    (size.0 * dpi / 96, size.1 * dpi / 96)
}

/// Shows a word in the large box; the last one goes after a while.
fn say(window: HWND, said: Says) {
    let wait = match said {
        Says::Saving(..) => None,
        Says::Done(_, _, 0, _) => Some(3500),
        _ => Some(9000),
    };
    with(|s| s.says = Some(said));
    match wait {
        // SAFETY: a timer of this window.
        Some(wait) => unsafe {
            SetTimer(Some(window), REST, wait, None);
        },
        None => {
            // SAFETY: a timer of this window; none running is an error, ignored.
            let _ = unsafe { KillTimer(Some(window), REST) };
        }
    }
    draw(window);
}

fn tell(said: Says) {
    *SAYS.lock().unwrap_or_else(PoisonError::into_inner) = Some(said);
    post(WM_SAYS, 0);
}

fn set_hot(hot: bool) {
    with(|s| s.hot = hot);
    draw(hwnd(WINDOW.load(Ordering::Relaxed)));
}

// ---- Its menu

fn menu(window: HWND) {
    const OPEN: usize = 1;
    const PASTE: usize = 2;
    const HIDE: usize = 3;
    let Some(words) = with(|s| s.words) else {
        return;
    };
    // SAFETY: a new menu, destroyed below.
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    for (id, says) in [
        (PASTE, Some(Says::MenuPaste)),
        (OPEN, Some(Says::MenuOpen)),
        (0, None),
        (HIDE, Some(Says::MenuHide)),
    ] {
        let kind = if says.is_some() {
            MF_STRING
        } else {
            MF_SEPARATOR
        };
        let text = HSTRING::from(says.as_ref().map(words).unwrap_or_default());
        // SAFETY: the menu made above; the text lives for the call.
        let _ = unsafe { AppendMenuW(menu, kind, id, &text) };
    }
    let at = cursor();
    // SAFETY: a plain query.
    let before = unsafe { GetForegroundWindow() };
    // A menu closes on a press elsewhere only when its window is in front.
    // SAFETY: a window of this thread.
    let _ = unsafe { SetForegroundWindow(window) };
    let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
    // SAFETY: the menu made above and a window of this thread.
    let chosen = unsafe { TrackPopupMenu(menu, flags, at.x, at.y, None, window, None) };
    // SAFETY: the menu made above, once.
    let _ = unsafe { DestroyMenu(menu) };
    // SAFETY: a plain query.
    if unsafe { GetForegroundWindow() } == window && !before.is_invalid() {
        // SAFETY: a window handle; one gone meanwhile is ignored.
        let _ = unsafe { SetForegroundWindow(before) };
    }
    let event = match usize::try_from(chosen.0).unwrap_or(0) {
        OPEN => BoxEvent::Open,
        HIDE => {
            WANTED.store(false, Ordering::Relaxed);
            look(window);
            BoxEvent::Hide
        }
        PASTE => {
            // SAFETY: OLE is set up on this thread.
            match unsafe { OleGetClipboard() } {
                Ok(data) => take(&data, true),
                Err(e) => log::info!("photo box: the clipboard can't be read: {e}"),
            }
            return;
        }
        _ => return,
    };
    with(|s| s.events.send(event));
}

// ---- Drops

#[windows::core::implement(IDropTarget, Agile = false)]
struct Target;

fn formats() -> [u16; 5] {
    [
        windows::Win32::System::Ole::CF_HDROP.0,
        registered(w!("FileGroupDescriptorW")),
        registered(w!("FileGroupDescriptor")),
        registered(w!("HTML Format")),
        registered(w!("UniformResourceLocatorW")),
    ]
}

/// The effect a drop has: never a move, which a source would answer by deleting its file.
fn effect(allowed: DROPEFFECT) -> DROPEFFECT {
    if allowed.contains(DROPEFFECT_COPY) {
        DROPEFFECT_COPY
    } else {
        allowed & DROPEFFECT_LINK
    }
}

impl windows::Win32::System::Ole::IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: windows::core::Ref<IDataObject>,
        _: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
        _: &windows::Win32::Foundation::POINTL,
        allowed: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let data = data.ok()?;
        let takes = formats().into_iter().any(|format| {
            let ask = query(format, -1, windows::Win32::System::Com::TYMED_HGLOBAL);
            // SAFETY: `ask` lives for the call.
            unsafe { data.QueryGetData(&raw const ask) }.is_ok()
        });
        // SAFETY: OLE passes a valid pointer.
        let now = effect(unsafe { *allowed });
        // SAFETY: as above.
        unsafe { *allowed = if takes { now } else { DROPEFFECT_NONE } };
        set_hot(takes);
        Ok(())
    }

    fn DragOver(
        &self,
        _: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
        _: &windows::Win32::Foundation::POINTL,
        allowed: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let takes = with(|s| s.hot) == Some(true);
        // SAFETY: OLE passes a valid pointer.
        let now = effect(unsafe { *allowed });
        // SAFETY: as above.
        unsafe { *allowed = if takes { now } else { DROPEFFECT_NONE } };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        set_hot(false);
        Ok(())
    }

    fn Drop(
        &self,
        data: windows::core::Ref<IDataObject>,
        _: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
        _: &windows::Win32::Foundation::POINTL,
        allowed: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: OLE passes a valid pointer.
        let now = effect(unsafe { *allowed });
        // SAFETY: as above.
        unsafe { *allowed = now };
        take(data.ok()?, false);
        set_hot(false);
        Ok(())
    }
}

/// What a drop or a copy holds, read while its source hands it over.
struct Held {
    files: Vec<PathBuf>,
    made: Option<VirtualDrop>,
    html: String,
    link: String,
    /// A copied picture without a file.
    copied: Vec<u8>,
}

fn take(data: &IDataObject, paste: bool) {
    let html = bytes_of(data, registered(w!("HTML Format"))).unwrap_or_default();
    // A header of its own with offsets comes first.
    let html = String::from_utf8_lossy(&html);
    let html = html.find('<').map_or("", |at| &html[at..]);
    let link = if paste {
        String::new()
    } else {
        let wide = bytes_of(data, registered(w!("UniformResourceLocatorW"))).unwrap_or_default();
        let units: Vec<u16> = wide
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .take_while(|&c| c != 0)
            .collect();
        String::from_utf16_lossy(&units)
    };
    let files = listed_files(data).unwrap_or_default();
    // Files on this computer need no copy made.
    let made = files
        .is_empty()
        .then(|| VirtualDrop::take(data).ok())
        .flatten();
    let copied = if paste && files.is_empty() && made.is_none() {
        copied_picture(data)
    } else {
        Vec::new()
    };
    let held = Held {
        html: html.trim_end_matches('\0').to_owned(),
        files,
        made,
        link,
        copied,
    };
    BUSY.fetch_add(1, Ordering::Relaxed);
    tell(Says::Saving(0, 0));
    let started = std::thread::Builder::new()
        .name("photo-box-add".into())
        .spawn(move || {
            let said = send(held);
            log::info!("photo box: {}", for_log(&said));
            BUSY.fetch_sub(1, Ordering::Relaxed);
            tell(said);
        });
    if let Err(e) = started {
        log::warn!("photo box: no thread: {e}");
        BUSY.fetch_sub(1, Ordering::Relaxed);
        tell(Says::NoLibrary);
    }
}

/// Never a name or an address.
fn for_log(said: &Says) -> String {
    match said {
        Says::Done(new, known, failed, _) => {
            format!("{new} pictures added, {known} known, {failed} not taken")
        }
        other => format!("{other:?}"),
    }
}

/// A copied picture as a PNG: as the source has it, else from the bitmap Windows has of it.
fn copied_picture(data: &IDataObject) -> Vec<u8> {
    if let Some(png) = bytes_of(data, registered(w!("PNG"))).filter(|b| b.starts_with(b"\x89PNG")) {
        return png;
    }
    let bitmap = bytes_of(data, CF_DIB.0).unwrap_or_default();
    if bitmap.is_empty() {
        return Vec::new();
    }
    let mut png = Vec::new();
    let made =
        image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(bitmap))
            .and_then(image::DynamicImage::from_decoder)
            .and_then(|picture| {
                // Windows' own bitmaps leave the fourth byte unset: it is no transparency.
                image::DynamicImage::from(picture.into_rgb8())
                    .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            });
    match made {
        Ok(()) => png,
        Err(e) => {
            log::info!("photo box: the copied bitmap can't be read: {e}");
            Vec::new()
        }
    }
}

/// A folder for the files a source makes, gone with what is left in it.
struct Stage(PathBuf);

impl Stage {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "SH-photo-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The pictures among `paths` and in the folders among them.
fn pictures_in(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = paths;
    left.reverse();
    while let Some(path) = left.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let Ok(entries) = std::fs::read_dir(&path) else {
                continue;
            };
            let mut inside: Vec<PathBuf> =
                entries.filter_map(Result::ok).map(|e| e.path()).collect();
            inside.sort_unstable_by(|a, b| b.cmp(a));
            left.extend(inside);
        } else if is_picture(&path) {
            found.push(path);
        }
    }
    found
}

fn send(held: Held) -> Says {
    let _com = ComThread::init();
    let mut stage = None;
    let mut files = held.files;
    if let Some(made) = held.made {
        match Stage::new() {
            Ok(folder) => {
                let got = made.extract(&folder.0, &OpProgress::default());
                if let Some(e) = &got.failed {
                    log::info!("photo box: a file wasn't handed over: {e}");
                }
                files = got.top;
                stage = Some(folder);
            }
            Err(e) => log::warn!("photo box: no folder for the files: {e}"),
        }
    }
    let mut all = pictures(pictures_in(files), &held.html, &held.link);
    if !held.copied.is_empty() {
        match all.as_mut_slice() {
            [one] if one.file.is_none() && one.data.is_empty() => one.data = held.copied,
            [] => all.push(Picture {
                data: held.copied,
                ..Picture::default()
            }),
            _ => {}
        }
    }
    let said = if all.is_empty() {
        Says::NoPicture
    } else {
        add_all(&all)
    };
    drop(stage);
    said
}

fn add_all(all: &[Picture]) -> Says {
    let Some(exe) = DockApp::Photos.exe() else {
        return Says::NoLibrary;
    };
    let library = match super::photos::borrow(&exe) {
        Ok(library) => library,
        Err(e) => {
            log::warn!("photo box: the library doesn't start: {e}");
            return Says::NoLibrary;
        }
    };
    set_photos_exe(Some(exe));
    tell(Says::Saving(0, all.len()));
    let next = AtomicUsize::new(0);
    let done: Mutex<(usize, usize, usize, String, bool)> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..AT_A_TIME.min(all.len()) {
            scope.spawn(|| {
                while let Some(one) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let got = add(library.port, one);
                    let mut sum = done.lock().unwrap_or_else(PoisonError::into_inner);
                    match got {
                        Ok(Added::New) => sum.0 += 1,
                        Ok(Added::Known) => sum.1 += 1,
                        Ok(Added::Refused(why)) => {
                            sum.2 += 1;
                            sum.3 = why;
                        }
                        Ok(Added::TooOld) => {
                            sum.2 += 1;
                            sum.4 = true;
                        }
                        Err(e) => {
                            sum.2 += 1;
                            sum.3 = e.to_string();
                        }
                    }
                    let so_far = sum.0 + sum.1 + sum.2;
                    drop(sum);
                    if so_far < all.len() {
                        tell(Says::Saving(so_far, all.len()));
                    }
                }
            });
        }
    });
    let (new, known, failed, why, old) = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    if old {
        Says::OldLibrary
    } else {
        Says::Done(new, known, failed, why)
    }
}

// ---- Its looks

/// Draws the box as it is now, where it is now.
fn draw(window: HWND) {
    let Some((at, dpi, room, large, hot, says, words)) = with(|s| {
        let (room, dpi) = screen(s.at.unwrap_or_default());
        let at = *s.at.get_or_insert_with(|| first_place(&room, dpi));
        let large = s.hot || s.says.is_some();
        (at, dpi, room, large, s.hot, s.says.clone(), s.words)
    }) else {
        return;
    };
    let small = scaled(SMALL, dpi);
    let size = if large { scaled(LARGE, dpi) } else { small };
    // Grown about its middle, so the mouse stays over it.
    let at = inside(
        (at.0 - (size.0 - small.0) / 2, at.1 - (size.1 - small.1) / 2),
        size,
        &room,
    );
    let (edge, says) = match says {
        _ if hot => ([0x4c, 0xc2, 0xff], Says::Drop),
        Some(says) => {
            let edge = match &says {
                Says::Done(_, _, 0, _) => [0x5f, 0xd0, 0x7a],
                Says::Saving(..) => [0x4c, 0xc2, 0xff],
                _ => [0xf0, 0xa0, 0x50],
            };
            (edge, says)
        }
        None => ([0x8a, 0x8d, 0x96], Says::Name),
    };
    if let Err(e) = paint(window, at, size, dpi, edge, &words(&says), large) {
        log::warn!("photo box: not drawn: {e}");
    }
}

/// A picture in memory GDI draws on, and its device context.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    size: (i32, i32),
}

impl Canvas {
    fn new(size: (i32, i32)) -> windows::core::Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0,
                biHeight: -size.1,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: a filled header and a valid out pointer; freed on drop.
        let bitmap = unsafe {
            CreateDIBSection(
                None,
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut bits,
                None,
                0,
            )
        }?;
        // SAFETY: a context of its own, freed on drop.
        let dc = unsafe { CreateCompatibleDC(None) };
        // SAFETY: both made above.
        unsafe { SelectObject(dc, bitmap.into()) };
        Ok(Self {
            dc,
            bitmap,
            bits: bits.cast(),
            size,
        })
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: GDI's drawing on this thread is finished before the memory is read.
        let _ = unsafe { GdiFlush() };
        let len = self.size.0 as usize * self.size.1 as usize;
        // SAFETY: the section holds that many 32-bit pixels and lives as long as `self`.
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    /// Writes `text` in the middle of `area`, in white, and gives its height.
    fn write(
        &self,
        text: &str,
        face: PCWSTR,
        height: i32,
        bold: bool,
        area: RECT,
        measure: bool,
    ) -> i32 {
        // SAFETY: a font of its own, freed at the end.
        let font = unsafe {
            Owned::new(CreateFontW(
                -height,
                0,
                0,
                0,
                (if bold { FW_SEMIBOLD } else { FW_NORMAL }).0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                Default::default(),
                ANTIALIASED_QUALITY,
                0,
                face,
            ))
        };
        // SAFETY: the context and the font are alive.
        let before = unsafe { SelectObject(self.dc, (*font).into()) };
        // SAFETY: a live context.
        unsafe { SetBkMode(self.dc, TRANSPARENT) };
        // SAFETY: a live context.
        unsafe { SetTextColor(self.dc, COLORREF(0x00ff_ffff)) };
        let mut text: Vec<u16> = text.encode_utf16().collect();
        let mut area = area;
        let how = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX;
        let how = if measure {
            how | DT_CALCRECT
        } else {
            DRAW_TEXT_FORMAT(how.0)
        };
        // SAFETY: a live context, a buffer and a rectangle that live for the call.
        let used = unsafe { DrawTextW(self.dc, &mut text, &raw mut area, how) };
        // SAFETY: the font goes out of the context before it is freed.
        unsafe { SelectObject(self.dc, before) };
        used
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new`; the context goes first, so the bitmap is free of it.
        let _ = unsafe { DeleteDC(self.dc) };
        // SAFETY: made in `new`.
        let _ = unsafe { DeleteObject(self.bitmap.into()) };
    }
}

fn paint(
    window: HWND,
    at: (i32, i32),
    size: (i32, i32),
    dpi: i32,
    edge: [u8; 3],
    text: &str,
    large: bool,
) -> windows::core::Result<()> {
    // The letters, white on black: how much of each point they cover.
    let fine = (size.0 * FINER, size.1 * FINER);
    let mut letters = Canvas::new(fine)?;
    let px = |v: i32| v * dpi * FINER / 96;
    let (icon, words, gap, pad) = if large {
        (px(30), px(14), px(8), px(14))
    } else {
        (px(24), px(10), px(3), px(4))
    };
    let area = RECT {
        left: pad,
        top: 0,
        right: fine.0 - pad,
        bottom: fine.1,
    };
    let (symbols, plain) = (w!("Segoe MDL2 Assets"), w!("Segoe UI"));
    // The symbol font's picture.
    let icon_high = letters.write("\u{e8b9}", symbols, icon, false, area, true);
    let room = fine.1 - icon_high - gap - 2 * pad.min(px(8));
    let words_high = letters
        .write(text, plain, words, true, area, true)
        .min(room);
    let top = (fine.1 - icon_high - gap - words_high) / 2;
    letters.write(
        "\u{e8b9}",
        symbols,
        icon,
        false,
        RECT { top, ..area },
        false,
    );
    let below = RECT {
        top: top + icon_high + gap,
        bottom: top + icon_high + gap + words_high,
        ..area
    };
    letters.write(text, plain, words, true, below, false);

    let mut canvas = Canvas::new(size)?;
    let scale = dpi as f32 / 96.;
    let (radius, line) = (14. * scale, if large { 2. * scale } else { 1.2 * scale });
    let from = letters.pixels();
    let step = FINER as usize;
    let width = size.0 as usize;
    for (i, out) in canvas.pixels().iter_mut().enumerate() {
        let (x, y) = (i % width, i / width);
        let mut covered = 0;
        for row in 0..step {
            for column in 0..step {
                covered += from[(y * step + row) * width * step + x * step + column] >> 8 & 0xff;
            }
        }
        let covered = covered as f32 / (step * step * 255) as f32;
        let far = outside_by((x, y), size, radius);
        *out = point(far, line, covered, edge);
    }
    let (place, extent, origin) = (
        POINT { x: at.0, y: at.1 },
        SIZE {
            cx: size.0,
            cy: size.1,
        },
        POINT::default(),
    );
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
        ..Default::default()
    };
    // SAFETY: a layered window of this thread, a live context, and structures that live for the call.
    unsafe {
        UpdateLayeredWindow(
            window,
            None,
            Some(&raw const place),
            Some(&raw const extent),
            Some(canvas.dc),
            Some(&raw const origin),
            COLORREF(0),
            Some(&raw const blend),
            ULW_ALPHA,
        )
    }
}

/// How far the middle of point `at` lies outside a box of `size` with round corners (inside:
/// below zero).
fn outside_by(at: (usize, usize), size: (i32, i32), radius: f32) -> f32 {
    let along = |at: usize, size: i32| {
        let half = size as f32 / 2.;
        (at as f32 + 0.5 - half).abs() - half + radius
    };
    let (x, y) = (along(at.0, size.0), along(at.1, size.1));
    x.max(y).min(0.) + x.max(0.).hypot(y.max(0.)) - radius
}

/// The colour of a point `far` outside the box's edge, `covered` by letters, ready to be blended.
fn point(far: f32, line: f32, covered: f32, edge: [u8; 3]) -> u32 {
    const BODY: [f32; 3] = [28., 29., 34.];
    let alpha = (0.5 - far).clamp(0., 1.);
    let on_line = (far + line + 0.5).clamp(0., 1.);
    let solid = 0.94 + 0.06 * on_line.max(covered);
    let mut out = ((alpha * solid * 255.).round() as u32) << 24;
    for (i, (body, edge)) in BODY.into_iter().zip(edge).enumerate() {
        let c = body + (f32::from(edge) - body) * on_line;
        let c = c + (245. - c) * covered;
        out |= ((c * alpha * solid).round() as u32) << (16 - 8 * i);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn photo_box_stays_on_the_screen() {
        let room = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(inside((-50, 2000), (64, 64), &room), (0, 976));
        assert_eq!(first_place(&room, 96), (1828, 624));
    }

    #[test]
    fn photo_box_looks() {
        // A corner is clear, the middle of the edge is the edge's colour, the middle the body's.
        let size = (64, 64);
        let at = |x, y| point(outside_by((x, y), size, 14.), 1.2, 0., [255, 0, 0]);
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(0, 32), 0xffff_0000);
        assert_eq!(at(32, 32) >> 24, 240);
        assert!(at(32, 32) & 0xff > 20);
        let white = point(-20., 1.2, 1., [0; 3]);
        assert_eq!(white, 0xfff5_f5f5);
    }

    #[test]
    fn photo_box_never_moves_a_file() {
        use windows::Win32::System::Ole::DROPEFFECT_MOVE;
        assert_eq!(effect(DROPEFFECT_COPY | DROPEFFECT_MOVE), DROPEFFECT_COPY);
        assert_eq!(effect(DROPEFFECT_MOVE), DROPEFFECT_NONE);
        assert_eq!(effect(DROPEFFECT_LINK | DROPEFFECT_MOVE), DROPEFFECT_LINK);
    }

    #[test]
    fn photo_box_finds_the_pictures_in_a_folder() {
        let stage = Stage::new().unwrap();
        let root: &Path = &stage.0;
        std::fs::create_dir(root.join("con")).unwrap();
        for name in ["b.png", "a.txt", r"con\a.JPG"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        let got = pictures_in(vec![root.to_path_buf()]);
        assert_eq!(got, [root.join("b.png"), root.join(r"con\a.JPG")]);
    }

    #[test]
    fn photo_box_has_its_window() {
        let received = show(true, Some((10, 10)), |_| "Kho Ảnh".to_owned());
        assert!(received.is_some());
        let started = Instant::now();
        while WINDOW.load(Ordering::Relaxed) == 0 {
            assert!(started.elapsed() < Duration::from_secs(10), "no window");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(is_box(WINDOW.load(Ordering::Relaxed)) && !is_box(0));
        assert!(show(false, None, |_| String::new()).is_none());
    }
}
