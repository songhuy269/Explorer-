//! Another program's window in an SH tab: Brave (with the user's profile: Shields, bookmarks,
//! extensions, passwords, accounts), the Claude desktop app and the others of [`DockApp`], kept
//! over the tab's content area. None can be embedded as a component, so SH takes their own window
//! in.
//!
//! - Brave, PowerShell, the second Claude account: a new window is opened for the tab, and closes
//!   with it.
//! - Claude, ChatGPT, Zalo, Telegram Air, Notepad++, "Quản lý công việc": the program's one main window is taken
//!   in (the program is opened first if it isn't showing one, through its Start menu entry if need
//!   be, so Microsoft Store copies open too); closing the tab quits the program ([`quit`]).
//!
//! A new window is caught as Windows shows it (a WinEvent hook on the UI thread, [`watch`]) and
//! hidden at once, so it doesn't flash on the desktop before it moves into the tab. Several tabs
//! may wait for their programs at once, each with a watch of its own.
//!
//! What a docked program does with its window (shows, hides, moves it) is followed through hooks
//! on that program's process only ([`guard`]): events of every other program, the mouse pointer's
//! moves among them, never reach SH.
//!
//! The window stays a top-level window of its own, owned by Arke's (`GWLP_HWNDPARENT`), not a
//! child: a child window is never the active one, and Chromium's address bar and its suggestions
//! then took no keys. Owned, it is always above Arke's window, hides when Arke is minimized, has
//! no taskbar button, and takes the keyboard as any window does. Arke places it over the tab's
//! paper in screen coordinates, and again whenever its own window moves (a subclass of Arke's
//! window sees `WM_WINDOWPOSCHANGED`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE,
    GetClassNameW, GetClientRect, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowThreadProcessId, HWND_TOP, IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible,
    IsZoomed, OBJID_WINDOW, PostMessageW, SW_HIDE, SW_RESTORE, SW_SHOWNA, SW_SHOWNOACTIVATE,
    SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, ShowWindowAsync, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_CLOSE, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_LOCATIONCHANGE, GWLP_HWNDPARENT, GetWindowRect, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER,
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
    /// The ChatGPT desktop app: its main window.
    ChatGpt,
    /// Zalo PC: its main window.
    Zalo,
    /// Telegram Air (Tauri, so WebView2 in a plain window): its main window.
    TelegramAir,
    /// Windows PowerShell in a console window of its own per tab, started in a folder.
    PowerShell,
    /// SH: "Quản lý công việc" (songhuy269/quanlycv), a portable program run from its own
    /// folder (its data sits beside it): found where it was last seen, or picked once.
    Tasks,
    /// SH: Notepad++ (one window, its files in tabs of its own).
    NotepadPp,
    /// SH: Claude's website in a Brave app window with a profile of its own, for a second
    /// Claude account beside the Claude app's (each keeps its own sign-in).
    Claude2,
    /// SH: the photo library "Kho Ảnh" (`photos.rs`): its page in a Brave app window with a
    /// profile of its own.
    Photos,
}

/// SH: a link the next Brave window SH opens shows (see [`open_url_next`]).
static PENDING_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// SH: the next Brave tab SH opens shows `url` instead of a new tab page.
pub fn open_url_next(url: String) {
    if let Ok(mut pending) = PENDING_URL.lock() {
        *pending = Some(url);
    }
}

/// SH: opens `url` in the docked Brave window `child`: the window is made Brave's last active
/// one, then Brave is handed the link, which it opens as a tab there. Off the UI thread.
pub fn open_url_in(child: isize, url: String) {
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    // SAFETY: a plain window call; SH is in front (it just handled the link).
    let _ = unsafe { SetForegroundWindow(hwnd(child)) };
    let Some(exe) = DockApp::Brave.exe() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("brave-link".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = std::process::Command::new(exe).arg(url).spawn();
        });
}

/// SH: the folder of the second Claude account's own Brave profile, below `%LOCALAPPDATA%\\SH`.
/// Its name in a Brave process's command line tells that Brave from the user's.
const CLAUDE2_PROFILE: &str = "ClaudeAccount2";

/// The same for the photo library's page.
const PHOTOS_PROFILE: &str = "KhoAnhTab";

/// Which program's `pid` (a `brave.exe`) is: the user's Brave, or one SH started with a profile
/// of its own.
fn brave_of(pid: u32) -> DockApp {
    let line = super::takeover::command_line_of(pid).unwrap_or_default();
    if line.contains(CLAUDE2_PROFILE) {
        DockApp::Claude2
    } else if line.contains(PHOTOS_PROFILE) {
        DockApp::Photos
    } else {
        DockApp::Brave
    }
}

/// SH: where "Quản lý công việc" is, as SH last saw or was told it.
static TASKS_EXE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Tells where "Quản lý công việc" is (from SH's settings, or a file picked).
pub fn set_tasks_exe(path: Option<PathBuf>) {
    if let Ok(mut exe) = TASKS_EXE.lock() {
        *exe = path;
    }
}

/// SH: where "Kho Ảnh" is, as SH last saw or was told it.
static PHOTOS_EXE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Tells where "Kho Ảnh" is (from SH's settings, or a file picked).
pub fn set_photos_exe(path: Option<PathBuf>) {
    if let Ok(mut exe) = PHOTOS_EXE.lock() {
        *exe = path;
    }
}

/// Where "Kho Ảnh" was started from.
pub fn photos_exe() -> Option<PathBuf> {
    PHOTOS_EXE.lock().ok().and_then(|e| e.clone())
}

/// The program file of the process that owns a window.
pub fn window_exe(window: isize) -> Option<PathBuf> {
    let mut pid = 0u32;
    // SAFETY: window is a window handle; pid is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd(window), Some(&raw mut pid)) };
    super::taskbar::process_exe(pid)
}

/// Whether a program file name (lowercase) is "Quản lý công việc"'s: its builds are named
/// `QuanLyCongViec.exe`, `QuanLyCongViec_App.exe`, `QuanLyCongViec_App_v7.exe`...
fn is_tasks_name(name: &str) -> bool {
    (name.starts_with("quanlycongviec") || name.starts_with("quanly-congviec"))
        && name.ends_with(".exe")
}

/// Whether a program file name (lowercase) is "Kho Ảnh"'s.
fn is_photos_name(name: &str) -> bool {
    name.starts_with("khoanh") && name.ends_with(".exe")
}

/// Looks for a portable program, by its file name, where a download is usually unpacked: the Desktop, Downloads
/// and Documents (three folders deep), and in `X:\\Downloads` and `X:\\<folder>` on each drive.
fn find_portable(folder: &str, is_name: fn(&str) -> bool) -> Option<PathBuf> {
    let mut budget = 30_000;
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let mut roots: Vec<PathBuf> = home
        .iter()
        .flat_map(|h| {
            ["Desktop", "Downloads", "Documents", r"OneDrive\Desktop"]
                .iter()
                .map(move |d| h.join(d))
        })
        .collect();
    roots
        .extend(('C'..='H').flat_map(|d| {
            [folder, "Downloads"].map(|name| PathBuf::from(format!(r"{d}:\{name}")))
        }));
    roots
        .iter()
        .find_map(|root| newest_in(root, 3, &mut budget, is_name))
}

/// The newest build named so in `dir`, else in its folders `depth` deep.
fn newest_in(
    dir: &std::path::Path,
    depth: u32,
    budget: &mut u32,
    is_name: fn(&str) -> bool,
) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    let mut found: Vec<PathBuf> = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_file() && is_name(&name) {
            found.push(entry.path());
            continue;
        }
        if kind.is_dir() && depth > 0 && !name.starts_with('.') && name != "node_modules" {
            subdirs.push(entry.path());
        }
    }
    // Several builds side by side: the newest file.
    if let Some(newest) = found
        .into_iter()
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
    {
        return Some(newest);
    }
    subdirs
        .into_iter()
        .find_map(|d| newest_in(&d, depth - 1, budget, is_name))
}

