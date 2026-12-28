//! SH: 7-Zip's own command line (`7z.exe`), when it is installed: RAR (RAR5 too) on Windows
//! versions without `archiveint.dll` (Windows 10, Windows 11 before 23H2), whose `tar.exe` reads
//! no RAR5. Tried after the DLL, before `tar.exe`.
//!
//! - Listing, and browsing an archive as a folder: `7z l -slt` (one block of `Key = value` lines
//!   per entry), read as it is printed.
//! - Extracting: `7z x` into a folder inside the destination, from where the result moves into
//!   place under the rules every format shares ([`super::bsdtar::place_staged`]): nothing is
//!   overwritten, links stay behind, the mark of a download goes on each file. Of a few items
//!   only those are taken out. Progress comes from 7-Zip's percentage (`-bsp1`); a cancel kills it.
//! - Passwords: always passed (`-p` alone when none), so 7-Zip never waits for one on the
//!   console; a missing or wrong one comes back as [`ArchiveError::Encrypted`] or
//!   [`ArchiveError::WrongPassword`].

use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use super::contents::{Each, Found, FoundKind};
use super::take::Wanted;
use super::{
    ArchiveError, ArchiveItem, ArchiveKind, ArchiveListing, ExtractOptions, ExtractProgress,
    ExtractSummary, Places, SystemReaderError, Watch, bsdtar,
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

/// 7-Zip at work; killed when dropped before its end.
struct Running {
    child: Child,
    errors: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl Running {
    /// Starts it, its errors read on a thread of their own.
    fn start(exe: &Path, args: &mut Command) -> Result<Self, ArchiveError> {
        let mut child = args.spawn().map_err(|source| ArchiveError::RunTar {
            path: exe.to_path_buf(),
            source,
        })?;
        let errors = child.stderr.take().and_then(|mut stderr| {
            std::thread::Builder::new()
                .name("7z-stderr".into())
                .spawn(move || {
                    let mut kept = Vec::new();
                    let _ = stderr.read_to_end(&mut kept);
                    kept
                })
                .ok()
        });
        Ok(Self { child, errors })
    }

    /// Waits for its end; an error if it failed.
    fn finish(mut self, kind: ArchiveKind, password: Option<&str>) -> Result<(), ArchiveError> {
        let code = self.child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let stderr = self.errors.take().and_then(|h| h.join().ok());
        if succeeded(code) {
            return Ok(());
        }
        let stderr = stderr.unwrap_or_default();
        Err(failure(
            kind,
            code,
            &String::from_utf8_lossy(&stderr),
            password,
        ))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Both do nothing once it ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One entry of a listing.
#[derive(Default)]
struct Block {
    path: Option<String>,
    size: u64,
    packed: Option<u64>,
    modified: Option<SystemTime>,
    is_dir: bool,
    is_link: bool,
    encrypted: bool,
    crc32: Option<u32>,
}

/// Reads `7z l -slt -ba` output (blocks of `Key = value` lines, one per entry, blank lines between
/// them) and gives each entry to `each`, until it says stop.
fn read_blocks(
    lines: impl Iterator<Item = String>,
    each: &mut dyn FnMut(&Block) -> std::ops::ControlFlow<()>,
) {
    let mut block = Block::default();
    let mut give = |block: &mut Block| {
        let done = std::mem::take(block);
        if done.path.as_ref().is_some_and(|p| !p.is_empty()) {
            each(&done)
        } else {
            std::ops::ControlFlow::Continue(())
        }
    };
    for line in lines {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if give(&mut block).is_break() {
                return;
            }
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        match key {
            "Path" => {
                // A new entry without a blank line before it.
                if give(&mut block).is_break() {
                    return;
                }
                block.path = Some(value.replace('\\', "/").trim_end_matches('/').to_owned());
            }
            "Size" => block.size = value.trim().parse().unwrap_or(0),
            "Packed Size" => block.packed = value.trim().parse().ok(),
            "Modified" => block.modified = moment(value),
            "Folder" => block.is_dir = value.trim() == "+",
            "Attributes" => block.is_dir |= value.trim_start().starts_with('D'),
            "Encrypted" => block.encrypted = value.trim() == "+",
            "CRC" => block.crc32 = u32::from_str_radix(value.trim(), 16).ok(),
            "Symbolic Link" => block.is_link = !value.trim().is_empty(),
            // The archive's own block, when 7-Zip prints one: not an entry.
            "Type" => block.path = None,
            _ => {}
        }
    }
    let _ = give(&mut block);
}

/// `2024-05-01 12:34:56` (a fraction may follow), local time as 7-Zip prints it. Windows undoes
/// what 7-Zip did to the stored date, with the clock's offset of today.
fn moment(text: &str) -> Option<SystemTime> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Storage::FileSystem::LocalFileTimeToFileTime;
    /// Seconds between 1601 and 1970.
    const EPOCH: i64 = 11_644_473_600;
    let mut parts = text
        .split(['-', ' ', ':', '.'])
        .map(|part| part.trim().parse::<i64>().ok());
    let mut next = || parts.next().flatten();
    let (year, month, day) = (next()?, next()?, next()?);
    let (hour, minute, second) = (next()?, next()?, next()?);
    let days = crate::time::days_from_civil(
        year.try_into().ok()?,
        month.try_into().ok()?,
        day.try_into().ok()?,
    );
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second + EPOCH;
    let ticks = u64::try_from(secs).ok()?.checked_mul(10_000_000)?;
    let local = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = FILETIME::default();
    // SAFETY: both are valid for the call.
    unsafe { LocalFileTimeToFileTime(&raw const local, &raw mut utc) }.ok()?;
    crate::time::system_time_from_filetime(
        u64::from(utc.dwHighDateTime) << 32 | u64::from(utc.dwLowDateTime),
    )
}

/// Goes through the entries of an archive as 7-Zip lists them.
fn entries(
    exe: &Path,
    kind: ArchiveKind,
    path: &Path,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    each: &mut dyn FnMut(&Block) -> std::ops::ControlFlow<()>,
) -> Result<(), ArchiveError> {
    let mut run = Running::start(
        exe,
        command(exe)
            .args(["l", "-slt", "-ba", "-sccUTF-8"])
            .arg(password_switch(None))
            .arg("--")
            .arg(path),
    )?;
    let mut stopped = false;
    if let Some(stdout) = run.child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let lines = std::iter::from_fn(|| {
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => None,
                Ok(_) => Some(String::from_utf8_lossy(&line).into_owned()),
            }
        });
        read_blocks(lines, &mut |block| {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                stopped = true;
                return std::ops::ControlFlow::Break(());
            }
            let flow = each(block);
            stopped |= flow.is_break();
            flow
        });
    }
    if stopped {
        // Dropping it ends 7-Zip.
        return Ok(());
    }
    run.finish(kind, None)
}

