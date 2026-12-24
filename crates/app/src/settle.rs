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
            std::fs::copy(&exe, &home).is_ok() || {
                std::thread::sleep(Duration::from_millis(250));
                false
            }
        });
        log::info!(
            "settled this build at {} (copied: {copied})",
            home.display()
        );
        if !copied && home.is_file() {
            // Starting the one there would bring the old build up without a word.
            let text = rust_i18n::t!(
                "start.not_replaced",
                build = crate::build_info::sh_title(),
                quit = rust_i18n::t!("tray.quit")
            );
            crate::uninstall::message_box(&text, false, true);
            return true;
        }
    }
    home.is_file()
        && std::process::Command::new(&home)
            .args(std::env::args_os().skip(1))
            .spawn()
            .is_ok()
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
    fn builds_without_a_number_go_by_date() {
        let (old, new) = (build(None, 1), build(None, 2));
        assert_eq!(order(new, old), Ordering::Greater);
        assert_eq!(order(old, old), Ordering::Equal);
        assert_eq!(order(old, Build::default()), Ordering::Greater);
    }
}