impl DockApp {
    /// The image names of the processes its windows belong to, lowercase. A console window is
    /// reported as its host's or its shell's, depending on the Windows version.
    const fn processes(self) -> &'static [&'static str] {
        match self {
            Self::Brave => &["brave.exe"],
            Self::Claude => &["claude.exe"],
            Self::ChatGpt => &["chatgpt.exe"],
            Self::Zalo => &["zalo.exe"],
            // The second: its builds from before Tauri, made with Electron.
            Self::TelegramAir => &["telegram_air.exe", "telegram air.exe"],
            Self::PowerShell => &["conhost.exe", "openconsole.exe", "powershell.exe"],
            Self::Tasks => &[],
            Self::NotepadPp => &["notepad++.exe"],
            Self::Claude2 | Self::Photos => &["brave.exe"],
        }
    }

    /// Whether a process image name (lowercase) is one of its processes.
    fn is_process(self, name: &str) -> bool {
        match self {
            Self::Tasks => is_tasks_name(name),
            _ => self.processes().contains(&name),
        }
    }

    /// The window class its main windows must have, if one is required.
    const fn class(self) -> Option<&'static str> {
        match self {
            Self::Brave | Self::Claude2 | Self::Photos => Some(CHROME_CLASS),
            Self::PowerShell => Some("ConsoleWindowClass"),
            Self::Claude | Self::ChatGpt | Self::Zalo | Self::TelegramAir | Self::Tasks => None,
            Self::NotepadPp => Some("Notepad++"),
        }
    }

    /// Its name in the Start menu, to open it from there (`Get-StartApps`).
    const fn start_name(self) -> &'static str {
        match self {
            Self::Brave | Self::Claude2 => "Brave",
            Self::Claude => "Claude",
            Self::ChatGpt => "ChatGPT",
            Self::Zalo => "Zalo",
            Self::TelegramAir => "Telegram Air",
            Self::PowerShell => "Windows PowerShell",
            Self::Tasks => "QuanLyCongViec",
            Self::Photos => "KhoAnh",
            Self::NotepadPp => "Notepad++",
        }
    }

    /// Whether the tab opens a window of its own (Brave), or takes the program's one main
    /// window (Claude).
    pub const fn own_window(self) -> bool {
        matches!(self, Self::Brave | Self::PowerShell | Self::Claude2)
    }

    /// SH: whether its close button only hides it in the notification area, so closing its
    /// tab ends its processes too.
    pub const fn lingers(self) -> bool {
        matches!(
            self,
            Self::Claude | Self::ChatGpt | Self::Zalo | Self::TelegramAir
        )
    }

    /// Whether starting it again while it runs shows its window instead of a second copy
    /// (Claude, ChatGPT, Zalo). "Quản lý công việc" would open a second copy on the same data.
    pub const fn single_instance(self) -> bool {
        matches!(
            self,
            Self::Claude | Self::ChatGpt | Self::Zalo | Self::TelegramAir | Self::NotepadPp
        )
    }

    /// Where the program is installed, when it is a plain install SH can start directly.
    pub fn exe(self) -> Option<PathBuf> {
        let local = || std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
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
            Self::Claude2 => Self::Brave.exe(),
            Self::Claude => {
                // Installed per user: the launcher at the top, the app in `app-<version>`.
                let root = local()?.join("AnthropicClaude");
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
            Self::Zalo => {
                let path = local()?.join(r"Programs\Zalo\Zalo.exe");
                path.is_file().then_some(path)
            }
            Self::TelegramAir => [
                ("LOCALAPPDATA", r"Telegram Air\telegram_air.exe"),
                ("ProgramFiles", r"Telegram Air\telegram_air.exe"),
                ("LOCALAPPDATA", r"Programs\Telegram Air\Telegram Air.exe"),
            ]
            .into_iter()
            .filter_map(|(root, tail)| Some(PathBuf::from(std::env::var_os(root)?).join(tail)))
            .find(|path| path.is_file()),
            // The Microsoft Store's: started through the Start menu.
            Self::ChatGpt => None,
            Self::PowerShell => None,
            Self::NotepadPp => ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
                .iter()
                .filter_map(std::env::var_os)
                .map(|root| PathBuf::from(root).join(r"Notepad++\notepad++.exe"))
                .find(|path| path.is_file()),
            Self::Tasks => {
                // The newest build in the folder it was last seen in (a new one dropped beside
                // it is taken), else a search.
                let known = TASKS_EXE.lock().ok().and_then(|e| e.clone());
                known
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .and_then(|dir| newest_in(dir, 0, &mut 1_000, is_tasks_name))
                    .or_else(|| find_portable("QuanLyCongViec", is_tasks_name))
            }
            // The one picked or found before, whatever its name; else a search.
            Self::Photos => photos_exe()
                .filter(|exe| exe.is_file())
                .or_else(|| find_portable("KhoAnh", is_photos_name)),
        }
    }

    /// Starts it: Brave opens a new window; the others show their window (starting if they
    /// aren't running), from their exe or else their Start menu entry. Blocking (looking through
    /// the disk or the Start menu): call it off the UI thread.
    pub fn launch(self, dir: Option<&std::path::Path>) -> std::io::Result<()> {
        if self == Self::PowerShell {
            // Through conhost, so it gets a console window of its own (not a tab of Windows
            // Terminal, which keeps all its windows in one process).
            let system = system32();
            let mut command = std::process::Command::new(system.join("conhost.exe"));
            command
                .arg(system.join(r"WindowsPowerShell\v1.0\powershell.exe"))
                .arg("-NoExit");
            if let Some(dir) = dir {
                command
                    .arg("-Command")
                    .arg(set_location(dir))
                    .current_dir(dir);
            }
            return command.spawn().map(drop);
        }
        if self == Self::Photos {
            return launch_photos();
        }
        if let Some(exe) = self.exe() {
            let mut command = std::process::Command::new(&exe);
            // Its data file sits beside it, wherever it is started from.
            if let Some(dir) = exe.parent() {
                command.current_dir(dir);
            }
            if self == Self::Brave {
                command.arg("--new-window");
                // SH: a link opened in SH (SH as the default browser) opens in the new window.
                if let Some(url) = PENDING_URL.lock().ok().and_then(|mut u| u.take()) {
                    command.arg(url);
                }
            }
            if self == Self::Claude2 {
                match super::claude_links::prepare(&sh_folder()) {
                    Ok(folder) => {
                        let mut load = std::ffi::OsString::from("--load-extension=");
                        load.push(folder);
                        command.arg(load);
                    }
                    Err(e) => log::warn!("the second Claude's links stay in its Brave: {e}"),
                }
                app_page(&mut command, CLAUDE2_PROFILE, "https://claude.ai/");
            }
            return command.spawn().map(drop);
        }
        if self == Self::Tasks {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        // The app's ID in the Start menu (a Store app's AUMID, or a desktop app's own), opened
        // through the shell as the Start menu opens it.
        let id = start_menu_id(self.start_name()).ok_or(std::io::ErrorKind::NotFound)?;
        std::process::Command::new("explorer.exe")
            .arg(format!(r"shell:AppsFolder\{id}"))
            .spawn()
            .map(drop)
    }
}

