//! SH: the parts of the Windows taskbar that SH's title bar shows, so SH can be a workspace that
//! fills the screen: the programs with a window on the desktop (the taskbar's buttons), the date
//! and time as the taskbar writes them, Windows' own panels behind the clock and the network and
//! sound icons, and hiding the taskbar itself.
//!
//! The notification area's icons belong to Explorer and aren't readable from another program on
//! Windows 11; the panels the taskbar opens from there are opened instead.

use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Globalization::{
    DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GW_OWNER, GWL_EXSTYLE, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_HIDE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNA, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

/// A program's window as the taskbar shows it: a button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningWindow {
    /// The window's handle.
    pub hwnd: isize,
    /// Its title (the button's tooltip).
    pub title: String,
    /// The program's file, for its icon.
    pub exe: Option<PathBuf>,
}

/// Desktop windows that are no program's button.
const NOT_BUTTONS: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

/// The windows the taskbar has a button for, in its order (front to back), leaving out this
/// process's own.
pub fn running_windows() -> Vec<RunningWindow> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut Vec passed below, valid until EnumWindows returns.
        let found = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
        if is_button(hwnd) {
            found.push(hwnd.0 as isize);
        }
        BOOL(1)
    }
    let mut handles: Vec<isize> = Vec::new();
    // SAFETY: the callback only uses the address of `handles` while EnumWindows runs.
    let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut handles) as isize)) };
    let me = std::process::id();
    handles
        .into_iter()
        .filter_map(|raw| {
            let hwnd = hwnd(raw);
            let mut pid = 0u32;
            // SAFETY: hwnd is a window handle; pid is a valid out pointer.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
            if pid == me {
                return None;
            }
            Some(RunningWindow {
                hwnd: raw,
                title: title(hwnd),
                exe: process_exe(pid),
            })
        })
        .collect()
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// Whether the taskbar would show a button for `hwnd`: visible, not cloaked (a Store app's
/// window parked out of sight, another desktop's window), titled, not a tool window, unowned
/// unless it asks for a button.
fn is_button(hwnd: HWND) -> bool {
    // SAFETY: plain queries on a window handle from EnumWindows.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let app = ex & WS_EX_APPWINDOW.0 as isize != 0;
        if ex & WS_EX_TOOLWINDOW.0 as isize != 0 || (!app && ex & WS_EX_NOACTIVATE.0 as isize != 0)
        {
            return false;
        }
        if !app && GetWindow(hwnd, GW_OWNER).is_ok() {
            return false;
        }
        let mut cloaked = 0u32;
        let read = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            u32::try_from(size_of::<u32>()).unwrap_or(4),
        );
        if read.is_ok() && cloaked != 0 {
            return false;
        }
        let mut class = [0u16; 64];
        let len = usize::try_from(GetClassNameW(hwnd, &mut class)).unwrap_or(0);
        let class = String::from_utf16_lossy(class.get(..len).unwrap_or_default());
        !NOT_BUTTONS.contains(&class.as_str())
    }
}

fn title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: buf is writable for its length.
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(
        buf.get(..usize::try_from(len).unwrap_or(0))
            .unwrap_or_default(),
    )
}

pub(crate) fn process_exe(pid: u32) -> Option<PathBuf> {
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
    ok.then(|| {
        PathBuf::from(String::from_utf16_lossy(
            buf.get(..len as usize).unwrap_or_default(),
        ))
    })
}

