//! SH: the build number an SH.exe carries, read from the file without running it: the fourth
//! number of its file version (`0.14.2.37` for SH v37), put there by `crates/app/build.rs`.

use std::path::Path;

use arke_core::wide;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::core::{PCWSTR, w};

/// The build number of the SH in the file `exe`; `None` for one without (up to SH v36, and a
/// build made elsewhere than by the workflow) and for a file that can't be read.
pub fn of(exe: &Path) -> Option<u32> {
    let name = wide(exe);
    // SAFETY: name is NUL-terminated and valid for the call.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(name.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: name is NUL-terminated; the buffer is as large as the system asked for.
    unsafe { GetFileVersionInfoW(PCWSTR(name.as_ptr()), None, size, data.as_mut_ptr().cast()) }
        .ok()?;
    let mut value: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: data holds the version resource read above; the key is a literal; the out pointers
    // are valid for the call.
    let found =
        unsafe { VerQueryValueW(data.as_ptr().cast(), w!("\\"), &raw mut value, &raw mut len) }
            .as_bool();
    if !found || value.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: the value lies inside `data`, as long as was just checked, and is copied out.
    let info = unsafe { value.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    Some(info.dwFileVersionLS & 0xFFFF).filter(|build| *build != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_fourth_number() {
        // Windows' own files carry one (10.0.20348.1); a text file and a missing one don't.
        let system = std::env::var_os("SystemRoot").expect("Windows' folder");
        let kernel = Path::new(&system).join(r"System32\kernel32.dll");
        assert!(of(&kernel).is_some());
        assert_eq!(of(&Path::new(&system).join("win.ini")), None);
        assert_eq!(of(Path::new(r"C:\no\such.exe")), None);
    }
}