/// `%LOCALAPPDATA%\\SH`.
fn sh_folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("SH")
}

/// Makes `brave` show `page` as an app (no tab strip, no address bar), in a Brave of its own: its
/// own `profile` folder, so its own sign-in.
fn app_page(brave: &mut std::process::Command, profile: &str, page: &str) {
    let folder = sh_folder().join(profile);
    let mut dir = std::ffi::OsString::from("--user-data-dir=");
    dir.push(&folder);
    brave
        .arg(dir)
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        // Brave works out by itself whether other windows cover this one. Back in sight with its
        // tab it was taken for covered a while longer: it stayed blank and lost the first press.
        .arg("--disable-features=CalculateNativeWinOcclusion")
        .arg(format!("--app={page}"));
}

/// Starts the photo library's server, if none runs, and opens its page. An error of the kind
/// `NotFound` when the program itself isn't.
fn launch_photos() -> std::io::Result<()> {
    let exe = DockApp::Photos.exe().ok_or(std::io::ErrorKind::NotFound)?;
    let other = |what: String| std::io::Error::other(what);
    let page = super::photos::page(&exe).map_err(|e| other(format!("{}: {e}", exe.display())))?;
    set_photos_exe(Some(exe));
    let opened = DockApp::Brave
        .exe()
        .ok_or_else(|| other("no Brave to show it".into()))
        .and_then(|brave| {
            let mut command = std::process::Command::new(brave);
            app_page(&mut command, PHOTOS_PROFILE, &page);
            command.spawn().map(drop)
        });
    if opened.is_err() {
        super::photos::end_soon();
    }
    opened
}

/// The ID of the Start menu's app called `name`, to open it by (`shell:AppsFolder\\<id>`). Blocking;
/// starts COM on the calling thread.
fn start_menu_id(name: &str) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN,
        SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    use windows::core::w;
    let text = |item: &IShellItem, form: SIGDN| {
        // SAFETY: a shell call on an item; the string it gives is copied, then freed once.
        unsafe {
            let raw = item.GetDisplayName(form).ok()?;
            let copy = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as *const _));
            copy
        }
    };
    let _com = super::fileops::Com::init().ok()?;
    // SAFETY: COM is started on this thread; the name is a NUL-terminated literal.
    let apps: IShellItem =
        unsafe { SHCreateItemFromParsingName(w!("shell:AppsFolder"), None) }.ok()?;
    // SAFETY: as above.
    let items = unsafe { apps.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) }.ok()?;
    loop {
        let mut slot = [None];
        let mut fetched = 0u32;
        // SAFETY: as above; slot has room for the one item asked for.
        let next = unsafe { items.Next(&mut slot, Some(&raw mut fetched)) };
        if next.is_err() || fetched == 0 {
            return None;
        }
        let item = slot[0].take()?;
        if text(&item, SIGDN_NORMALDISPLAY).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return text(&item, SIGDN_PARENTRELATIVEPARSING);
        }
    }
}

/// `C:\\Windows\\System32`.
fn system32() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("System32")
}

/// PowerShell's command to go to `dir` (single quotes doubled inside its quotes).
fn set_location(dir: &std::path::Path) -> String {
    format!(
        "Set-Location -LiteralPath '{}'",
        dir.to_string_lossy().replace('\'', "''")
    )
}

/// Opens PowerShell as administrator in `dir`, in a window of its own: Windows asks first (UAC),
/// and keeps other programs, SH too, from taking an elevated window in.
pub fn open_admin_powershell(dir: Option<&std::path::Path>) -> std::io::Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    let exe = HSTRING::from(
        system32()
            .join(r"WindowsPowerShell\v1.0\powershell.exe")
            .as_os_str(),
    );
    let params = match dir {
        Some(dir) => format!("-NoExit -Command \"{}\"", set_location(dir)),
        None => "-NoExit".to_owned(),
    };
    let params = HSTRING::from(params);
    // SAFETY: plain strings that live through the call; no window owns the prompt.
    let result = unsafe { ShellExecuteW(None, w!("runas"), &exe, &params, None, SW_SHOWNORMAL) };
    // Values above 32 mean it started; the user saying no to UAC is one of the others.
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(std::io::ErrorKind::PermissionDenied.into())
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
    let class_name = usize::try_from(len)
        .ok()
        .and_then(|len| class.get(..len))
        .map(String::from_utf16_lossy)
        .unwrap_or_default();
    // Brave's browser windows are Chromium's, PowerShell's a console; the other programs are
    // matched by process alone.
    if app.class().is_some_and(|wanted| class_name != wanted) {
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
    if child || tool || owned || !process_name(hwnd).is_some_and(|name| app.is_process(&name)) {
        return false;
    }
    // Both are Brave: a tab waiting for one must not take the other's window.
    match app {
        DockApp::Brave | DockApp::Claude2 | DockApp::Photos => brave_of(pid_of(hwnd)) == app,
        _ => true,
    }
}

/// Whether `hwnd` is of the class Tauri gives a program's own windows (its helpers have others).
fn is_tauri_window(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: a plain query into a buffer of the given length.
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    usize::try_from(len)
        .ok()
        .and_then(|len| class.get(..len))
        .is_some_and(|name| String::from_utf16_lossy(name) == "Tauri Window")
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

/// `app`'s main window on show: the biggest of its visible, titled main windows (programs keep
/// hidden helper windows with titles too, which showed as an empty tab). Found whatever folder
/// the program was installed in. Telegram Air's also while it is hidden in the notification area:
/// started again it only brings a window forward that shows already, so nothing would come.
pub fn main_window(app: DockApp) -> Option<isize> {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut (DockApp, Vec) passed below, valid until EnumWindows
        // returns.
        let (app, found) = unsafe { &mut *(lparam.0 as *mut (DockApp, Vec<(i64, isize)>)) };
        // SAFETY: plain queries on a window handle from EnumWindows.
        let titled = unsafe { GetWindowTextLengthW(hwnd) } > 0;
        // SAFETY: as above.
        let on_show = unsafe { IsWindowVisible(hwnd) }.as_bool();
        let shown = titled && (on_show || *app == DockApp::TelegramAir && is_tauri_window(hwnd));
        if shown && is_main_window(hwnd, *app) {
            let mut rect = RECT::default();
            // SAFETY: a plain query with a valid out pointer.
            let area = if unsafe { GetWindowRect(hwnd, &raw mut rect) }.is_ok() {
                i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top)
            } else {
                0
            };
            found.push((area, hwnd.0 as isize));
        }
        BOOL(1)
    }
    let mut state: (DockApp, Vec<(i64, isize)>) = (app, Vec::new());
    // SAFETY: the callback only uses the address of `state` while EnumWindows runs.
    let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut state) as isize)) };
    state
        .1
        .into_iter()
        .max_by_key(|(area, _)| *area)
        .map(|(_, w)| w)
}