/// Lists an archive with 7-Zip.
pub(super) fn list(
    exe: &Path,
    kind: ArchiveKind,
    path: &Path,
    max: usize,
) -> Result<ArchiveListing, ArchiveError> {
    let mut listing = ArchiveListing::default();
    entries(exe, kind, path, None, &mut |block| {
        add_to(&mut listing, block, max);
        std::ops::ControlFlow::Continue(())
    })?;
    listing.complete = listing.items.len() >= listing.files + listing.dirs;
    Ok(listing)
}

fn add_to(listing: &mut ArchiveListing, block: &Block, max: usize) {
    let item = ArchiveItem {
        path: block.path.clone().unwrap_or_default(),
        size: if block.is_dir { 0 } else { block.size },
        is_dir: block.is_dir,
    };
    listing.push(item, max);
}

/// Goes through the entries of an archive, to browse it as a folder.
pub(super) fn scan(
    exe: &Path,
    kind: ArchiveKind,
    path: &Path,
    watch: Watch<'_>,
    each: Each<'_>,
) -> Result<(), ArchiveError> {
    let mut index = 0;
    entries(exe, kind, path, Some(watch.cancel), &mut |block| {
        let found = Found {
            index,
            name: block.path.as_deref().unwrap_or_default().as_bytes(),
            kind: if block.is_link {
                FoundKind::Link
            } else if block.is_dir {
                FoundKind::Folder
            } else {
                FoundKind::File
            },
            size: if block.is_dir { 0 } else { block.size },
            packed: block.packed.filter(|_| !block.is_dir),
            modified: block.modified,
            encrypted: block.encrypted,
            crc32: block.crc32.filter(|_| !block.is_dir),
            method: None,
        };
        index += 1;
        each(found)
    })
}

