//! Brave in an Arke tab: Brave's own window, with the user's profile (Shields, bookmarks,
//! extensions, passwords, accounts), made a child of Arke's window and kept over the tab's
//! content area. Brave can't be embedded as a component, so Arke opens a new Brave window,
//! finds it among the top-level windows, and takes it in (`SetParent`).
//!
//! Brave keeps running as its own process: Arke only places, shows and hides the window, and
//! asks it to close when the tab closes.

use std::collections::HashSet;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowThreadProcessId, HWND_TOP, IsWindow, IsWindowVisible,
    PostMessageW, SW_RESTORE, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetParent, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE, WS_CAPTION, WS_CHILD,
    WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};
use windows::core::{BOOL, PWSTR};

/// The class of Chromium's browser windows.
const CHROME_CLASS: &str = "Chrome_WidgetWin_1";

/// Where Brave is installed: per machine (64- or 32-bit Program Files) or per user.
pub fn brave_exe() -> Option<PathBuf> {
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

/// Opens a new Brave window at `url` (Brave's own new-tab page when empty). Brave already
/// running opens the window in its process and the started one exits.
pub fn launch(exe: &std::path::Path, url: &str) -> std::io::Result<()> {
    let mut command = std::process::Command::new(exe);
    command.arg("--new-window");
    if !url.is_empty() {
        command.arg(url);
    }
    command.spawn().map(drop)
}

/// The image file name of the process that owns `hwnd`, lowercase (`brave.exe`).
fn process_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: hwnd is a window handle from EnumWindows; pid is a valid out pointer.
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

/// Whether `hwnd` is a top-level Brave browser window: Chromium's class, visible, with a title,
/// not owned by another window (menus and popups are), in `brave.exe`.
fn is_brave_window(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: hwnd comes from EnumWindows; class is writable for its length.
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    let chromium = usize::try_from(len)
        .ok()
        .and_then(|len| class.get(..len))
        .is_some_and(|name| String::from_utf16_lossy(name) == CHROME_CLASS);
    if !chromium {
        return false;
    }
    // SAFETY: plain queries on a window handle from EnumWindows.
    let shown = unsafe { IsWindowVisible(hwnd) }.as_bool()
        && unsafe { GetWindowTextLengthW(hwnd) } > 0
        && unsafe { GetWindow(hwnd, GW_OWNER) }.is_err();
    shown && process_name(hwnd).as_deref() == Some("brave.exe")
}

/// Brave's browser windows open now, as raw handles.
pub fn brave_windows() -> HashSet<isize> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if is_brave_window(hwnd) {
            // SAFETY: lparam is the &mut HashSet passed below, valid until EnumWindows returns.
            let found = unsafe { &mut *(lparam.0 as *mut HashSet<isize>) };
            found.insert(hwnd.0 as isize);
        }
        BOOL(1)
    }
    let mut found: HashSet<isize> = HashSet::new();
    // Ignored: `each` never stops the enumeration; the windows found are the answer.
    // SAFETY: the callback only uses the address of `found` while EnumWindows runs.
    let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut found) as isize)) };
    found
}

/// A Brave window that wasn't open in `before` (the one just launched), if it has appeared.
pub fn new_brave_window(before: &HashSet<isize>) -> Option<isize> {
    brave_windows().into_iter().find(|w| !before.contains(w))
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut core::ffi::c_void)
}

/// Takes Brave's window `child` into Arke's window `parent`: a child window without its frame,
/// hidden until [`place`] shows it.
pub fn dock(child: isize, parent: isize) -> bool {
    let (child, parent) = (hwnd(child), hwnd(parent));
    // SAFETY: plain window calls on handles that were checked to exist; a window gone in the
    // meantime makes them fail, which is handled.
    unsafe {
        if !IsWindow(Some(child)).as_bool() {
            return false;
        }
        // Out of maximized or minimized, so it takes the size it is given.
        let _ = ShowWindow(child, SW_RESTORE);
        let style = GetWindowLongPtrW(child, GWL_STYLE);
        let frame = (WS_POPUP
            | WS_CAPTION
            | WS_THICKFRAME
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX)
            .0 as isize;
        let _ = SetWindowLongPtrW(child, GWL_STYLE, (style & !frame) | WS_CHILD.0 as isize);
        // Off the taskbar: it is part of Arke now.
        let ex = GetWindowLongPtrW(child, GWL_EXSTYLE);
        let _ = SetWindowLongPtrW(child, GWL_EXSTYLE, ex & !(WS_EX_APPWINDOW.0 as isize));
        if SetParent(child, Some(parent)).is_err() {
            return false;
        }
        let _ = SetWindowPos(
            child,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        );
    }
    true
}

/// Puts the docked window at `x, y` (in its parent's client area, physical pixels) at
/// `width × height`, shown, or hides it.
pub fn place(child: isize, x: i32, y: i32, width: i32, height: i32, shown: bool) {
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

/// Whether the docked window still exists (the user may have closed Brave's last tab).
pub fn alive(child: isize) -> bool {
    // SAFETY: IsWindow accepts any handle.
    unsafe { IsWindow(Some(hwnd(child))) }.as_bool()
}

/// Asks the docked window to close, as its close button would (its tabs close with it).
pub fn close(child: isize) {
    // SAFETY: posting a message to a window handle; a window gone makes it fail, ignored.
    let _ = unsafe { PostMessageW(Some(hwnd(child)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