/// A tab waiting for its program's window: the program, the windows it shouldn't take, and the
/// windows caught for it (hidden as they showed).
struct Watch {
    id: WatchId,
    app: DockApp,
    before: HashSet<isize>,
    caught: Vec<isize>,
}

/// Names one [`watch`].
pub type WatchId = u64;

thread_local! {
    /// The watches running (UI thread). Several at once: a session with Brave, Claude and Zalo
    /// opens them together, and each tab must get its own program's window. The hook is out of
    /// context: its calls come on the thread that set it, from its message loop.
    static WATCHES: RefCell<Vec<Watch>> = const { RefCell::new(Vec::new()) };
    /// The hook behind them, there while any watch runs.
    static WATCH_HOOK: std::cell::Cell<Option<HWINEVENTHOOK>> = const { std::cell::Cell::new(None) };
    static NEXT_WATCH: std::cell::Cell<WatchId> = const { std::cell::Cell::new(1) };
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
    let raw = hwnd.0 as isize;
    let taken = WATCHES.with_borrow_mut(|watches| {
        if watches.iter().any(|w| w.caught.contains(&raw)) {
            return false;
        }
        let fits: Vec<usize> = watches
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.before.contains(&raw) && is_main_window(hwnd, w.app))
            .map(|(ix, _)| ix)
            .collect();
        // The first tab still without a window; more of them than tabs go to the first.
        let ix = fits
            .iter()
            .copied()
            .find(|&ix| watches[ix].caught.is_empty())
            .or_else(|| fits.first().copied());
        ix.is_some_and(|ix| {
            watches[ix].caught.push(raw);
            true
        })
    });
    if taken {
        // Hidden at once, before it is drawn on the desktop; docking shows it in the tab.
        // SAFETY: a window call on a handle the event named.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

/// Starts watching for `app`'s next new window (any not in `before`), to catch and hide it as it
/// shows. Ended by [`unwatch`]. UI thread.
pub fn watch(app: DockApp, before: HashSet<isize>) -> WatchId {
    if WATCH_HOOK.get().is_none() {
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
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if !hook.is_invalid() {
            WATCH_HOOK.set(Some(hook));
        }
    }
    let id = NEXT_WATCH.replace(NEXT_WATCH.get() + 1);
    WATCHES.with_borrow_mut(|watches| {
        watches.push(Watch {
            id,
            app,
            before,
            caught: Vec::new(),
        });
    });
    id
}

/// Ends the watch `id`, keeping `keep` (the window its tab takes) hidden for docking. Any other
/// window it caught was hidden as it showed and would stay hidden for good, its tabs with it:
/// a new Brave window made for the tab is closed, another program's is shown again. The other
/// watches go on. UI thread.
pub fn unwatch(id: WatchId, keep: Option<isize>) {
    let (ended, last) = WATCHES.with_borrow_mut(|watches| {
        let at = watches.iter().position(|w| w.id == id);
        (at.map(|at| watches.remove(at)), watches.is_empty())
    });
    if last && let Some(hook) = WATCH_HOOK.take() {
        // SAFETY: the hook was set by `watch` and is removed once.
        let _ = unsafe { UnhookWinEvent(hook) };
    }
    if let Some(watch) = ended {
        let_go(&watch, keep);
    }
}

fn let_go(watch: &Watch, keep: Option<isize>) {
    for &caught in &watch.caught {
        if Some(caught) == keep || DOCKED.with_borrow(|d| d.contains_key(&caught)) {
            continue;
        }
        let window = hwnd(caught);
        // SAFETY: plain window calls on a handle; a window gone makes them fail, ignored.
        unsafe {
            if watch.app.own_window() {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            } else {
                let _ = ShowWindow(window, SW_SHOWNA);
            }
        }
    }
}

/// The window the watch `id` caught, if any yet. Cheap: nothing is asked of Windows.
pub fn caught(id: WatchId) -> Option<isize> {
    WATCHES.with_borrow(|watches| {
        watches
            .iter()
            .find(|w| w.id == id)
            .and_then(|w| w.caught.first().copied())
    })
}

/// The window for the watch `id`: the one it caught, or one of its program's found showing that
/// wasn't there before.
pub fn new_window(id: WatchId) -> Option<isize> {
    if let Some(caught) = caught(id) {
        return Some(caught);
    }
    let (app, before) = WATCHES.with_borrow(|watches| {
        watches
            .iter()
            .find(|w| w.id == id)
            .map(|w| (w.app, w.before.clone()))
    })?;
    app_windows(app).into_iter().find(|w| !before.contains(w))
}

/// SH: as SH quits, every docked window goes back to being a window of its own where it is
/// (Brave's and PowerShell's then close, as their tab would have them): none is left hidden and
/// owned by a window that is gone, with its tabs still open. UI thread.
pub fn release_all() {
    for id in WATCHES.with_borrow(|w| w.iter().map(|w| w.id).collect::<Vec<_>>()) {
        unwatch(id, None);
    }
    let all: Vec<(isize, Styles)> =
        DOCKED.with_borrow(|d| d.iter().map(|(&w, v)| (w, v.styles)).collect());
    for (raw, styles) in all {
        let window = hwnd(raw);
        let name = process_name(window).unwrap_or_default();
        if name == "brave.exe" {
            close_to_desktop(raw, styles);
        } else if DockApp::PowerShell.processes().contains(&name.as_str()) {
            close(raw);
        } else if let Some(app) = [
            DockApp::Claude,
            DockApp::ChatGpt,
            DockApp::Zalo,
            DockApp::TelegramAir,
            DockApp::NotepadPp,
            DockApp::Tasks,
        ]
        .into_iter()
        .find(|a| a.is_process(&name))
        {
            // As their tab closing would: they quit with SH.
            quit(raw, styles, app, true);
        } else {
            undock(raw, styles, on_screen(window).unwrap_or(GIVEN_BACK));
        }
    }
}

/// Where a window given back goes when its place isn't known.
const GIVEN_BACK: (i32, i32, i32, i32) = (120, 120, 1280, 860);

/// A docked window: its owner (Arke's window) and where it goes in the owner's client area
/// (physical pixels), while shown.
#[derive(Clone, Copy)]
struct Docked {
    owner: isize,
    at: Option<(i32, i32, i32, i32)>,
    /// Its styles from before, to give it back when it hides itself (SH).
    styles: Styles,
    /// SH: Claude, ChatGPT, Zalo, Telegram Air: while their tab is hidden the window is moved off the
    /// screens ([`park`]) instead of hidden. Hidden, their page stopped drawing and showed black
    /// for a while when the tab came back; moved back, it shows at once, as it was.
    park: bool,
    /// The place it was last given and the one it took instead: a program with a least size of its
    /// own (Zalo in a narrow pane) never gets there, and isn't moved again on every frame.
    settled: Option<(RECT, RECT)>,
    /// The place it is being moved to, how often within the last moment, and since when: a program
    /// that moves its window back each time is let have its way ([`put`]).
    tried: Option<(RECT, u32, std::time::Instant)>,
}

/// Moves to one place within a second before a program that undoes them is left alone.
const MOST_TRIES: u32 = 12;

thread_local! {
    /// The docked windows (UI thread).
    static DOCKED: RefCell<HashMap<isize, Docked>> = RefCell::new(HashMap::new());
    /// The guard hooks ([`on_guard`]) on each docked program's process, by its id.
    static GUARDS: RefCell<HashMap<u32, [HWINEVENTHOOK; 2]>> = RefCell::new(HashMap::new());
}

/// The docked windows again, for [`rescue`], which may run on any thread.
static RESCUE: std::sync::Mutex<Vec<(isize, Styles)>> = std::sync::Mutex::new(Vec::new());

/// SH is crashing: its docked windows, hidden or off the screens, go back to the desktop as
/// windows of their own, so nothing open in them is lost out of sight. Waits for no lock, and asks
/// nothing of a program that hangs.
pub fn rescue() {
    let Ok(docked) = RESCUE.try_lock() else {
        return;
    };
    for &(raw, styles) in docked.iter() {
        let window = hwnd(raw);
        let at = on_screen(window).unwrap_or(GIVEN_BACK);
        // SAFETY: plain window calls on a handle; a window gone makes them fail, ignored. The last
        // two are handed to the window's own thread.
        unsafe {
            if IsHungAppWindow(window).as_bool() {
                continue;
            }
            let _ = SetWindowLongPtrW(window, GWLP_HWNDPARENT, 0);
            let _ = SetWindowLongPtrW(window, GWL_STYLE, styles.style & !(WS_VISIBLE.0 as isize));
            let _ = SetWindowLongPtrW(window, GWL_EXSTYLE, styles.ex);
            let _ = SetWindowPos(
                window,
                None,
                at.0,
                at.1,
                at.2.max(320),
                at.3.max(240),
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
            );
            let _ = ShowWindowAsync(window, SW_SHOWNA);
        }
    }
}

/// Keeps docked windows where SH puts them. Programs show and move their own windows (Zalo on a
/// new message, Electron apps restoring their size): one whose tab is hidden is hidden again, one
/// that moved is put back, or it would cover SH's tab strip and take its clicks.
unsafe extern "system" fn on_guard(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    let raw = hwnd.0 as isize;
    let Some(docked) = DOCKED.with_borrow(|d| d.get(&raw).copied()) else {
        if event == EVENT_OBJECT_SHOW {
            raise_if_from_docked(hwnd);
        }
        return;
    };
    // The program hid its own window while its tab shows (Claude's close button: it goes on in the
    // notification area): it is given back, hidden, as its own window, and the tab docks it again
    // or says it was closed. Showing it against the program's will left it stuck.
    // A hide SH made comes with `at` cleared first; one already undone shows the window visible.
    // Only for those programs (`park`), and not when Windows hides the window with SH's (SH
    // minimized, Show desktop): Brave's was let go then, and later showed up on the desktop on its
    // own, out of SH.
    let owner_out = owner_out(docked.owner);
    if event == EVENT_OBJECT_HIDE
        && docked.park
        && !owner_out
        && docked.at.is_some()
        // SAFETY: a plain query on the handle the event named.
        && !unsafe { IsWindowVisible(hwnd) }.as_bool()
    {
        forget(raw);
        // SAFETY: plain window calls on the handle; it stays hidden.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, docked.styles.style);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, docked.styles.ex);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
        return;
    }
    match docked.at {
        Some(at) => {
            // Hidden with SH's window: Windows shows it again with SH's.
            if event != EVENT_OBJECT_HIDE && !owner_out {
                put(raw, docked.owner, at);
            }
        }
        None if docked.park => park(raw),
        None => {
            // SAFETY: plain window calls on a handle the event named.
            unsafe {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
                    );
                }
            }
        }
    }
}