/// Extracts an archive with 7-Zip, or the items of it that are asked for.
pub(super) fn extract(
    exe: &Path,
    kind: ArchiveKind,
    archive: &Path,
    places: &Places<'_>,
    opts: &ExtractOptions<'_>,
) -> Result<ExtractSummary, ArchiveError> {
    let staging = bsdtar::Staging::for_dest(places.dest);
    std::fs::create_dir_all(&staging.0).map_err(|source| ArchiveError::Create {
        path: staging.0.clone(),
        source,
    })?;
    let read_error = |source| ArchiveError::Read {
        path: staging.0.clone(),
        source,
    };
    // Only what is asked for, by name; everything if 7-Zip finds none of it under those names.
    let names = places.wanted.and_then(names_file);
    let mut progress = unpack(exe, kind, archive, &staging.0, names.as_deref(), opts)?;
    let mut found = bsdtar::staged_items(&staging.0).map_err(read_error)?;
    if names.is_some() && found.0.is_empty() && progress.is_some() {
        progress = unpack(exe, kind, archive, &staging.0, None, opts)?;
        found = bsdtar::staged_items(&staging.0).map_err(read_error)?;
    }
    if let Some(names) = &names {
        let _ = std::fs::remove_file(names);
    }
    let Some(progress) = progress else {
        return Ok(ExtractSummary {
            cancelled: true,
            ..ExtractSummary::default()
        });
    };
    let (staged, links) = found;
    let mut summary = bsdtar::place_staged(&staging.0, &staged, None, places, progress, opts)?;
    if places.wanted.is_none() {
        summary.skipped_unsafe += links;
    }
    Ok(summary)
}

