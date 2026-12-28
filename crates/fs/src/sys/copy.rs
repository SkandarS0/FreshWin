use std::{
    any::Any,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::Path,
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::{FILETIME, HANDLE},
    Storage::FileSystem::{
        COPYFILE2_CALLBACK_CHUNK_FINISHED, COPYFILE2_EXTENDED_PARAMETERS, COPYFILE2_MESSAGE,
        COPYFILE2_PROGRESS_CANCEL, COPYFILE2_PROGRESS_CONTINUE, CopyFile2, FILE_ATTRIBUTE_READONLY,
        FILE_WRITE_ATTRIBUTES, SetFileAttributesW, SetFileTime,
    },
};

use crate::CancelToken;

use super::wide_path;

const PROGRESS_BLOCK: usize = 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct FileTimes {
    creation: u64,
    access: u64,
    write: u64,
}

struct CallbackContext<'a> {
    cancel: &'a CancelToken,
    progress: &'a mut dyn FnMut(u64, u64) -> bool,
    panic: Option<Box<dyn Any + Send>>,
}

pub(crate) fn copy_file(
    source: &Path,
    destination: &Path,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> io::Result<()> {
    let source = wide_path(source)?;
    let destination = wide_path(destination)?;
    let mut context = CallbackContext {
        cancel,
        progress,
        panic: None,
    };
    let parameters = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: 0,
        pfCancel: null_mut::<i32>(),
        pProgressRoutine: Some(copy_progress),
        pvCallbackContext: (&mut context as *mut CallbackContext<'_>).cast(),
    };
    // SAFETY: Both paths are NUL-terminated, and the callback context and parameters remain alive
    // until CopyFile2 returns. The callback catches panics before they can cross the system ABI.
    let result = unsafe { CopyFile2(source.as_ptr(), destination.as_ptr(), &parameters) };
    if let Some(payload) = context.panic.take() {
        resume_unwind(payload);
    }
    if result < 0 {
        return Err(hresult_error(result));
    }
    Ok(())
}

// SAFETY: CopyFile2 calls this with a valid message and the context supplied above; panics are
// caught and deferred until CopyFile2 has returned.
unsafe extern "system" fn copy_progress(
    message: *const COPYFILE2_MESSAGE,
    callback_context: *const std::ffi::c_void,
) -> i32 {
    if message.is_null() || callback_context.is_null() {
        return COPYFILE2_PROGRESS_CANCEL;
    }
    // SAFETY: The pointers are provided by CopyFile2 for the duration of this callback.
    let (message, context) = unsafe {
        (
            &*message,
            &mut *callback_context.cast_mut().cast::<CallbackContext<'_>>(),
        )
    };
    if context.cancel.is_cancelled() {
        return COPYFILE2_PROGRESS_CANCEL;
    }
    if message.Type == COPYFILE2_CALLBACK_CHUNK_FINISHED {
        // SAFETY: The message type selects the initialized ChunkFinished union member.
        let chunk = unsafe { message.Info.ChunkFinished };
        let done = chunk.uliTotalBytesTransferred;
        let total = chunk.uliTotalFileSize;
        match catch_unwind(AssertUnwindSafe(|| (context.progress)(done, total))) {
            Ok(true) => {}
            Ok(false) => return COPYFILE2_PROGRESS_CANCEL,
            Err(payload) => {
                context.panic = Some(payload);
                return COPYFILE2_PROGRESS_CANCEL;
            }
        }
        if context.cancel.is_cancelled() {
            return COPYFILE2_PROGRESS_CANCEL;
        }
    }
    COPYFILE2_PROGRESS_CONTINUE
}

fn hresult_error(result: i32) -> io::Error {
    let value = result as u32;
    if value & 0xffff_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((value & 0xffff) as i32)
    } else {
        io::Error::other(format!("CopyFile2 failed with HRESULT 0x{value:08X}"))
    }
}

pub(crate) fn source_times(source: &Path) -> io::Result<FileTimes> {
    let metadata = fs::metadata(source)?;
    Ok(FileTimes {
        creation: metadata.creation_time(),
        access: metadata.last_access_time(),
        write: metadata.last_write_time(),
    })
}

pub(crate) fn open_writable(path: &Path) -> io::Result<File> {
    let mut file = None;
    with_readonly_cleared(path, || {
        file = Some(
            OpenOptions::new()
                .access_mode(FILE_WRITE_ATTRIBUTES)
                .open(path)?,
        );
        Ok(())
    })?;
    file.ok_or_else(|| io::Error::other("file was not opened"))
}