/// Whether SH's window `owner` is minimized or hidden: Windows then keeps the windows it owns out
/// of sight itself, and shows them again with it.
fn owner_out(owner: isize) -> bool {
    let owner = hwnd(owner);
    // SAFETY: plain queries on a handle; a window gone answers false.
    unsafe { IsIconic(owner).as_bool() || !IsWindowVisible(owner).as_bool() }
}

/// Follows what the process `pid` does with its windows (UI thread): shows, hides and moves come to
/// [`on_guard`]. Only that process's: a hook on every process brought each move of the mouse
/// pointer and every list and dialog of every program through SH's UI thread, all day long.
fn guard(pid: u32) {
    if pid == 0 || GUARDS.with_borrow(|g| g.contains_key(&pid)) {
        return;
    }
    // Shows and hides, then moves: not the events between them (focus, selection, state), which a
    // file dialog or a list sends by the thousand (a ChatGPT "Add files" dialog froze for long).
    let hook = |event_from: u32, event_to: u32| {
        // SAFETY: an out-of-context hook with a callback that lives for the program; removed by
        // `drop_guards`, on this thread.
        unsafe {
            SetWinEventHook(
                event_from,
                event_to,
                None,
                Some(on_guard),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        }
    };
    let hooks = [
        hook(EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
        hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    ];
    GUARDS.with_borrow_mut(|g| g.insert(pid, hooks));
}

/// Ends the hooks on processes with nothing docked any more, except those just asked to close: the
/// question they may ask first still comes to the front ([`raise_if_from_docked`]).
fn drop_guards() {
    let docked: HashSet<u32> =
        DOCKED.with_borrow(|d| d.keys().map(|&window| pid_of(hwnd(window))).collect());
    let gone: Vec<[HWINEVENTHOOK; 2]> = GUARDS.with_borrow_mut(|guards| {
        guards
            .extract_if(|pid, _| !docked.contains(pid) && !is_closing(*pid))
            .map(|(_, hooks)| hooks)
            .collect()
    });
    for hook in gone.into_iter().flatten().filter(|h| !h.is_invalid()) {
        // SAFETY: set by `guard` on this thread, removed once.
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

/// Our subclass of Arke's window (`SetWindowSubclass`'s id).
const SUBCLASS_ID: usize = 0x5348_444B;

/// Arke's window, subclassed: when it moves, the docked windows it shows move with it.
unsafe extern "system" fn owner_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{WM_MOVE, WM_WINDOWPOSCHANGED};
    // SAFETY: the subclass passes every message on to the window's own procedure.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_WINDOWPOSCHANGED || msg == WM_MOVE {
        let owner = hwnd.0 as isize;
        let shown: Vec<(isize, (i32, i32, i32, i32))> = DOCKED.with_borrow(|d| {
            d.iter()
                .filter(|(_, v)| v.owner == owner)
                .filter_map(|(k, v)| v.at.map(|at| (*k, at)))
                .collect()
        });
        for (child, at) in shown {
            put(child, owner, at);
        }
    }
    result
}

/// Moves `child` to `at` in `owner`'s client area (physical pixels), shown, if it isn't there.
fn put(child: isize, owner: isize, at: (i32, i32, i32, i32)) {
    let mut origin = POINT { x: at.0, y: at.1 };
    let mut now = RECT::default();
    // With SH minimized, its client area is far off the screens: the window was shown there and
    // counted as open on its own, instead of coming back with SH's.
    if owner_out(owner) {
        return;
    }
    // SAFETY: plain window calls with valid pointers; a window gone makes them fail, ignored.
    unsafe {
        // A program that hangs would hang SH with it: every call below waits for it. The next
        // frame, or its own first move, puts it in place.
        if IsHungAppWindow(self::hwnd(child)).as_bool() {
            return;
        }
        if !ClientToScreen(self::hwnd(owner), &raw mut origin).as_bool() {
            return;
        }
        let (w, h) = (at.2.max(1), at.3.max(1));
        let wanted = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + w,
            bottom: origin.y + h,
        };
        let settled = DOCKED.with_borrow(|d| d.get(&child).and_then(|v| v.settled));
        let there = GetWindowRect(self::hwnd(child), &raw mut now).is_ok()
            && (now == wanted || settled == Some((wanted, now)));
        let window = self::hwnd(child);
        let visible = IsWindowVisible(window).as_bool();
        let iconic = IsIconic(window).as_bool();
        let zoomed = IsZoomed(window).as_bool();
        if there && visible && !iconic && !zoomed {
            return;
        }
        // The same place again and again: the program moves itself back at every move, and the two
        // would go on forever, each at full speed.
        let fought = DOCKED.with_borrow_mut(|d| {
            let Some(v) = d.get_mut(&child) else {
                return false;
            };
            let same = |at: &RECT, since: &std::time::Instant| {
                *at == wanted && since.elapsed() < std::time::Duration::from_secs(1)
            };
            match &mut v.tried {
                Some((at, count, since)) if same(at, since) => {
                    *count += 1;
                    if *count > MOST_TRIES {
                        v.settled = Some((wanted, now));
                    }
                    *count > MOST_TRIES
                }
                tried => {
                    *tried = Some((wanted, 1, std::time::Instant::now()));
                    false
                }
            }
        });
        if fought && visible {
            return;
        }
        // SH: maximized by itself (a double click on its own title bar): back to normal, or it
        // keeps a full-screen size of its own under the tab's place, drawn wrong.
        if zoomed {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        // SH: minimized (Show desktop, the program's own minimize), it comes back first.
        if iconic {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        let _ = SetWindowPos(
            window,
            None,
            origin.x,
            origin.y,
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let mut got = RECT::default();
        if GetWindowRect(window, &raw mut got).is_ok() {
            DOCKED.with_borrow_mut(|d| {
                if let Some(v) = d.get_mut(&child) {
                    v.settled = (got != wanted).then_some((wanted, got));
                }
            });
        }
        // Shown with ShowWindow, not SetWindowPos: the program hears WM_SHOWWINDOW, which
        // Chromium and Electron wait for before they paint again (a window shown without it
        // stayed empty until the program showed it itself).
        if !visible {
            let _ = ShowWindow(window, SW_SHOWNA);
            wake(child);
        }
    }
}

/// SH: gets a docked window drawing again when it shows nothing: it is shown, resized by a
/// pixel and back (the program lays out and paints anew), and redrawn.
pub fn wake(child: isize) {
    let window = hwnd(child);
    let mut now = RECT::default();
    // SAFETY: plain window calls on a handle; a window gone makes them fail, ignored.
    unsafe {
        if !IsWindow(Some(window)).as_bool() {
            return;
        }
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        if GetWindowRect(window, &raw mut now).is_ok() {
            let (w, h) = (now.right - now.left, now.bottom - now.top);
            let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE;
            let _ = SetWindowPos(window, None, 0, 0, w, (h - 1).max(1), flags);
            let _ = SetWindowPos(window, None, 0, 0, w, h, flags);
        }
        let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
            Some(window),
            None,
            None,
            windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN
                | windows::Win32::Graphics::Gdi::RDW_UPDATENOW
                | windows::Win32::Graphics::Gdi::RDW_FRAME,
        );
    }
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

/// Takes the window `child` into Arke's window `parent`: owned by it, without its frame, off
/// the taskbar, hidden until [`place`] shows it. Returns its styles from before, for [`undock`].
pub fn dock(child: isize, parent: isize) -> Option<Styles> {
    let (raw, owner) = (child, parent);
    let (child, parent) = (hwnd(child), hwnd(parent));
    let parked;
    // SAFETY: plain window calls on handles; a window gone in the meantime makes them fail,
    // which is handled.
    let styles = unsafe {
        if !IsWindow(Some(child)).as_bool() {
            return None;
        }
        // Out of maximized or minimized, so it takes the size it is given.
        let _ = ShowWindow(child, SW_RESTORE);
        let _ = ShowWindow(child, SW_HIDE);
        let style = GetWindowLongPtrW(child, GWL_STYLE);
        let ex = GetWindowLongPtrW(child, GWL_EXSTYLE);
        // SH: a window that draws its own title bar (Claude, ChatGPT: its client area is the
        // whole window) keeps its styles: without its frame styles, Chromium (Electron) placed
        // clicks and the text caret off from the pointer. One with Windows' title bar (and
        // Brave, as before) loses its frame.
        let (mut outer, mut inner) = (RECT::default(), RECT::default());
        let name = process_name(child).unwrap_or_default();
        // Claude, ChatGPT and Zalo (Electron, their own title bars) always keep theirs: measured
        // on a window just made (after signing in), the test below could take one for framed.
        let electron = matches!(
            name.as_str(),
            "claude.exe" | "chatgpt.exe" | "zalo.exe" | "telegram air.exe"
        );
        parked = electron || name == "telegram_air.exe";
        let own_frame = electron
            || name != "brave.exe"
                && GetWindowRect(child, &raw mut outer).is_ok()
                && GetClientRect(child, &raw mut inner).is_ok()
                && (outer.right - outer.left) - (inner.right - inner.left) <= 2
                && (outer.bottom - outer.top) - (inner.bottom - inner.top) <= 2;
        let frame = (WS_CAPTION
            | WS_THICKFRAME
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_CHILD)
            .0 as isize;
        if !own_frame {
            let _ = SetWindowLongPtrW(child, GWL_STYLE, (style & !frame) | WS_POPUP.0 as isize);
        }
        // Off the taskbar: it is part of Arke now (an owned window has no button of its own).
        let _ = SetWindowLongPtrW(child, GWL_EXSTYLE, ex & !(WS_EX_APPWINDOW.0 as isize));
        let _ = SetWindowLongPtrW(child, GWLP_HWNDPARENT, owner);
        let _ = SetWindowPos(
            child,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER | SWP_HIDEWINDOW,
        );
        // Moves of Arke's window move it too (once per window; the same id replaces it).
        let _ = SetWindowSubclass(parent, Some(owner_proc), SUBCLASS_ID, 0);
        Styles { style, ex }
    };
    DOCKED.with_borrow_mut(|d| {
        d.insert(
            raw,
            Docked {
                owner,
                at: None,
                styles,
                park: parked,
                settled: None,
                tried: None,
            },
        )
    });
    if let Ok(mut rescue) = RESCUE.lock() {
        rescue.retain(|(window, _)| *window != raw);
        rescue.push((raw, styles));
    }
    guard(pid_of(child));
    drop_guards();
    Some(styles)
}

/// SH: the docked window `child` goes to another of SH's windows, `parent` (its tab was dragged
/// there), hidden until [`place`] shows it. `false` when it isn't docked any more.
pub fn rehome(child: isize, parent: isize) -> bool {
    let known = DOCKED.with_borrow_mut(|d| {
        d.get_mut(&child).map(|v| {
            v.owner = parent;
            v.at = None;
            v.settled = None;
        })
    });
    if known.is_none() {
        return false;
    }
    // SAFETY: plain window calls on handles; a window gone makes them fail, ignored.
    unsafe {
        let _ = SetWindowLongPtrW(hwnd(child), GWLP_HWNDPARENT, parent);
        let _ = SetWindowSubclass(hwnd(parent), Some(owner_proc), SUBCLASS_ID, 0);
    }
    true
}

/// Gives a docked window back to the desktop as the normal window it was, at `x, y` (screen,
/// physical pixels), `width × height`.
pub fn undock(child: isize, styles: Styles, at: (i32, i32, i32, i32)) {
    forget(child);
    let child = hwnd(child);
    // SAFETY: plain window calls on a handle; a window gone makes them fail, which is ignored.
    unsafe {
        if !IsWindow(Some(child)).as_bool() {
            return;
        }
        let _ = ShowWindow(child, SW_HIDE);
        let _ = SetWindowLongPtrW(child, GWLP_HWNDPARENT, 0);
        let _ = SetWindowLongPtrW(child, GWL_STYLE, styles.style);
        let _ = SetWindowLongPtrW(child, GWL_EXSTYLE, styles.ex);
        let _ = SetWindowPos(
            child,
            Some(HWND_TOP),
            at.0,
            at.1,
            at.2.max(320),
            at.3.max(240),
            SWP_FRAMECHANGED,
        );
        // Shown with ShowWindow so the program hears it and paints (see `put`).
        let _ = ShowWindow(child, SW_SHOWNA);
    }
    wake(child.0 as isize);
}

/// Puts the docked window at `x, y` in its owner's client area (physical pixels) at
/// `width × height`, shown, or hides it. Cheap to call on every frame: a window already there is
/// left alone.
pub fn place(child: isize, x: i32, y: i32, width: i32, height: i32, shown: bool) {
    let at = (x, y, width, height);
    let owner = DOCKED.with_borrow_mut(|d| {
        d.get_mut(&child).map(|v| {
            v.at = shown.then_some(at);
            (v.owner, v.park)
        })
    });
    let Some((owner, parked)) = owner else {
        return;
    };
    if shown {
        put(child, owner, at);
    } else if parked {
        park(child);
    } else {
        // SAFETY: plain window calls on a handle; a window gone makes them fail, ignored.
        unsafe {
            if IsHungAppWindow(hwnd(child)).as_bool() {
                // It takes the message once it answers again; SH doesn't wait (see `put`).
                let _ = ShowWindowAsync(hwnd(child), SW_HIDE);
            } else if IsWindowVisible(hwnd(child)).as_bool() {
                let _ = SetWindowPos(
                    hwnd(child),
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
                );
            }
        }
    }
}

/// Puts every docked window whose tab shows in its place, if it isn't there: one left alone while
/// its program hung ([`put`]), or moved without SH hearing of it. Cheap when all are in place.
pub fn settle() {
    let shown: Vec<(isize, isize, (i32, i32, i32, i32))> = DOCKED.with_borrow(|d| {
        d.iter()
            .filter_map(|(&window, v)| v.at.map(|at| (window, v.owner, at)))
            .collect()
    });
    for (window, owner, at) in shown {
        put(window, owner, at);
    }
}

/// SH: moves a shown docked window off every screen, to the right of them all, at the size it
/// has: it stays shown, so its program goes on drawing, and comes back at once ([`put`]).
/// A hidden one (still opening) is left hidden.
fn park(child: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    };
    let window = hwnd(child);
    let mut now = RECT::default();
    // SAFETY: plain queries and a move on a handle; a window gone makes them fail, ignored.
    unsafe {
        if !IsWindowVisible(window).as_bool()
            || GetWindowRect(window, &raw mut now).is_err()
            || IsHungAppWindow(window).as_bool()
        {
            return;
        }
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 64;
        if now.left >= x {
            return;
        }
        let _ = SetWindowPos(
            window,
            None,
            x,
            now.top,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
        );
    }
}

/// SH: where the window is on the screen (`x, y, width, height`), unless it is off every
/// screen ([`park`]ed), so a window given back never lands out of sight.
fn on_screen(window: HWND) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    let mut at = RECT::default();
    // SAFETY: plain queries; a window gone makes the first fail.
    unsafe {
        GetWindowRect(window, &raw mut at).ok()?;
        let (left, top) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        let right = left + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let bottom = top + GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let seen = at.right > left + 40
            && at.left < right - 40
            && at.bottom > top + 40
            && at.top < bottom - 40;
        seen.then_some((at.left, at.top, at.right - at.left, at.bottom - at.top))
    }
}

/// Whether the pointer is over a docked window (or a window in it).
pub fn docked_at_cursor() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint,
    };
    let mut at = POINT::default();
    // SAFETY: plain queries with a valid out pointer.
    let root = unsafe {
        if GetCursorPos(&raw mut at).is_err() {
            return false;
        }
        GetAncestor(WindowFromPoint(at), GA_ROOT)
    };
    // The photo library's floating box lies over SH's windows: what is let go there stays.
    DOCKED.with_borrow(|d| d.contains_key(&(root.0 as isize)))
        || super::photo_box::is_box(root.0 as isize)
}