/// A taskbar button's click: the window comes to the front (restored if minimized), or, when it
/// is the front window already, minimizes.
pub fn activate(raw: isize) {
    let hwnd = hwnd(raw);
    allow_front();
    // SAFETY: plain window calls on a handle; a window gone makes them fail, ignored.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if GetForegroundWindow() == hwnd {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            return;
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// The time and the date, as the taskbar's clock writes them (the user's formats).
pub fn clock_text() -> (String, String) {
    let mut time = [0u16; 64];
    let mut date = [0u16; 64];
    // SAFETY: the buffers are writable for their length; no locale name means the user's.
    let (t, d) = unsafe {
        (
            GetTimeFormatEx(
                PCWSTR::null(),
                TIME_NOSECONDS,
                None,
                PCWSTR::null(),
                Some(&mut time),
            ),
            GetDateFormatEx(
                PCWSTR::null(),
                DATE_SHORTDATE,
                None,
                PCWSTR::null(),
                Some(&mut date),
                PCWSTR::null(),
            ),
        )
    };
    // The lengths count the terminating zero.
    let text = |buf: &[u16], n: i32| {
        let n = usize::try_from(n).unwrap_or(0).saturating_sub(1);
        String::from_utf16_lossy(buf.get(..n).unwrap_or_default())
    };
    (text(&time, t), text(&date, d))
}

/// Opens one of the panels the taskbar opens: the calendar and notifications (the clock), or
/// quick settings (the network and sound icons).
pub fn open_panel(quick_settings: bool) {
    let uri = if quick_settings {
        w!("ms-actioncenter:controlcenter/&showFooter=true")
    } else {
        w!("ms-actioncenter:")
    };
    // SAFETY: plain shell call with static strings.
    let _ = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            uri,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

/// The taskbars: the main one, and one per other screen.
fn taskbars() -> Vec<HWND> {
    let mut all = Vec::new();
    // SAFETY: plain window lookups by class.
    unsafe {
        if let Ok(main) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            all.push(main);
        }
        let mut after: Option<HWND> = None;
        while let Ok(next) =
            FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
        {
            if next.is_invalid() || all.contains(&next) {
                break;
            }
            all.push(next);
            after = Some(next);
        }
    }
    all
}

fn appbar_data(taskbar: Option<HWND>) -> APPBARDATA {
    APPBARDATA {
        cbSize: u32::try_from(size_of::<APPBARDATA>()).unwrap_or(0),
        hWnd: taskbar.unwrap_or_default(),
        uCallbackMessage: 0,
        uEdge: 0,
        rc: RECT::default(),
        lParam: LPARAM(0),
    }
}

/// Whether the taskbar is set to hide itself.
pub fn autohide() -> bool {
    let mut data = appbar_data(taskbars().first().copied());
    // SAFETY: data is a valid APPBARDATA for the call.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &raw mut data) };
    state & ABS_AUTOHIDE as usize != 0
}

fn set_autohide(on: bool) {
    let mut data = appbar_data(taskbars().first().copied());
    data.lParam = LPARAM((if on { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP }) as isize);
    // SAFETY: data is a valid APPBARDATA for the call.
    unsafe { SHAppBarMessage(ABM_SETSTATE, &raw mut data) };
}

/// Whether SH has the taskbar hidden (it isn't showing).
pub fn taskbar_hidden() -> bool {
    taskbars()
        .first()
        // SAFETY: a plain query on a window handle.
        .is_some_and(|&main| !unsafe { IsWindowVisible(main) }.as_bool())
}

/// Hides the taskbars. They are set to hide themselves first, so windows take their room (a
/// maximized SH fills the screen), then taken off the screen so they don't come back at the
/// screen's edge.
pub fn hide_taskbar() {
    set_autohide(true);
    for taskbar in taskbars() {
        // SAFETY: a plain window call on a handle.
        let _ = unsafe { ShowWindow(taskbar, SW_HIDE) };
    }
}

/// Shows the taskbars again; `autohide` is whether they hid themselves before SH hid them.
pub fn show_taskbar(autohide: bool) {
    for taskbar in taskbars() {
        // SAFETY: a plain window call on a handle.
        let _ = unsafe { ShowWindow(taskbar, SW_SHOWNA) };
    }
    if !autohide {
        set_autohide(false);
    }
}

// ---- SH: the notification area (Windows 10) ----

const TB_GETBUTTON: u32 = 0x0417;
const TB_BUTTONCOUNT: u32 = 0x0418;
const TB_COMMANDTOINDEX: u32 = 0x0419;
const TB_GETITEMRECT: u32 = 0x041D;
const TB_GETBUTTONTEXTW: u32 = 0x044B;
const TBSTATE_HIDDEN: u8 = 0x08;
/// Room asked for in Explorer's memory: a button, its tray data, a rectangle and a tooltip.
const REMOTE_SIZE: usize = 2048;
const TEXT_AT: usize = 512;

/// An icon of the notification area, as Windows 10's taskbar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIcon {
    /// The toolbar it is a button of, and its command there (for clicks).
    pub toolbar: isize,
    pub command: i32,
    /// The icon handle (shared between processes); a new one when the program changes it.
    pub icon: isize,
    /// Its tooltip.
    pub tip: String,
    /// Windows' own (network, sound, power) rather than a program's.
    pub system: bool,
}

