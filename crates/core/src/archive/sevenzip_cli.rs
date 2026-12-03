//! 7-Zip's own command line (`7z.exe`), when it is installed: RAR (RAR5 too) and the other formats
//! [`super::system`] reads, on Windows versions without `archiveint.dll` (Windows 10, Windows 11
//! before 23H2), whose `tar.exe` reads no RAR5. Tried after the DLL, before `tar.exe`.
//!
//! - Listing: `7z l -slt` (one block of `Key = value` lines per entry).
//! - Extracting: `7z x` into the destination, skipping names that are already there (`-aos`, no
//!   overwrite, as the other formats). 7-Zip keeps entries inside the destination itself (it
//!   drops `..` and drive letters). Progress comes from its percentage (`-bsp1`), each file it
//!   writes from its log (`-bb1`); a cancel kills it, keeping what was written.
//! - Passwords: always passed (`-p` alone when none), so 7-Zip never waits for one on the
//!   console; a missing or wrong one comes back as [`ArchiveError::Encrypted`] or
//!   [`ArchiveError::WrongPassword`].

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::{
    ArchiveError, ArchiveItem, ArchiveKind, ArchiveListing, ExtractOptions, ExtractProgress,
    ExtractSummary, SystemReaderError,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `7z.exe` where 7-Zip installs itself (64- or 32-bit Program Files), if it is there.
pub(super) fn seven_zip() -> Option<PathBuf> {
    ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("7-Zip").join("7z.exe"))
        .find(|path| path.is_file())
}

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn password_switch(password: Option<&str>) -> String {
    format!("-p{}", password.unwrap_or(""))
}

/// What a failed run means.
fn failure(kind: ArchiveKind, code: i32, stderr: &str, password: Option<&str>) -> ArchiveError {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("wrong password") || lower.contains("encrypted") {
        return if password.is_some_and(|p| !p.is_empty()) {
            ArchiveError::WrongPassword
        } else {
            ArchiveError::Encrypted
        };
    }
    let source = SystemReaderError {
        code,
        message: stderr.trim().to_owned(),
    };
    if lower.contains("can not open the file as archive")
        || lower.contains("cannot open the file as archive")
        || lower.contains("unsupported")
    {
        ArchiveError::SystemUnsupported {
            format: kind.label(),
            source,
        }
    } else {
        ArchiveError::TarFailed { source }
    }
}

/// 7-Zip's exit codes: 0 done, 1 done with warnings (a name skipped); others failed.
const fn succeeded(code: i32) -> bool {
    code == 0 || code == 1
}

/// Lists an archive with 7-Zip.
pub(super) fn list(
    exe: &Path,
    kind: ArchiveKind,
    path: &Path,
    max: usize,
) -> Result<ArchiveListing, ArchiveError> {
    let output = command(exe)
        .args([
            "l",
            "-slt",
            "-ba",
            "-sccUTF-8",
            &password_switch(None),
            "--",
        ])
        .arg(path)
        .output()
        .map_err(|source| ArchiveError::RunTar {
            path: exe.to_path_buf(),
            source,
        })?;
    let code = output.status.code().unwrap_or(-1);
    if !succeeded(code) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(failure(kind, code, &stderr, None));
    }
    Ok(parse_listing(&String::from_utf8_lossy(&output.stdout), max))
}

/// Reads `7z l -slt -ba` output: blocks of `Key = value` lines, one per entry, blank lines
/// between them.
pub(super) fn parse_listing(text: &str, max: usize) -> ArchiveListing {
    let mut listing = ArchiveListing {
        complete: true,
        ..ArchiveListing::default()
    };
    let mut push = |path: &mut Option<String>, size: u64, is_dir: bool| {
        let Some(name) = path.take() else {
            return;
        };
        let name = name.replace('\\', "/").trim_end_matches('/').to_owned();
        if name.is_empty() {
            return;
        }
        if is_dir {
            listing.dirs += 1;
        } else {
            listing.files += 1;
            listing.size += size;
        }
        if listing.items.len() < max {
            listing.items.push(ArchiveItem {
                path: name,
                size: if is_dir { 0 } else { size },
                is_dir,
            });
        }
    };
    let (mut path, mut size, mut is_dir) = (None::<String>, 0u64, false);
    // The archive's own block (it has a `Type`), when 7-Zip prints one: not an entry.
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        if line.is_empty() {
            push(&mut path, size, is_dir);
            (size, is_dir) = (0, false);
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        match key {
            "Path" => {
                // A new entry without a blank line before it.
                push(&mut path, size, is_dir);
                (size, is_dir) = (0, false);
                path = Some(value.to_owned());
            }
            "Size" => size = value.trim().parse().unwrap_or(0),
            "Folder" => is_dir = value.trim() == "+",
            "Attributes" => is_dir |= value.trim_start().starts_with('D'),
            "Type" => path = None,
            _ => {}
        }
    }
    push(&mut path, size, is_dir);
    listing.complete = listing.items.len() >= listing.files + listing.dirs;
    listing
}

