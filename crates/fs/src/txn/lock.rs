use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
};

use fwin_path::AbsPath;
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

use crate::{FsError, Op};

#[derive(Debug)]
pub(crate) struct Lock {
    path: AbsPath,
    _file: File,
}

impl Lock {
    pub(crate) fn acquire(journal_dir: &AbsPath) -> Result<Self, FsError> {
        let path = journal_dir.join("lock").map_err(FsError::Path)?;
        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(true)
            .create(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let file = options.open(path.as_path()).map_err(|source| {
            if matches!(source.raw_os_error(), Some(32 | 33)) {
                FsError::Busy {
                    journal_dir: journal_dir.clone(),
                }
            } else {
                FsError::Io {
                    op: Op::Create,
                    path: path.clone(),
                    source,
                }
            }
        })?;
        let metadata = file.metadata().map_err(|source| FsError::Io {
            op: Op::Stat,
            path: path.clone(),
            source,
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(FsError::Invalid {
                path,
                reason: "journal lock is not a regular file".to_owned(),
            });
        }
        Ok(Self { path, _file: file })
    }

    pub(crate) fn path(&self) -> &AbsPath {
        &self.path
    }
}

pub(crate) fn remove_lock(path: &AbsPath) {
    match fs::remove_file(path.as_path()) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => {}
    }
}