/// Whether the docked window still exists (the user may have closed it from inside).
pub fn alive(child: isize) -> bool {
    // SAFETY: IsWindow accepts any handle.
    unsafe { IsWindow(Some(hwnd(child))) }.as_bool()
        // SH: given back when it hid itself ([`on_guard`]): no longer the tab's.
        && DOCKED.with_borrow(|d| d.contains_key(&child))
}

/// Whether the window still exists, docked or not (a hidden one too).
pub fn exists(child: isize) -> bool {
    // SAFETY: IsWindow accepts any handle.
    unsafe { IsWindow(Some(hwnd(child))) }.as_bool()
}

/// The window is no longer docked here.
fn forget(child: isize) {
    DOCKED.with_borrow_mut(|d| d.remove(&child));
    if let Ok(mut rescue) = RESCUE.lock() {
        rescue.retain(|(window, _)| *window != child);
    }
    drop_guards();
}

thread_local! {
    /// SH: programs whose docked window was just closed from SH, with when: a question they
    /// ask before closing ("Close all tabs?") comes to the front too (UI thread).
    static CLOSING: RefCell<Vec<(u32, std::time::Instant)>> = const { RefCell::new(Vec::new()) };
}

/// Whether `pid` was asked to close within the last minute ([`CLOSING`]).
fn is_closing(pid: u32) -> bool {
    CLOSING.with_borrow_mut(|c| {
        c.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(60));
        c.iter().any(|(p, _)| *p == pid)
    })
}

