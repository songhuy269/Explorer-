//! SH: links pressed in the second Claude account's tab open in SH's Brave tab. That tab is a Brave
//! with a profile of its own ([`super::brave_dock`]), which opened them itself, in a window outside
//! SH where the user is signed in to nothing. A small extension, loaded into that profile alone,
//! hands them to SH the way browsers talk to programs: Brave starts `SH.exe` with the extension's
//! address (a "native messaging host"), writes the link to its input and reads the answer.

use std::io::{Error, ErrorKind, Read, Result, Write};
use std::path::{Path, PathBuf};

/// What Brave starts SH with, first: the extension's address. Its name comes from the `key` in its
/// manifest.
pub const ORIGIN: &str = "chrome-extension://ffmdgikgpbfloekkemafilihjcankbmi/";
/// The host's name, as the extension calls it.
const HOST: &str = "sh.claude.links";
/// Its files, written beside the profile.
const FILES: [(&str, &str); 4] = [
    ("manifest.json", include_str!("claude_links/manifest.json")),
    ("leaves.js", include_str!("claude_links/leaves.js")),
    ("page.js", include_str!("claude_links/page.js")),
    ("background.js", include_str!("claude_links/background.js")),
];
/// Far longer than any link.
const LONGEST: u32 = 1 << 20;

/// Writes the extension below `home` and tells Brave how to reach SH; the extension's folder.
///
/// # Errors
/// A file can't be written.
pub fn prepare(home: &Path) -> Result<PathBuf> {
    let folder = home.join("ClaudeLinks");
    std::fs::create_dir_all(&folder)?;
    for (name, text) in FILES {
        write(&folder.join(name), text)?;
    }
    let host = serde_json::json!({
        "name": HOST,
        "description": "Opens links in SH's Brave tab",
        "path": std::env::current_exe()?,
        "type": "stdio",
        "allowed_origins": [ORIGIN],
    });
    let file = home.join("ClaudeLinks.host.json");
    write(&file, &host.to_string())?;
    let file = file.display().to_string();
    // Where Brave looks: its own place, and Chrome's, which it shares.
    for browser in [r"BraveSoftware\Brave-Browser", r"Google\Chrome"] {
        let key = format!(r"Software\{browser}\NativeMessagingHosts\{HOST}");
        if !super::link_handler::set(&key, None, &file) {
            log::warn!("the second Claude's links: {browser} isn't told of SH");
        }
    }
    Ok(folder)
}

fn write(path: &Path, text: &str) -> Result<()> {
    if std::fs::read(path).is_ok_and(|there| there == text.as_bytes()) {
        return Ok(());
    }
    std::fs::write(path, text)
}

/// `SH.exe` started by Brave: reads one link, has `open` take it, and answers how that went.
///
/// # Errors
/// What came isn't a link, or Brave went away.
pub fn answer(
    mut from: impl Read,
    mut to: impl Write,
    open: impl FnOnce(&str) -> bool,
) -> Result<()> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > LONGEST {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut message = vec![0; length as usize];
    from.read_exact(&mut message)?;
    let message: serde_json::Value = serde_json::from_slice(&message).map_err(Error::other)?;
    let ok = message["url"]
        .as_str()
        .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .is_some_and(open);
    let said = serde_json::json!({ "ok": ok }).to_string();
    to.write_all(
        &u32::try_from(said.len())
            .map_err(Error::other)?
            .to_le_bytes(),
    )?;
    to.write_all(said.as_bytes())?;
    to.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(message: &str) -> (Option<String>, String) {
        let mut sent = u32::try_from(message.len()).unwrap().to_le_bytes().to_vec();
        sent.extend_from_slice(message.as_bytes());
        let (mut opened, mut back) = (None, Vec::new());
        answer(&sent[..], &mut back, |url| {
            opened = Some(url.to_owned());
            true
        })
        .unwrap();
        assert_eq!(
            back[..4],
            u32::try_from(back.len() - 4).unwrap().to_le_bytes()
        );
        (opened, String::from_utf8(back.split_off(4)).unwrap())
    }

    #[test]
    fn claude_links_only_web_links_are_opened() {
        let (opened, back) = said(r#"{"url":"https://github.com/a?b=1&c"}"#);
        assert_eq!(opened.as_deref(), Some("https://github.com/a?b=1&c"));
        assert_eq!(back, r#"{"ok":true}"#);
        for odd in [r#"{"url":"file:///C:/a.exe"}"#, r#"{"url":"--quit"}"#, "{}"] {
            assert_eq!(said(odd), (None, r#"{"ok":false}"#.to_owned()));
        }
        assert!(answer(&[255; 8][..], Vec::new(), |_| true).is_err());
    }
}
