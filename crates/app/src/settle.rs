//! SH: one place to run from, `%LOCALAPPDATA%\Programs\SH\SH.exe`, whatever file was opened, so the
//! taskbar pin, its icon, the folder handler and sign-in start always point at one file that
//! exists. A newer build opened from where it was downloaded takes the place of the one there (the
//! copy that runs quits first); an older one just starts it.
//!
//! Which is newer is told by the build numbers the files carry. By their dates, as before v37, a
//! build just downloaded could count as the older one and bring the old one up again: a zip keeps
//! the build machine's time without its zone, hours off from the time here.

use std::cmp::Ordering;
use std::path::Path;
use std::time::SystemTime;

/// What is known of the build in a file: its number, and when the file was written.
#[derive(Clone, Copy, Default)]
struct Build {
    number: Option<u32>,
    written: Option<SystemTime>,
}

impl Build {
    fn of(exe: &Path) -> Self {
        Self {
            number: crate::platform::programs::sh_build_of(exe),
            written: std::fs::metadata(exe).and_then(|m| m.modified()).ok(),
        }
    }
}

/// Whether the build in `mine` is newer than, as new as, or older than the one in `theirs`. A
/// file that is gone is older than any.
pub(crate) fn compare(mine: &Path, theirs: &Path) -> Ordering {
    order(Build::of(mine), Build::of(theirs))
}

fn order(mine: Build, theirs: Build) -> Ordering {
    match (mine.number, theirs.number) {
        (Some(mine), Some(theirs)) => mine.cmp(&theirs),
        // Up to v36 none carries a number: whichever does is the newer one.
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        // Builds made elsewhere than by the workflow.
        (None, None) => mine.written.cmp(&theirs.written),
    }
}

/// Settles this copy in SH's place if it is newer than the one there, and starts the one there.
/// Whether this process is done with that; `false` to go on as the running SH.
#[cfg(windows)]
pub(crate) fn settled() -> bool {
    use std::time::Duration;

    let (Ok(exe), Some(data)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) else {
        return false;
    };
    let home = Path::new(&data).join("Programs").join("SH").join("SH.exe");
    if same_path(&exe, &home) {
        return false;
    }
    if !home.is_file() || compare(&exe, &home).is_gt() {
        crate::platform::sys::replace_other_copy(&exe, Duration::from_secs(20));
        if let Some(dir) = home.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // The copy there may take a moment to be let go of after its process exits.
        let copied = (0..20).any(|_| {
            put_in(&exe, &home).is_ok() || {
                std::thread::sleep(Duration::from_millis(250));
                false
            }
        });
        log::info!(
            "settled this build at {} (copied: {copied})",
            home.display()
        );
        if !copied && home.is_file() {
            // Starting the one there would bring the old build up without a word. Said, it is
            // started again: it quit for this one, and it is whole.
            let text = rust_i18n::t!(
                "start.not_replaced",
                build = crate::build_info::sh_title(),
                quit = rust_i18n::t!("tray.quit")
            );
            crate::uninstall::message_box(&text, false, true);
        }
    }
    home.is_file()
        && std::process::Command::new(&home)
            .args(std::env::args_os().skip(1))
            .spawn()
            .is_ok()
}

/// Puts the program in `exe` in the place of `home`, which is whole at every moment: the old
/// program is only set aside once the new one is beside it to the last byte, and comes back when
/// the new one can't have its name. An error while the old one still runs.
#[cfg_attr(not(windows), allow(dead_code, reason = "SH settles only on Windows"))]
fn put_in(exe: &Path, home: &Path) -> std::io::Result<()> {
    let (coming, aside) = (home.with_extension("new"), home.with_extension("old"));
    if home.is_file() {
        // Refused by Windows while the program runs.
        std::fs::OpenOptions::new().write(true).open(home)?;
    }
    let put = std::fs::copy(exe, &coming).and_then(|_| {
        if !home.is_file() {
            return std::fs::rename(&coming, home);
        }
        let _ = std::fs::remove_file(&aside);
        std::fs::rename(home, &aside)?;
        std::fs::rename(&coming, home).inspect_err(|_| {
            let _ = std::fs::rename(&aside, home);
        })
    });
    let _ = std::fs::remove_file(if put.is_ok() { &aside } else { &coming });
    put
}

/// Whether two paths name the same file (case aside, as Windows compares them).
#[cfg(windows)]
fn same_path(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    canon(a) == canon(b)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn build(number: Option<u32>, hour: u64) -> Build {
        Build {
            number,
            written: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(hour * 3600)),
        }
    }

    /// v36 carried 3 PM, the time where it was built, and v30, there since 6 PM, came up again.
    #[test]
    fn the_number_tells_the_newer_build_not_the_date() {
        let newer = build(Some(37), 15);
        assert_eq!(order(newer, build(Some(36), 18)), Ordering::Greater);
        assert_eq!(order(build(Some(36), 18), newer), Ordering::Less);
        assert_eq!(order(newer, build(Some(37), 18)), Ordering::Equal);
        assert_eq!(order(newer, build(None, 18)), Ordering::Greater);
        assert_eq!(order(newer, Build::default()), Ordering::Greater);
    }

    #[test]
    fn a_failed_update_leaves_the_old_program_whole() {
        let temp = tempfile::tempdir().unwrap();
        let (exe, home) = (temp.path().join("SH_v2.exe"), temp.path().join("SH.exe"));
        let there = || std::fs::read(&home).ok();
        let names = || std::fs::read_dir(temp.path()).unwrap().count();
        std::fs::write(&exe, "new").unwrap();
        put_in(&exe, &home).unwrap();
        assert_eq!(there().as_deref(), Some(&b"new"[..]), "nothing was there");
        std::fs::write(&home, "old").unwrap();
        // Gone, as a download an antivirus took away.
        assert!(put_in(&temp.path().join("gone.exe"), &home).is_err());
        assert_eq!(there().as_deref(), Some(&b"old"[..]));
        // The new one can't be written: something holds its name.
        std::fs::create_dir(home.with_extension("new")).unwrap();
        assert!(put_in(&exe, &home).is_err());
        assert_eq!(there().as_deref(), Some(&b"old"[..]));
        std::fs::remove_dir(home.with_extension("new")).unwrap();
        put_in(&exe, &home).unwrap();
        assert_eq!(there().as_deref(), Some(&b"new"[..]));
        assert_eq!(names(), 2, "nothing left beside it");
    }

    #[test]
    fn builds_without_a_number_go_by_date() {
        let (old, new) = (build(None, 1), build(None, 2));
        assert_eq!(order(new, old), Ordering::Greater);
        assert_eq!(order(old, old), Ordering::Equal);
        assert_eq!(order(old, Build::default()), Ordering::Greater);
    }
}
