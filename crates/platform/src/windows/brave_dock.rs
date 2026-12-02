//! Another program's window in an Arke tab: Brave (with the user's profile: Shields, bookmarks,
//! extensions, passwords, accounts) or the Claude desktop app, made a child of Arke's window and
//! kept over the tab's content area. Neither can be embedded as a component, so Arke takes their
//! own window in (`SetParent`).
//!
//! - Brave: a new window is opened for the tab, and closes with it.
//! - Claude: its one main window is taken in (opened first if Claude isn't showing one), and
//!   given back as a normal window when the tab closes; Claude keeps running.
//!
//! A new window is caught as Windows shows it (a WinEvent hook on the UI thread) and hidden at
//! once, so it doesn't flash on the desktop before it moves into the tab.
//!
//! The keyboard: Arke's window takes the focus back whenever it is activated or clicked, which
//! left the docked window without keys. Arke's window is subclassed: a click in a docked window
//! (`WM_PARENTNOTIFY`) gives it the keyboard, a click on Arke's own parts gives it back, and
//! Arke's window getting the focus (back from another program) passes it on to the docked window
//! that had it.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowThreadProcessId, HWND_TOP, IsWindow,
    IsWindowVisible, OBJID_WINDOW, PostMessageW, SW_HIDE, SW_RESTORE, SWP_FRAMECHANGED,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetParent, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WINEVENT_OUTOFCONTEXT, WM_CLOSE, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};
use windows::core::{BOOL, PWSTR};

/// The class of Chromium's (and Electron's) top-level windows.
const CHROME_CLASS: &str = "Chrome_WidgetWin_1";

/// A program whose window a tab can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockApp {
    /// Brave: a window of its own per tab.
    Brave,
    /// The Claude desktop app: its main window.
    Claude,
}

impl DockApp {
    /// The image name of its process, lowercase.
    const fn process(self) -> &'static str {
        match self {
            Self::Brave => "brave.exe",
            Self::Claude => "claude.exe",
        }
    }

    /// Whether the tab opens a window of its own (Brave), or takes the program's one main
    /// window (Claude).
    pub const fn own_window(self) -> bool {
        matches!(self, Self::Brave)
    }

    /// Where the program is installed, if it is.
    pub fn exe(self) -> Option<PathBuf> {
        match self {
            Self::Brave => {
                const TAIL: &str = r"BraveSoftware\Brave-Browser\Application\brave.exe";
                [
                    "ProgramFiles",
                    "ProgramFiles(x86)",
                    "LOCALAPPDATA",
                    "ProgramW6432",
                ]
                .iter()
                .filter_map(std::env::var_os)
                .map(|root| PathBuf::from(root).join(TAIL))
                .find(|path| path.is_file())
            }
            Self::Claude => {
                // Installed per user: the launcher at the top, the app in `app-<version>`.
                let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AnthropicClaude");
                let top = root.join("claude.exe");
                if top.is_file() {
                    return Some(top);
                }
                let mut versions: Vec<PathBuf> = std::fs::read_dir(&root)
                    .ok()?
                    .filter_map(Result::ok)
                    .map(|e| e.path().join("claude.exe"))
                    .filter(|p| p.is_file())
                    .collect();
                versions.sort();
                versions.pop()
            }
        }
    }

    /// Starts it: Brave opens a new window; Claude shows its window (starting if it isn't
    /// running).
    pub fn launch(self, exe: &std::path::Path) -> std::io::Result<()> {
        let mut command = std::process::Command::new(exe);
        if self == Self::Brave {
            command.arg("--new-window");
        }
        command.spawn().map(drop)
    }
}

/// The image file name of the process that owns `hwnd`, lowercase.
fn process_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: hwnd is a window handle; pid is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
    if pid == 0 {
        return None;
    }
    // SAFETY: opening a process for a query only; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = u32::try_from(buf.len()).unwrap_or(0);
    // SAFETY: buf is writable for `len` units; len is updated to the length written.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &raw mut len,
        )
    }
    .is_ok();
    // SAFETY: the handle was opened above and is not used after this.
    let _ = unsafe { CloseHandle(process) };
    if !ok {
        return None;
    }
    let path = String::from_utf16_lossy(buf.get(..len as usize)?);
    path.rsplit('\\').next().map(str::to_ascii_lowercase)
}

/// Whether `hwnd` is a main window of `app`: Chromium's class, top-level, not owned by another
/// window, not a tool window (menus, popups and tooltips are one of these), in its process.
fn is_main_window(hwnd: HWND, app: DockApp) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: hwnd is a window handle; class is writable for its length.
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    let chromium = usize::try_from(len)
        .ok()
        .and_then(|len| class.get(..len))
        .is_some_and(|name| String::from_utf16_lossy(name) == CHROME_CLASS);
    if !chromium {
        return false;
    }
    // SAFETY: plain queries on a window handle.
    let (style, ex, owned) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE),
            GetWindow(hwnd, GW_OWNER).is_ok(),
        )
    };
    let child = style & WS_CHILD.0 as isize != 0;
    let tool = ex & WS_EX_TOOLWINDOW.0 as isize != 0;
    !child && !tool && !owned && process_name(hwnd).as_deref() == Some(app.process())
}

