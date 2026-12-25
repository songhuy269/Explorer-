//! SH: what earlier builds left under the name of the program SH is made from (Arke), moved to
//! SH's own at the first start of a build that goes by it: the settings and data folders, the
//! shortcuts and the saved passwords. The search service, which takes an administrator, is
//! replaced where Settings › Search updates it (`arke-indexd`'s `install.rs`).
//!
//! Nothing is thrown away: what can't be moved is copied, and what SH already has stays.

use std::io;
use std::path::Path;

/// The name before.
const OLD: &str = "Arke";

/// Moves what `from` holds into `to`, whole when there is no `to` yet; else entry by entry, what
/// `to` has already staying where it is. Whether anything is left in `from`.
fn move_folder(from: &Path, to: &Path) -> io::Result<bool> {
    if !to.exists() {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::rename(from, to).is_ok() {
            return Ok(false);
        }
        std::fs::create_dir_all(to)?;
    }
    let mut left = false;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(new_file_name(&entry.file_name().to_string_lossy()));
        if target.exists() {
            left = true;
            continue;
        }
        if std::fs::rename(entry.path(), &target).is_err() {
            // Held open by a scanner or a program: a copy does as well.
            copy(&entry.path(), &target)?;
            left = true;
        }
    }
    if !left {
        let _ = std::fs::remove_dir(from);
    }
    Ok(left)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return std::fs::copy(from, to).map(drop);
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// The logs' names; every other file keeps its own.
fn new_file_name(name: &str) -> &str {
    match name {
        // Beside the log this start has open.
        "arke.log" | "arke.old.log" => "sh.old.log",
        other => other,
    }
}

/// Moves it all, for the copy at `exe`. After the build before has quit, and before the settings
/// are read. Quick once done: it looks at a few names.
#[cfg(windows)]
pub(crate) fn take_over(exe: &Path) {
    use crate::paths;
    if paths::is_portable() {
        return;
    }
    // The original program, installed beside SH, keeps what is its own: SH takes a copy of the
    // settings and builds the rest anew.
    let original = crate::uninstall::other_copies(exe).iter().any(|other| {
        other
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("arke.exe"))
    });
    let env = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
    if let Some(root) = paths::roaming_root() {
        let (from, to) = (root.join(OLD), root.join(paths::APP_DIR));
        // Once SH has settings of its own, whatever is there is the original's or a leftover.
        if from.is_dir() && !to.join("settings.json").exists() {
            let done = if original {
                copy(&from, &to).map(|()| true)
            } else {
                move_folder(&from, &to)
            };
            log::info!("settings of the earlier builds taken over (any left behind: {done:?})");
        }
        for link in [
            crate::platform::programs::shortcuts::start_menu_shortcut(&root),
            crate::platform::programs::shortcuts::autostart_shortcut(&root),
        ] {
            rename_shortcut(&link, exe);
        }
    }
    if !original && let Some(root) = env("LOCALAPPDATA") {
        let from = root.join(OLD);
        if from.is_dir() {
            let done = move_folder(&from, &root.join(paths::APP_DIR));
            log::info!("data of the earlier builds taken over (any left behind: {done:?})");
        }
    }
    let moved = arke_remote::creds::take_over_old(original);
    if moved > 0 {
        log::info!("{moved} saved passwords go by SH's name now");
    }
}

/// `link` (SH's name) in place of the one by the old name, if that one starts this exe.
#[cfg(windows)]
fn rename_shortcut(link: &Path, exe: &Path) {
    let old = link.with_file_name(format!("{OLD}.lnk"));
    let ours = old.exists()
        && crate::platform::programs::shortcuts::read_shortcut(&old)
            .is_some_and(|(target, _)| crate::instance::same_file(&target, exe));
    if !ours {
        return;
    }
    let done = if link.exists() {
        std::fs::remove_file(&old)
    } else {
        std::fs::rename(&old, link)
    };
    log::info!("shortcut {} renamed: {done:?}", old.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    #[test]
    fn a_folder_moves_whole_or_into_the_one_there() {
        let temp = tempfile::tempdir().unwrap();
        let (from, to) = (temp.path().join("Arke"), temp.path().join("SH"));
        std::fs::create_dir_all(from.join("views")).unwrap();
        std::fs::write(from.join("settings.json"), "{}").unwrap();
        std::fs::write(from.join("views/a"), "a").unwrap();
        assert!(!move_folder(&from, &to).unwrap());
        assert!(!from.exists());
        assert_eq!(read(&to.join("views/a")).as_deref(), Some("a"));

        // The local folder: SH has one already, with the second Claude's profile and its new log.
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("arke.log"), "before").unwrap();
        std::fs::write(from.join("index.bin"), "index").unwrap();
        std::fs::write(from.join("settings.json"), "old").unwrap();
        std::fs::create_dir_all(to.join("ClaudeAccount2")).unwrap();
        std::fs::write(to.join("sh.log"), "now").unwrap();
        assert!(move_folder(&from, &to).unwrap(), "settings.json stayed");
        assert_eq!(read(&to.join("settings.json")).as_deref(), Some("{}"));
        assert_eq!(read(&from.join("settings.json")).as_deref(), Some("old"));
        assert_eq!(read(&to.join("index.bin")).as_deref(), Some("index"));
        assert_eq!(read(&to.join("sh.old.log")).as_deref(), Some("before"));
        assert_eq!(read(&to.join("sh.log")).as_deref(), Some("now"));
        assert!(to.join("ClaudeAccount2").is_dir());
    }
}
