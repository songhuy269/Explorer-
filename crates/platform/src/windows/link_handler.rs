//! SH: SH as a web browser Windows can send links to, so a link clicked in Claude, ChatGPT, Zalo
//! or anywhere opens in a Brave tab inside SH. Registered for the current user only
//! (`HKEY_CURRENT_USER`): a `SH.URL` class whose open command is `SH.exe --url "%1"`, and SH under
//! the browsers Windows lists in Settings › Default apps, where the user picks it once (Windows
//! doesn't let a program make itself the default).

use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};
use windows::core::PCWSTR;

/// The command line flag the open command passes a link with.
pub const URL_ARG: &str = "--url";
const PROG_ID: &str = "SH.URL";
const CLIENT: &str = r"Software\Clients\StartMenuInternet\SH";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Sets one string value (`name` `None`: the key's default) under HKCU\`key`, making the key.
fn set(key: &str, name: Option<&str>, value: &str) -> bool {
    let key_w = wide(key);
    let mut handle = HKEY::default();
    // SAFETY: key_w is NUL-terminated and outlives the call; handle is a valid out pointer.
    let made = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &raw mut handle,
            None,
        )
    };
    if made.is_err() {
        return false;
    }
    let name_w = name.map(wide);
    let data = wide(value);
    // SAFETY: the data is a NUL-terminated UTF-16 string, passed as bytes with its length.
    let written = unsafe {
        let bytes = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2);
        RegSetValueExW(
            handle,
            name_w
                .as_ref()
                .map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())),
            None,
            REG_SZ,
            Some(bytes),
        )
    };
    // SAFETY: the key was opened above and is closed once.
    let _ = unsafe { RegCloseKey(handle) };
    written.is_ok()
}

/// Registers SH (at `exe`) as a browser for http and https links. Cheap: done at each start, so
/// the command follows SH if it moved.
pub fn register(exe: &Path) -> bool {
    let exe = exe.display().to_string();
    let open = format!("\"{exe}\" {URL_ARG} \"%1\"");
    let icon = format!("\"{exe}\",0");
    let classes = format!(r"Software\Classes\{PROG_ID}");
    [
        set(&classes, None, "SH Link"),
        set(&classes, Some("URL Protocol"), ""),
        set(&format!(r"{classes}\DefaultIcon"), None, &icon),
        set(&format!(r"{classes}\shell\open\command"), None, &open),
        set(CLIENT, None, "SH"),
        set(&format!(r"{CLIENT}\DefaultIcon"), None, &icon),
        set(
            &format!(r"{CLIENT}\shell\open\command"),
            None,
            &format!("\"{exe}\""),
        ),
        set(
            &format!(r"{CLIENT}\Capabilities"),
            Some("ApplicationName"),
            "SH",
        ),
        set(
            &format!(r"{CLIENT}\Capabilities"),
            Some("ApplicationDescription"),
            "SH: web links open in a Brave tab inside SH",
        ),
        set(
            &format!(r"{CLIENT}\Capabilities\URLAssociations"),
            Some("http"),
            PROG_ID,
        ),
        set(
            &format!(r"{CLIENT}\Capabilities\URLAssociations"),
            Some("https"),
            PROG_ID,
        ),
        set(
            r"Software\RegisteredApplications",
            Some("SH"),
            &format!(r"{CLIENT}\Capabilities"),
        ),
    ]
    .iter()
    .all(|ok| *ok)
}

/// Opens Settings › Default apps, where the user picks the web browser. Through Explorer, on
/// a process of its own: nothing here waits on the shell.
pub fn open_default_apps() {
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
    let _ = std::process::Command::new(std::path::PathBuf::from(windir).join("explorer.exe"))
        .arg("ms-settings:defaultapps")
        .spawn();
}