/// The names of the items asked for, a line each, in a temporary file for 7-Zip to read (a command
/// line holds only so many). `None` if it can't be written: everything is taken out then.
fn names_file(wanted: &Wanted<'_>) -> Option<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(".sh-7z-{}-{n}.txt", std::process::id()));
    let mut text = Vec::new();
    for name in wanted.by_path().keys() {
        let _ = writeln!(text, "{}", name.to_string_lossy().replace('/', "\\"));
    }
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Runs `7z x` into `dir`; how far it came, `None` when cancelled.
fn unpack(
    exe: &Path,
    kind: ArchiveKind,
    archive: &Path,
    dir: &Path,
    names: Option<&Path>,
    opts: &ExtractOptions<'_>,
) -> Result<Option<ExtractProgress>, ArchiveError> {
    let total = std::fs::metadata(archive).map_or(0, |m| m.len());
    let switch = |name: &str, value: &Path| {
        let mut out = std::ffi::OsString::from(name);
        out.push(value);
        out
    };
    let mut run = command(exe);
    run.args([
        "x",
        "-y",
        "-aoa",
        "-bso0",
        "-bsp1",
        "-sccUTF-8",
        "-scsUTF-8",
    ])
    .arg(switch("-o", dir))
    .arg(password_switch(opts.password));
    if let Some(names) = names {
        run.arg(switch("-i@", names));
    }
    run.arg("--").arg(archive);
    let mut run = Running::start(exe, &mut run)?;
    // Read on a thread of its own, so a cancel is seen while 7-Zip works on a big file.
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader = run.child.stdout.take().and_then(|mut stdout| {
        std::thread::Builder::new()
            .name("7z-stdout".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stdout.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })
            .ok()
    });
    let mut progress = ExtractProgress {
        total,
        ..ExtractProgress::default()
    };
    let mut pending = Vec::new();
    let mut looked = std::time::Instant::now();
    loop {
        if super::cancelled(opts) {
            return Ok(None);
        }
        if looked.elapsed() >= Duration::from_millis(500) {
            looked = std::time::Instant::now();
            if !super::has_room(dir, 0) {
                return Err(ArchiveError::Write {
                    path: dir.to_path_buf(),
                    source: super::disk_full(),
                });
            }
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                pending.extend_from_slice(&chunk);
                if let Some(pct) = last_percent(&pending) {
                    progress.done = total.saturating_mul(pct.min(100)) / 100;
                    (opts.progress)(progress);
                }
                // The end may be a percentage cut in two.
                let keep = pending.len().saturating_sub(16);
                pending.drain(..keep);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    run.finish(kind, opts.password)?;
    Ok(Some(progress))
}

/// The last percentage (`37%`) in what 7-Zip printed; it rewrites it in place with backspaces.
fn last_percent(text: &[u8]) -> Option<u64> {
    let end = text.iter().rposition(|&b| b == b'%')?;
    let start = text[..end]
        .iter()
        .rposition(|b| !b.is_ascii_digit())
        .map_or(0, |at| at + 1);
    std::str::from_utf8(&text[start..end]).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing_of(text: &str, max: usize) -> ArchiveListing {
        let mut listing = ArchiveListing::default();
        read_blocks(text.lines().map(str::to_owned), &mut |block| {
            add_to(&mut listing, block, max);
            std::ops::ControlFlow::Continue(())
        });
        listing
    }

    #[test]
    fn reads_a_technical_listing() {
        let text = "Path = docs\r\nFolder = +\r\nSize = 0\r\n\r\nPath = docs\\a.txt\r\nFolder = -\r\nSize = 12\r\n\r\nPath = b.bin\r\nSize = 30\r\nAttributes = A\r\n";
        let listing = listing_of(text, 10);
        assert_eq!(listing.dirs, 1);
        assert_eq!(listing.files, 2);
        assert_eq!(listing.size, 42);
        assert_eq!(listing.items[1].path, "docs/a.txt");
        assert!(listing.items[0].is_dir);
    }

    #[test]
    fn stops_listing_items_at_max() {
        let text = "Path = a\nSize = 1\n\nPath = b\nSize = 1\n\nPath = c\nSize = 1\n";
        let listing = listing_of(text, 2);
        assert_eq!(listing.items.len(), 2);
        assert_eq!(listing.files, 3);
    }

    #[test]
    fn reads_an_entrys_details() {
        let text = "Path = secret.txt\nSize = 5\nPacked Size = 16\nModified = 2024-05-01 12:34:56.1234567\nEncrypted = +\nCRC = 0A1B2C3D\nSymbolic Link = \n";
        let mut seen = 0;
        read_blocks(text.lines().map(str::to_owned), &mut |b| {
            seen += 1;
            assert_eq!(b.packed, Some(16));
            assert_eq!(b.crc32, Some(0x0A1B_2C3D));
            assert!(b.encrypted && !b.is_link && b.modified.is_some());
            std::ops::ControlFlow::Continue(())
        });
        assert_eq!(seen, 1);
    }

    #[test]
    fn follows_the_percentage() {
        assert_eq!(
            last_percent(b"  0%\x08\x08\x08\x08 37% 12 - a.txt"),
            Some(37)
        );
        assert_eq!(last_percent(b"nothing yet"), None);
    }

    /// With 7-Zip installed (GitHub's runners have it): a whole archive, then one item of it.
    #[test]
    fn takes_an_archive_out_with_seven_zip() {
        use std::sync::atomic::AtomicBool;
        let Some(exe) = seven_zip() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("một.txt"), "one").unwrap();
        std::fs::write(src.join("sub").join("two.txt"), "two").unwrap();
        // 7-Zip makes no RAR; what it says about a zip has the same form.
        let archive = dir.path().join("a.zip");
        let made = command(&exe)
            .args(["a", "-tzip"])
            .arg(&archive)
            .arg(src.join("*"))
            .output()
            .unwrap();
        assert!(made.status.success());
        let listing = list(&exe, ArchiveKind::Rar, &archive, 100).unwrap();
        assert_eq!((listing.files, listing.dirs), (2, 1));

        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("một.txt"), "mine").unwrap();
        let cancel = AtomicBool::new(false);
        let opts = ExtractOptions {
            cancel: &cancel,
            progress: &|_| {},
            decode_legacy: &|b| String::from_utf8_lossy(b).into_owned(),
            local_time: &|_| None,
            password: None,
            workers: 1,
            taken: None,
        };
        let summary = extract(
            &exe,
            ArchiveKind::Rar,
            &archive,
            &Places::everything(&out),
            &opts,
        )
        .unwrap();
        assert_eq!((summary.files, summary.skipped_existing), (1, 1));
        assert_eq!(
            std::fs::read_to_string(out.join("một.txt")).unwrap(),
            "mine"
        );
        assert_eq!(
            std::fs::read_to_string(out.join("sub").join("two.txt")).unwrap(),
            "two"
        );
        // One item only, by the name it has in the archive.
        let one = dir.path().join("one");
        std::fs::create_dir_all(&one).unwrap();
        let names = dir.path().join("names.txt");
        std::fs::write(&names, "một.txt\n").unwrap();
        let done = unpack(&exe, ArchiveKind::Rar, &archive, &one, Some(&names), &opts).unwrap();
        assert!(done.is_some());
        assert_eq!(std::fs::read_to_string(one.join("một.txt")).unwrap(), "one");
        assert!(!one.join("sub").exists());
        // Nothing of the way there is left.
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
    }
}