/// `app`'s main windows on show now (visible, with a title), as raw handles.
pub fn app_windows(app: DockApp) -> HashSet<isize> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut (DockApp, HashSet) passed below, valid until EnumWindows
        // returns.
        let (app, found) = unsafe { &mut *(lparam.0 as *mut (DockApp, HashSet<isize>)) };
        // SAFETY: plain queries on a window handle from EnumWindows.
        let shown =
            unsafe { IsWindowVisible(hwnd) }.as_bool() && unsafe { GetWindowTextLengthW(hwnd) } > 0;
        if shown && is_main_window(hwnd, *app) {
            found.insert(hwnd.0 as isize);
        }
        BOOL(1)
    }
    let mut state: (DockApp, HashSet<isize>) = (app, HashSet::new());
    // Ignored: `each` never stops the enumeration; the windows found are the answer.
    // SAFETY: the callback only uses the address of `state` while EnumWindows runs.
    let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut state) as isize)) };
    state.1
}

/// What the WinEvent hook is waiting for: the program, the windows it shouldn't take, and the
/// windows it caught (hidden as they showed).
struct Watch {
    app: DockApp,
    before: HashSet<isize>,
    caught: Vec<isize>,
    hook: HWINEVENTHOOK,
}

thread_local! {
    /// The hook's state. The hook is out of context: its calls come on the thread that set it,
    /// Arke's UI thread, from its message loop.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_show(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    WATCH.with_borrow_mut(|watch| {
        let Some(watch) = watch else {
            return;
        };
        let raw = hwnd.0 as isize;
        if watch.before.contains(&raw)
            || watch.caught.contains(&raw)
            || !is_main_window(hwnd, watch.app)
        {
            return;
        }
        // Hidden at once, before it is drawn on the desktop; docking shows it in the tab.
        // SAFETY: a window call on a handle the event named.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        watch.caught.push(raw);
    });
}

/// Starts watching for `app`'s next new window (any not in `before`), to catch and hide it as it
/// shows. Replaces a watch already running. UI thread.
pub fn watch(app: DockApp, before: HashSet<isize>) {
    unwatch();
    // SAFETY: an out-of-context hook with a callback that lives for the program; it is removed
    // by `unwatch`.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_show),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    WATCH.with_borrow_mut(|watch| {
        *watch = Some(Watch {
            app,
            before,
            caught: Vec::new(),
            hook,
        });
    });
}

/// Stops the watch. UI thread.
pub fn unwatch() {
    if let Some(watch) = WATCH.with_borrow_mut(Option::take)
        && !watch.hook.is_invalid()
    {
        // SAFETY: the hook was set by `watch` and is removed once.
        let _ = unsafe { UnhookWinEvent(watch.hook) };
    }
}

/// `app`'s new window (not in `before`): the one the watch caught, or one found showing.
pub fn new_window(app: DockApp, before: &HashSet<isize>) -> Option<isize> {
    let caught = WATCH.with_borrow(|watch| {
        watch
            .as_ref()
            .filter(|w| w.app == app)
            .and_then(|w| w.caught.first().copied())
    });
    caught.or_else(|| app_windows(app).into_iter().find(|w| !before.contains(w)))
}

thread_local! {
    /// The docked windows (UI thread).
    static DOCKED: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    /// The docked window the keyboard belongs to (the last one clicked), 0 for Arke's own parts.
    static KEYS_TO: Cell<isize> = const { Cell::new(0) };
}

/// Our subclass of Arke's window (`SetWindowSubclass`'s id).
const SUBCLASS_ID: usize = 0x5348_444B;

/// The docked window under the cursor, if any (the click a `WM_PARENTNOTIFY` tells of).
fn docked_at_cursor(parent: HWND) -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{
        CWP_SKIPINVISIBLE, ChildWindowFromPointEx, GetCursorPos,
    };
    let mut at = POINT::default();
    // SAFETY: plain queries with valid out pointers on a window handle.
    unsafe {
        GetCursorPos(&raw mut at).ok()?;
        if !ScreenToClient(parent, &raw mut at).as_bool() {
            return None;
        }
        let hit = ChildWindowFromPointEx(parent, at, CWP_SKIPINVISIBLE);
        let raw = hit.0 as isize;
        DOCKED.with_borrow(|d| d.contains(&raw)).then_some(raw)
    }
}

/// Arke's window, subclassed: who gets the keyboard (see the module's notes).
unsafe extern "system" fn parent_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_PARENTNOTIFY, WM_POINTERDOWN, WM_RBUTTONDOWN,
        WM_SETFOCUS,
    };
    let press = |m: u32| {
        matches!(
            m,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_POINTERDOWN
        )
    };
    // SAFETY: the subclass passes every message on to the window's own procedure.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    match msg {
        WM_PARENTNOTIFY if press((wparam.0 & 0xFFFF) as u32) => {
            if let Some(child) = docked_at_cursor(hwnd) {
                KEYS_TO.set(child);
                // SAFETY: the docked window is a child of this one; their input is attached.
                let _ = unsafe { SetFocus(Some(self::hwnd(child))) };
            }
        }
        m if press(m) => KEYS_TO.set(0),
        WM_SETFOCUS => {
            let to = KEYS_TO.get();
            // SAFETY: plain window calls; a window gone makes them fail, which is handled.
            if to != 0 && unsafe { IsWindowVisible(self::hwnd(to)) }.as_bool() {
                let _ = unsafe { SetFocus(Some(self::hwnd(to))) };
            }
        }
        _ => {}
    }
    result
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// The window's style and extended style before docking, to give it back as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Styles {
    style: isize,
    ex: isize,
}