fn pid_of(window: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: window is a window handle; pid is a valid out pointer.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) };
    pid
}

/// SH: a window that a docked program shows on its own, unowned (a question before closing
/// several tabs, a window a page opens), comes in front of SH and takes the keyboard; it was
/// left behind SH's window, out of sight. Not while SH waits for a window to dock.
fn raise_if_from_docked(window: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{WS_EX_LAYERED, WS_EX_TRANSPARENT};
    const CLICK_THROUGH: isize = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SetForegroundWindow,
    };
    if WATCHES.with_borrow(|w| !w.is_empty()) {
        return;
    }
    // Not in the middle of a drag (a program's drag image, a window a drop opens): taking the
    // front then would end the drag.
    // SAFETY: plain key state queries.
    if unsafe {
        GetAsyncKeyState(i32::from(VK_LBUTTON.0)) < 0
            || GetAsyncKeyState(i32::from(VK_RBUTTON.0)) < 0
    } {
        return;
    }
    let pid = pid_of(window);
    let docked = DOCKED.with_borrow(|d| d.keys().any(|&k| pid_of(hwnd(k)) == pid));
    if pid == 0 || !(docked || is_closing(pid)) {
        return;
    }
    let mut rect = RECT::default();
    // SAFETY: plain queries and window calls on a handle the hook named.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_STYLE);
        let ex = GetWindowLongPtrW(window, GWL_EXSTYLE);
        if style & WS_CHILD.0 as isize != 0
            || ex & WS_EX_TOOLWINDOW.0 as isize != 0
            || ex & CLICK_THROUGH == CLICK_THROUGH
            || GetWindow(window, GW_OWNER).is_ok()
            || !IsWindowVisible(window).as_bool()
            || GetWindowRect(window, &raw mut rect).is_err()
            || rect.right - rect.left < 120
            || rect.bottom - rect.top < 60
        {
            return;
        }
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let _ = SetWindowPos(window, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        let _ = SetForegroundWindow(window);
    }
}

