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

fn process_exe(pid: u32) -> Option<PathBuf> {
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
