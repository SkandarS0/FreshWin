use std::{io, path::Path};

use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};

use super::wide_path;

pub(crate) fn rename(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    let from_wide = wide_path(from)?;
    let to_wide = wide_path(to)?;
    let flags = if replace {
        MOVEFILE_REPLACE_EXISTING
    } else {
        0
    };
    // SAFETY: Both pointers refer to NUL-terminated paths that remain alive for the call.
    let succeeded = unsafe { MoveFileExW(from_wide.as_ptr(), to_wide.as_ptr(), flags) };
    if succeeded == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
