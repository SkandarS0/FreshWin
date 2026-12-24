use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::Path,
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo,
        GetFileInformationByHandleEx, OPEN_EXISTING,
    },
};

use super::wide_path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FileId {
    pub(crate) volume_serial: u64,
    pub(crate) identifier: [u8; 16],
}

impl FileId {
    pub(crate) fn encode(self) -> String {
        let mut encoded = format!("{:016X}", self.volume_serial);
        for byte in self.identifier {
            encoded.push_str(&format!("{byte:02X}"));
        }
        encoded
    }

    pub(crate) fn decode(value: &str) -> Option<Self> {
        if value.len() != 48 || !value.is_ascii() {
            return None;
        }
        let volume_serial = u64::from_str_radix(&value[..16], 16).ok()?;
        let mut identifier = [0; 16];
        for (index, byte) in identifier.iter_mut().enumerate() {
            let start = 16 + index * 2;
            *byte = u8::from_str_radix(&value[start..start + 2], 16).ok()?;
        }
        Some(Self {
            volume_serial,
            identifier,
        })
    }
}

pub(crate) fn file_id(path: &Path) -> io::Result<Option<FileId>> {
    file_id_with_reparse(path, true)
}

pub(crate) fn file_id_following(path: &Path) -> io::Result<Option<FileId>> {
    file_id_with_reparse(path, false)
}

fn file_id_with_reparse(path: &Path, open_reparse_point: bool) -> io::Result<Option<FileId>> {
    let wide = wide_path(path)?;
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
    if open_reparse_point {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    // SAFETY: `wide` is NUL-terminated and remains alive for this call; the selected flags query
    // either the final reparse entry or its target using a zero desired-access handle.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null_mut(),
            OPEN_EXISTING,
            flags,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(error);
    }
    // SAFETY: CreateFileW returned a valid owned handle that is closed when the guard is dropped.
    let _owned = unsafe { OwnedHandle::from_raw_handle(handle.cast()) };
    let mut info = std::mem::MaybeUninit::<FILE_ID_INFO>::uninit();
    // SAFETY: `info` points to writable storage of the size required by FileIdInfo and `_owned`
    // remains open for the duration of the call.
    let succeeded = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if succeeded == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetFileInformationByHandleEx succeeded and initialized the complete FILE_ID_INFO.
    let info = unsafe { info.assume_init() };
    let identifier = info.FileId.Identifier;
    Ok(Some(FileId {
        volume_serial: info.VolumeSerialNumber,
        identifier,
    }))
}
