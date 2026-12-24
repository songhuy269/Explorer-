//! Formats read by Windows' own libarchive: RAR and the xz / bzip2 / zstd tars.
//!
//! Three ways in, best first (7-Zip added by SH):
//! 1. `archiveint.dll` (Windows 11 23H2 and later), loaded in-process ([`super::libarchive`]).
//!    Names come back as UTF-16, so every name survives.
//! 2. For RAR, 7-Zip's `7z.exe` when it is installed ([`super::sevenzip_cli`]): reads RAR5 on
//!    Windows without the DLL. Not for the compressed tars: 7-Zip shows only the tar inside.
//! 3. `tar.exe` (Windows 10 1803 and later, Server 2019+; [`super::bsdtar`]). Its front end
//!    converts names to the ANSI code page: names that don't fit are skipped by `-x` and crash
//!    re-encoding, and older builds lack RAR5, xz and zstd. Used only when neither is there.
//!
//! Either way the entries go through the same checks as zip and tar (safe paths, no overwrite,
//! links skipped).

use super::contents::Each;
use super::{
    ArchiveError, ArchiveKind, ArchiveListing, ExtractOptions, ExtractSummary, Places, Watch,
};
use std::path::Path;

/// Lists an archive with Windows' libarchive.
pub(super) fn list(
    kind: ArchiveKind,
    path: &Path,
    max: usize,
    decode_legacy: &dyn Fn(&[u8]) -> String,
) -> Result<ArchiveListing, ArchiveError> {
    #[cfg(windows)]
    {
        if let Some(api) = super::libarchive::api() {
            return super::libarchive::list(api, kind, path, max, decode_legacy);
        }
        // SH: 7-Zip when installed reads RAR5, which older Windows' tar.exe doesn't.
        if kind == ArchiveKind::Rar
            && let Some(seven) = super::sevenzip_cli::seven_zip()
        {
            return super::sevenzip_cli::list(&seven, kind, path, max);
        }
        if let Some(tar) = super::bsdtar::tar_exe() {
            return super::bsdtar::list(&tar, kind, path, max, decode_legacy);
        }
    }
    #[cfg(not(windows))]
    let _ = (path, max, decode_legacy);
    Err(ArchiveError::SystemReaderMissing {
        format: kind.label(),
    })
}

/// Goes through the entries of an archive with Windows' libarchive.
pub(super) fn scan(
    kind: ArchiveKind,
    path: &Path,
    watch: Watch<'_>,
    decode_legacy: &dyn Fn(&[u8]) -> String,
    each: Each<'_>,
) -> Result<(), ArchiveError> {
    #[cfg(windows)]
    {
        if let Some(api) = super::libarchive::api() {
            return super::libarchive::scan(api, kind, path, watch, decode_legacy, each);
        }
        if kind == ArchiveKind::Rar
            && let Some(seven) = super::sevenzip_cli::seven_zip()
        {
            return super::sevenzip_cli::scan(&seven, kind, path, watch, each);
        }
        if let Some(tar) = super::bsdtar::tar_exe() {
            return super::bsdtar::scan(&tar, kind, path, watch, decode_legacy, each);
        }
    }
    #[cfg(not(windows))]
    let _ = (path, watch, decode_legacy, each);
    Err(ArchiveError::SystemReaderMissing {
        format: kind.label(),
    })
}

/// The size of every file of the set at `path`; `None` when it is the one file.
pub(super) fn size(kind: ArchiveKind, path: &Path) -> Option<u64> {
    #[cfg(windows)]
    if kind == ArchiveKind::Rar {
        return Some(super::libarchive::size(kind, path));
    }
    #[cfg(not(windows))]
    let _ = (kind, path);
    None
}

/// Takes entries out of an archive with Windows' libarchive.
pub(super) fn extract(
    kind: ArchiveKind,
    archive: &Path,
    places: &Places<'_>,
    opts: &ExtractOptions<'_>,
) -> Result<ExtractSummary, ArchiveError> {
    #[cfg(windows)]
    {
        if let Some(api) = super::libarchive::api() {
            return super::libarchive::extract(api, kind, archive, places, opts);
        }
        if kind == ArchiveKind::Rar
            && let Some(seven) = super::sevenzip_cli::seven_zip()
        {
            return super::sevenzip_cli::extract(&seven, kind, archive, places, opts);
        }
        if let Some(tar) = super::bsdtar::tar_exe() {
            return super::bsdtar::extract(&tar, kind, archive, places, opts);
        }
    }
    #[cfg(not(windows))]
    let _ = (archive, places, opts);
    Err(ArchiveError::SystemReaderMissing {
        format: kind.label(),
    })
}

/// `%SystemRoot%\System32`, from the API rather than the environment, so a changed `SystemRoot`
/// or `PATH` can't point us at another `tar.exe` or DLL (Git for Windows puts GNU tar on `PATH`).
#[cfg(windows)]
pub(super) fn system_dir() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = vec![0u16; 512];
    // SAFETY: the buffer is valid for its whole length, which the wrapper passes as the size.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(std::ffi::OsString::from_wide(&buf[..len]).into())
}
