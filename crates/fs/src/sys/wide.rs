use std::{io, os::windows::ffi::OsStrExt, path::Path};

pub(crate) fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a NUL code unit",
        ));
    }
    wide.push(0);
    Ok(wide)
}