/// SH: closes a docked window (Brave's) the way its own close button would, as a window of its
/// own again, where it was: if it asks first ("Close all tabs?"), the question shows in front,
/// and a "No" leaves the window on the desktop instead of hidden.
pub fn close_to_desktop(child: isize, styles: Styles) {
    let window = hwnd(child);
    let pid = pid_of(window);
    CLOSING.with_borrow_mut(|c| c.push((pid, std::time::Instant::now())));
    let size = on_screen(window).unwrap_or(GIVEN_BACK);
    undock(child, styles, size);
    // SAFETY: plain window calls; SH is in front, so it may hand the front to the window.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(window);
        let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// SH: asks the docked window to close and leaves it docked: a question it asks first
/// ("Close all tabs?") shows over it, in the tab, and a "No" leaves everything as it was.
pub fn ask_close(child: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: plain calls; posting to a window gone fails, ignored.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = PostMessageW(Some(hwnd(child)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// SH: a program tab closed: the program quits. Its window goes back to the desktop where it
/// is and is asked to close, so a question it asks first ("Save changes?") shows in front; a
/// program whose close button only hides it in the notification area (Claude, ChatGPT, Zalo)
/// has its process ended shortly after ([`end_if_left`]), by SH started again for that alone when
/// SH itself is quitting (`at_exit`).
pub fn quit(child: isize, styles: Styles, app: DockApp, at_exit: bool) {
    let pid = pid_of(hwnd(child));
    close_to_desktop(child, styles);
    if app == DockApp::Photos && !at_exit {
        super::photos::end_soon();
    }
    if !app.lingers() || pid == 0 {
        return;
    }
    if app == DockApp::TelegramAir {
        // Shown again by SH after it hid itself once, it takes its window for hidden still, and
        // its close does nothing: it stayed on the desktop, and running.
        // SAFETY: a request to the window's own thread; a window gone makes it fail, ignored.
        let _ = unsafe { ShowWindowAsync(hwnd(child), SW_HIDE) };
    }
    if at_exit {
        // Not ended blindly later: SH started again right away (an update) docks the same window
        // in its restored tab, and its program was then killed under it.
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .args([END_ARG, &pid.to_string(), &child.to_string()])
                .spawn();
        }
        return;
    }
    let _ = std::thread::Builder::new()
        .name("dock-quit".into())
        .spawn(move || end_if_left(pid, child));
}

/// The command line flag of [`end_if_left`] in a process of its own: `SH.exe --dock-end <pid>
/// <window>`.
pub const END_ARG: &str = "--dock-end";

/// Waits a moment, then ends process `pid` (and its children) if its window `child` is still
/// hidden and nobody's: a tab opened again meanwhile docks the same window, which then stays.
/// Only that process: ending every Claude by name killed one just docked again, and froze its tab.
pub fn end_if_left(pid: u32, child: isize) {
    use std::os::windows::process::CommandExt as _;
    /// `CREATE_NO_WINDOW`
    const NO_WINDOW: u32 = 0x0800_0000;
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let window = hwnd(child);
    // SAFETY: plain queries on a handle; a window gone answers false.
    let left = unsafe {
        IsWindow(Some(window)).as_bool()
            && !IsWindowVisible(window).as_bool()
            && GetWindow(window, GW_OWNER).is_err()
    };
    if left && pid_of(window) == pid {
        let _ = std::process::Command::new(system32().join("taskkill.exe"))
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(NO_WINDOW)
            .status();
    }
}

/// Asks the docked window to close, as its close button would.
pub fn close(child: isize) {
    forget(child);
    // SAFETY: posting a message to a window handle; a window gone makes it fail, ignored.
    let _ = unsafe { PostMessageW(Some(hwnd(child)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_an_app_of_the_start_menu() {
        // On every Windows with a desktop (Server 2025 has no "Windows PowerShell" there).
        let id = start_menu_id("file explorer").expect("in the Start menu");
        assert_eq!(id, "Microsoft.Windows.Explorer");
        assert_eq!(start_menu_id("no such program at all"), None);
    }

    #[test]
    fn tells_the_tasks_program_by_its_name() {
        assert!(is_tasks_name("quanlycongviec_app_v7.exe"));
        assert!(!is_tasks_name("quanlycongviec.zip"));
        assert!(is_photos_name("khoanh.exe"));
        assert!(!is_photos_name("khoanh.zip"));
    }

    /// Several tabs waiting at once each keep a watch of their own.
    #[test]
    fn watches_end_one_at_a_time() {
        let first = watch(DockApp::NotepadPp, HashSet::new());
        let second = watch(DockApp::Zalo, HashSet::new());
        assert!(WATCH_HOOK.get().is_some());
        unwatch(first, None);
        assert!(WATCHES.with_borrow(|w| w.iter().any(|w| w.id == second)));
        assert!(WATCH_HOOK.get().is_some(), "the other still waits");
        unwatch(second, None);
        assert!(WATCH_HOOK.get().is_none());
    }
}