/// How a notification area icon is clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClick {
    Left,
    Right,
    Double,
}

fn find_child(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    // SAFETY: a plain window lookup by class.
    unsafe { FindWindowExW(parent, after, class, PCWSTR::null()) }
        .ok()
        .filter(|h| !h.is_invalid())
}

/// The notification area's toolbars: the hidden icons (behind the arrow), the icons shown on
/// the taskbar, then Windows' own (network, sound, power). Windows 11 has none of these.
fn tray_toolbars() -> Vec<(HWND, bool)> {
    let mut all = Vec::new();
    if let Some(overflow) = find_child(None, None, w!("NotifyIconOverflowWindow"))
        && let Some(bar) = find_child(Some(overflow), None, w!("ToolbarWindow32"))
    {
        all.push((bar, false));
    }
    let Some(tray) = find_child(None, None, w!("Shell_TrayWnd")) else {
        return all;
    };
    let Some(notify) = find_child(Some(tray), None, w!("TrayNotifyWnd")) else {
        return all;
    };
    if let Some(pager) = find_child(Some(notify), None, w!("SysPager"))
        && let Some(bar) = find_child(Some(pager), None, w!("ToolbarWindow32"))
    {
        all.push((bar, false));
    }
    let mut after = None;
    while let Some(bar) = find_child(Some(notify), after, w!("ToolbarWindow32")) {
        all.push((bar, true));
        after = Some(bar);
    }
    all
}

fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> Option<usize> {
    let mut result = 0usize;
    // SAFETY: a message to a window, with a timeout so a hung Explorer doesn't hang SH.
    let ok = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
            hwnd,
            msg,
            windows::Win32::Foundation::WPARAM(wparam),
            LPARAM(lparam),
            windows::Win32::UI::WindowsAndMessaging::SMTO_ABORTIFHUNG,
            500,
            Some(&raw mut result),
        )
    };
    (ok.0 != 0).then_some(result)
}

/// Memory in the process that owns a toolbar (Explorer), where the toolbar can write what it
/// is asked; freed on drop.
struct Remote {
    process: windows::Win32::Foundation::HANDLE,
    at: *mut core::ffi::c_void,
}