pub(crate) fn set_times(file: &File, times: FileTimes) -> io::Result<()> {
    let creation = filetime(times.creation);
    let access = filetime(times.access);
    let write = filetime(times.write);
    // SAFETY: The handle has FILE_WRITE_ATTRIBUTES access and each FILETIME lives through the call.
    let result = unsafe { SetFileTime(file.as_raw_handle() as HANDLE, &creation, &access, &write) };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(crate) fn flush_file(path: &Path) -> io::Result<()> {
    with_readonly_cleared(path, || {
        OpenOptions::new().write(true).open(path)?.sync_all()
    })
}

pub(crate) fn clear_readonly(path: &Path) -> io::Result<()> {
    set_readonly(path, false)
}

pub(crate) fn file_size(path: &Path) -> io::Result<u64> {
    Ok(fs::metadata(path)?.len())
}

pub(crate) fn verify_size(source: &Path, destination: &Path) -> io::Result<bool> {
    Ok(file_size(source)? == file_size(destination)?)
}

pub(crate) fn verify_content(
    source: &Path,
    destination: &Path,
    mut progress: impl FnMut(u64, u64) -> bool,
) -> io::Result<bool> {
    let mut source_file = File::open(source)?;
    let mut destination_file = File::open(destination)?;
    let total = source_file.metadata()?.len();
    if destination_file.metadata()?.len() != total {
        return Ok(false);
    }
    let mut source_buffer = vec![0; PROGRESS_BLOCK];
    let mut destination_buffer = vec![0; PROGRESS_BLOCK];
    let mut done = 0_u64;
    while done < total {
        let block_len = (total - done).min(PROGRESS_BLOCK as u64) as usize;
        source_file.read_exact(&mut source_buffer[..block_len])?;
        destination_file.read_exact(&mut destination_buffer[..block_len])?;
        if source_buffer[..block_len] != destination_buffer[..block_len] {
            return Ok(false);
        }
        done += block_len as u64;
        if !progress(done, total) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
    }
    Ok(true)
}

fn filetime(value: u64) -> FILETIME {
    FILETIME {
        dwLowDateTime: value as u32,
        dwHighDateTime: (value >> 32) as u32,
    }
}

fn with_readonly_cleared(path: &Path, action: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let attributes = fs::metadata(path)?.file_attributes();
    if attributes & FILE_ATTRIBUTE_READONLY == 0 {
        return action();
    }
    set_readonly(path, false)?;
    let result = action();
    match (result, set_readonly(path, true)) {
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn set_readonly(path: &Path, readonly: bool) -> io::Result<()> {
    let attributes = fs::metadata(path)?.file_attributes();
    let updated = if readonly {
        attributes | FILE_ATTRIBUTE_READONLY
    } else {
        attributes & !FILE_ATTRIBUTE_READONLY
    };
    if updated == attributes {
        return Ok(());
    }
    let path = wide_path(path)?;
    // SAFETY: The path is NUL-terminated and the attribute value was read from its current metadata.
    let result = unsafe { SetFileAttributesW(path.as_ptr(), updated) };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, fs, process::Command};

    use super::{open_writable, set_times, source_times, verify_content, verify_size};

    #[test]
    fn verification_compares_file_data() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source");
        let same = temp.path().join("same");
        let different = temp.path().join("different");
        fs::write(&source, b"copied bytes")?;
        fs::write(&same, b"copied bytes")?;
        fs::write(&different, b"copied bytez")?;

        assert!(verify_size(&source, &same)?);
        assert!(verify_size(&source, &different)?);
        assert!(verify_content(&source, &same, |_, _| true)?);
        assert!(!verify_content(&source, &different, |_, _| true)?);
        assert!(source_times(&source).is_ok());
        Ok(())
    }

    #[test]
    fn timestamp_handle_needs_no_write_data_access() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("write-data-denied");
        fs::write(&path, b"readable file")?;

        let identity = Command::new("whoami").output()?;
        if !identity.status.success() {
            return Err(std::io::Error::other("whoami failed to identify the current user").into());
        }
        let identity = String::from_utf8_lossy(&identity.stdout).trim().to_owned();
        let acl = Command::new("icacls")
            .arg(&path)
            .arg("/deny")
            .arg(format!("{identity}:(WD)"))
            .output()?;
        if !acl.status.success() {
            return Err(std::io::Error::other(format!(
                "icacls failed to deny write data: {}",
                String::from_utf8_lossy(&acl.stderr)
            ))
            .into());
        }
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());

        let times = source_times(&path)?;
        let file = open_writable(&path)?;
        set_times(&file, times)?;
        Ok(())
    }
}