/// Takes the window `child` into Arke's window `parent`: a child window without its frame,
/// hidden until [`place`] shows it. Returns its styles from before, for [`undock`].
pub fn dock(child: isize, parent: isize) -> Option<Styles> {
    let (child, parent) = (hwnd(child), hwnd(parent));
    // SAFETY: plain window calls on handles; a window gone in the meantime makes them fail,
    // which is handled.
    unsafe {
        if !IsWindow(Some(child)).as_bool() {
            return None;
        }
        // Out of maximized or minimized, so it takes the size it is given.
        let _ = ShowWindow(child, SW_RESTORE);
        let _ = ShowWindow(child, SW_HIDE);
        let style = GetWindowLongPtrW(child, GWL_STYLE);
        let ex = GetWindowLongPtrW(child, GWL_EXSTYLE);
        let frame = (WS_POPUP
            | WS_CAPTION
            | WS_THICKFRAME
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX)
            .0 as isize;
        let _ = SetWindowLongPtrW(child, GWL_STYLE, (style & !frame) | WS_CHILD.0 as isize);
        // Off the taskbar: it is part of Arke now.
        let _ = SetWindowLongPtrW(child, GWL_EXSTYLE, ex & !(WS_EX_APPWINDOW.0 as isize));
        if SetParent(child, Some(parent)).is_err() {
            let _ = SetWindowLongPtrW(child, GWL_STYLE, style);
            let _ = SetWindowLongPtrW(child, GWL_EXSTYLE, ex);
            let _ = ShowWindow(child, SW_RESTORE);
            return None;
        }
        // Who gets the keyboard is decided on Arke's window (once per window; the same id
        // replaces it).
        let _ = SetWindowSubclass(parent, Some(parent_proc), SUBCLASS_ID, 0);
        DOCKED.with_borrow_mut(|d| d.insert(child.0 as isize));
        let _ = SetWindowPos(
            child,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        );
        Some(Styles { style, ex })
    }
}

/// Gives a docked window back to the desktop as the normal window it was, at `x, y` (screen,
/// physical pixels), `width × height`.
pub fn undock(child: isize, styles: Styles, at: (i32, i32, i32, i32)) {
    let child = hwnd(child);
    // SAFETY: plain window calls on a handle; a window gone makes them fail, which is ignored.
    unsafe {
        forget(child.0 as isize);
        if !IsWindow(Some(child)).as_bool() {
            return;
        }
        let _ = ShowWindow(child, SW_HIDE);
        let _ = SetParent(child, None);
        let _ = SetWindowLongPtrW(child, GWL_STYLE, styles.style);
        let _ = SetWindowLongPtrW(child, GWL_EXSTYLE, styles.ex);
        let _ = SetWindowPos(
            child,
            Some(HWND_TOP),
            at.0,
            at.1,
            at.2.max(320),
            at.3.max(240),
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
}

/// Puts the docked window at `x, y` (in its parent's client area, physical pixels) at
/// `width × height`, shown, or hides it.
pub fn place(child: isize, x: i32, y: i32, width: i32, height: i32, shown: bool) {
    // Hidden with the keyboard: Arke takes it back (a hidden window gets no keys).
    if !shown && KEYS_TO.get() == child {
        KEYS_TO.set(0);
        // SAFETY: plain window calls on handles.
        unsafe {
            let parent = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd(child));
            if let Ok(parent) = parent {
                let _ = SetFocus(Some(parent));
            }
        }
    }
    let flags = SWP_NOACTIVATE
        | if shown {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
    // SAFETY: a window call on a handle; a window gone makes it fail, which is ignored.
    let _ = unsafe {
        SetWindowPos(
            hwnd(child),
            Some(HWND_TOP),
            x,
            y,
            width.max(1),
            height.max(1),
            flags,
        )
    };
}

/// Whether the docked window still exists (the user may have closed it from inside).
pub fn alive(child: isize) -> bool {
    // SAFETY: IsWindow accepts any handle.
    unsafe { IsWindow(Some(hwnd(child))) }.as_bool()
}

/// The window is no longer docked here: no longer given the keyboard.
fn forget(child: isize) {
    DOCKED.with_borrow_mut(|d| d.remove(&child));
    if KEYS_TO.get() == child {
        KEYS_TO.set(0);
    }
}

/// Asks the docked window to close, as its close button would.
pub fn close(child: isize) {
    forget(child);
    // SAFETY: posting a message to a window handle; a window gone makes it fail, ignored.
    let _ = unsafe { PostMessageW(Some(hwnd(child)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