impl Remote {
    fn of(toolbar: HWND) -> Option<Self> {
        use windows::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx,
        };
        use windows::Win32::System::Threading::{
            PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
        };
        let mut pid = 0u32;
        // SAFETY: toolbar is a window handle; pid is a valid out pointer.
        unsafe { GetWindowThreadProcessId(toolbar, Some(&raw mut pid)) };
        // SAFETY: opening Explorer for reading what its toolbar writes; closed on drop.
        let process = unsafe {
            OpenProcess(
                PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
                false,
                pid,
            )
        }
        .ok()?;
        // SAFETY: memory asked for in that process, freed on drop.
        let at = unsafe {
            VirtualAllocEx(
                process,
                None,
                REMOTE_SIZE,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        if at.is_null() {
            // SAFETY: opened above, not used after.
            let _ = unsafe { CloseHandle(process) };
            return None;
        }
        Some(Self { process, at })
    }

    fn address(&self, offset: usize) -> isize {
        self.at as isize + offset as isize
    }

    fn read(&self, address: usize, out: &mut [u8]) -> bool {
        // SAFETY: out is writable for its length; a bad address makes the call fail.
        unsafe {
            windows::Win32::System::Diagnostics::Debug::ReadProcessMemory(
                self.process,
                address as *const core::ffi::c_void,
                out.as_mut_ptr().cast(),
                out.len(),
                None,
            )
        }
        .is_ok()
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        use windows::Win32::System::Memory::{MEM_RELEASE, VirtualFreeEx};
        // SAFETY: allocated in `of`, in this process handle; not used after.
        unsafe {
            let _ = VirtualFreeEx(self.process, self.at, 0, MEM_RELEASE);
            let _ = CloseHandle(self.process);
        }
    }
}

fn u64_at(buf: &[u8], at: usize) -> u64 {
    buf.get(at..at + 8)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

fn i32_at(buf: &[u8], at: usize) -> i32 {
    buf.get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, i32::from_le_bytes)
}

/// The notification area's icons (Windows 10), hidden ones first, Windows' own last; none on
/// Windows 11.
pub fn tray_icons() -> Vec<TrayIcon> {
    let mut icons = Vec::new();
    for (toolbar, system) in tray_toolbars() {
        let Some(count) = send(toolbar, TB_BUTTONCOUNT, 0, 0) else {
            continue;
        };
        let Some(remote) = Remote::of(toolbar) else {
            continue;
        };
        for index in 0..count.min(64) {
            // TBBUTTON (64-bit): iBitmap, idCommand, fsState, fsStyle, 6 reserved, dwData, iString.
            let mut button = [0u8; 32];
            if send(toolbar, TB_GETBUTTON, index, remote.address(0)) != Some(1)
                || !remote.read(remote.address(0) as usize, &mut button)
            {
                continue;
            }
            let command = i32_at(&button, 4);
            if button[8] & TBSTATE_HIDDEN != 0 {
                continue;
            }
            // The tray's data for the button: the program's window, its icon's id, its message,
            // two reserved words, then the icon.
            let data = u64_at(&button, 16);
            let mut tray = [0u8; 32];
            if data == 0 || !remote.read(data as usize, &mut tray) {
                continue;
            }
            let icon = u64_at(&tray, 24) as isize;
            if icon == 0 {
                continue;
            }
            let tip = send(
                toolbar,
                TB_GETBUTTONTEXTW,
                command as usize,
                remote.address(TEXT_AT),
            )
            .filter(|&len| len > 0 && len < (REMOTE_SIZE - TEXT_AT) / 2)
            .map(|len| {
                let mut text = vec![0u8; len * 2];
                if !remote.read(remote.address(TEXT_AT) as usize, &mut text) {
                    return String::new();
                }
                let units: Vec<u16> = text
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            })
            .unwrap_or_default();
            icons.push(TrayIcon {
                toolbar: toolbar.0 as isize,
                command,
                icon,
                tip,
                system,
            });
        }
    }
    icons
}

/// Clicks a notification area icon as the mouse would on the taskbar: the click goes to the
/// toolbar at the icon's place, and Explorer passes it on to the program the way the program
/// asked for (its menu, its window, Windows' own panels).
pub fn click_tray(toolbar: isize, command: i32, click: TrayClick) {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN,
        WM_RBUTTONUP,
    };
    const MK_LBUTTON: usize = 0x0001;
    const MK_RBUTTON: usize = 0x0002;
    let bar = hwnd(toolbar);
    let Some(index) = send(bar, TB_COMMANDTOINDEX, command as usize, 0) else {
        return;
    };
    // The program (or Windows' panel) takes the front for its menu or panel, so a click
    // elsewhere closes the menu again.
    allow_front();
    let Some(remote) = Remote::of(bar) else {
        return;
    };
    let mut rect = [0u8; 16];
    if send(bar, TB_GETITEMRECT, index, remote.address(0)) != Some(1)
        || !remote.read(remote.address(0) as usize, &mut rect)
    {
        return;
    }
    let (left, top, right, bottom) = (
        i32_at(&rect, 0),
        i32_at(&rect, 4),
        i32_at(&rect, 8),
        i32_at(&rect, 12),
    );
    let (x, y) = ((left + right) / 2, (top + bottom) / 2);
    let at = LPARAM(((y & 0xFFFF) << 16 | (x & 0xFFFF)) as isize);
    let post = |msg: u32, keys: usize| {
        // SAFETY: posting a message to a window; a window gone makes it fail, ignored.
        let _ = unsafe { PostMessageW(Some(bar), msg, WPARAM(keys), at) };
    };
    post(WM_MOUSEMOVE, 0);
    match click {
        TrayClick::Left => {
            post(WM_LBUTTONDOWN, MK_LBUTTON);
            post(WM_LBUTTONUP, 0);
        }
        TrayClick::Double => {
            post(WM_LBUTTONDOWN, MK_LBUTTON);
            post(WM_LBUTTONUP, 0);
            post(WM_LBUTTONDBLCLK, MK_LBUTTON);
            post(WM_LBUTTONUP, 0);
        }
        TrayClick::Right => {
            post(WM_RBUTTONDOWN, MK_RBUTTON);
            post(WM_RBUTTONUP, 0);
        }
    }
}