/// Extracts an archive with 7-Zip.
pub(super) fn extract(
    exe: &Path,
    kind: ArchiveKind,
    archive: &Path,
    dest: &Path,
    opts: &ExtractOptions<'_>,
) -> Result<ExtractSummary, ArchiveError> {
    let total = std::fs::metadata(archive).map_or(0, |m| m.len());
    let mut out = std::ffi::OsString::from("-o");
    out.push(dest);
    let mut child = command(exe)
        .args(["x", "-y", "-aos", "-bsp1", "-bb1", "-sccUTF-8"])
        .arg(out)
        .arg(password_switch(opts.password))
        .arg("--")
        .arg(archive)
        .spawn()
        .map_err(|source| ArchiveError::RunTar {
            path: exe.to_path_buf(),
            source,
        })?;
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ArchiveError::RunTar {
            path: exe.to_path_buf(),
            source: std::io::Error::other("7z.exe pipes"),
        });
    };
    // Read on threads of their own, so a cancel is seen while 7-Zip works on a big file.
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader = std::thread::Builder::new()
        .name("7z-stdout".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stdout.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        })
        .ok();
    let errors = std::thread::Builder::new()
        .name("7z-stderr".into())
        .spawn(move || {
            let mut kept = Vec::new();
            let _ = stderr.read_to_end(&mut kept);
            kept
        })
        .ok();
    let mut summary = ExtractSummary::default();
    let mut pending = String::new();
    loop {
        if opts.cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            summary.cancelled = true;
            break;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                pending.push_str(&String::from_utf8_lossy(&chunk));
                // Progress is rewritten in place with backspaces; the log has a line per file.
                let mut last = 0;
                for (ix, c) in pending.char_indices() {
                    if matches!(c, '\n' | '\r' | '\u{8}') {
                        note(&pending[last..ix], total, &mut summary, opts);
                        last = ix + c.len_utf8();
                    }
                }
                pending.drain(..last);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    note(&pending, total, &mut summary, opts);
    let status = child.wait();
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    let stderr = errors.and_then(|h| h.join().ok()).unwrap_or_default();
    if summary.cancelled {
        return Ok(summary);
    }
    let code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
    if !succeeded(code) {
        let stderr = String::from_utf8_lossy(&stderr);
        return Err(failure(kind, code, &stderr, opts.password));
    }
    (opts.progress)(ExtractProgress {
        done: total,
        total,
        files: summary.files,
    });
    Ok(summary)
}

/// One piece of 7-Zip's output: a percentage (`37%`, maybe followed by a count and a name) or a
/// log line (`- folder\file.txt` for each file written).
fn note(piece: &str, total: u64, summary: &mut ExtractSummary, opts: &ExtractOptions<'_>) {
    let piece = piece.trim();
    if let Some(name) = piece.strip_prefix("- ") {
        if !name.is_empty() {
            summary.files += 1;
        }
        return;
    }
    let Some((pct, _)) = piece.split_once('%') else {
        return;
    };
    let Ok(pct) = pct.trim().parse::<u64>() else {
        return;
    };
    (opts.progress)(ExtractProgress {
        done: total.saturating_mul(pct.min(100)) / 100,
        total,
        files: summary.files,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_technical_listing() {
        let text = "Path = docs\r\nFolder = +\r\nSize = 0\r\n\r\nPath = docs\\a.txt\r\nFolder = -\r\nSize = 12\r\n\r\nPath = b.bin\r\nSize = 30\r\nAttributes = A\r\n";
        let listing = parse_listing(text, 10);
        assert_eq!(listing.dirs, 1);
        assert_eq!(listing.files, 2);
        assert_eq!(listing.size, 42);
        assert!(listing.complete);
        assert_eq!(listing.items[1].path, "docs/a.txt");
        assert!(listing.items[0].is_dir);
    }

    #[test]
    fn stops_listing_items_at_max() {
        let text = "Path = a\nSize = 1\n\nPath = b\nSize = 1\n\nPath = c\nSize = 1\n";
        let listing = parse_listing(text, 2);
        assert_eq!(listing.items.len(), 2);
        assert_eq!(listing.files, 3);
        assert!(!listing.complete);
    }
}