/// The taskbar clock's click (Windows 10: the calendar), or Windows 11's notifications.
pub fn open_calendar() {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};
    let clock = find_child(None, None, w!("Shell_TrayWnd"))
        .and_then(|tray| find_child(Some(tray), None, w!("TrayNotifyWnd")))
        .and_then(|notify| find_child(Some(notify), None, w!("TrayClockWClass")));
    allow_front();
    match clock {
        Some(clock) => {
            let at = LPARAM((8 << 16) | 8);
            // SAFETY: posting messages to a window; a window gone makes them fail, ignored.
            unsafe {
                let _ = PostMessageW(Some(clock), WM_LBUTTONDOWN, WPARAM(1), at);
                let _ = PostMessageW(Some(clock), WM_LBUTTONUP, WPARAM(0), at);
            }
        }
        None => open_panel(false),
    }
}

/// SH is in front (the user just clicked it): any program may take the front next, for the
/// menu, window or panel the click opens.
fn allow_front() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: a plain call; refused when SH isn't in front, which changes nothing.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// Opens a pinned file or program (a shortcut, an exe) as a double click on the desktop would.
pub fn launch(path: &std::path::Path) {
    use windows::core::HSTRING;
    allow_front();
    let file = HSTRING::from(path.as_os_str());
    let dir = path.parent().map(|d| HSTRING::from(d.as_os_str()));
    // SAFETY: plain shell call; the strings outlive it.
    let _ = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &file,
            PCWSTR::null(),
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
}

/// Asks a window to close, as its close button would.
pub fn close_window(raw: isize) {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    allow_front();
    // SAFETY: posting a message to a window; a window gone makes it fail, ignored.
    let _ = unsafe { PostMessageW(Some(hwnd(raw)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Windows' own menu at the pointer, with `items` (`None`: a separator); the index of the item
/// chosen, if one was. Waits until the menu closes.
pub fn popup_menu(items: &[Option<String>]) -> Option<usize> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_SEPARATOR, MF_STRING,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
    };
    use windows::core::HSTRING;
    // SAFETY: a menu made, shown and destroyed here; the strings outlive the calls.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (ix, item) in items.iter().enumerate() {
            let _ = match item {
                Some(text) => {
                    let text = HSTRING::from(text.as_str());
                    AppendMenuW(menu, MF_STRING, ix + 1, &text)
                }
                None => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
            };
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&raw mut at);
        let owner = GetForegroundWindow();
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0,
            at.x,
            at.y,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        usize::try_from(chosen.0)
            .ok()
            .filter(|&c| c > 0)
            .map(|c| c - 1)
    }
}
