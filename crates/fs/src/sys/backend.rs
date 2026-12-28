use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
};

use fwin_path::AbsPath;

use super::{FileId, file_id, file_id_following, rename};
use crate::{
    CancelToken,
    read::{self, EntryKind},
    retry::{self, RetryError, RetryPolicy},
};

pub(crate) trait Backend {
    fn crash_requested(&self) -> bool {
        false
    }
    fn file_id(&self, path: &AbsPath) -> io::Result<Option<FileId>>;
    fn file_id_following(&self, path: &AbsPath) -> io::Result<Option<FileId>>;
    fn is_file_following(&self, path: &AbsPath) -> io::Result<bool>;
    fn entry_kind(&self, path: &AbsPath) -> io::Result<Option<EntryKind>>;
    fn rename(&self, from: &AbsPath, to: &AbsPath, replace: bool) -> io::Result<()>;
    fn remove_file(&self, path: &AbsPath) -> io::Result<()>;
    fn remove_dir(&self, path: &AbsPath) -> io::Result<()>;
    fn remove_dir_all(&self, path: &AbsPath) -> io::Result<()>;
    fn create_dir(&self, path: &AbsPath) -> io::Result<()>;
    fn create_file(&self, path: &AbsPath, contents: &[u8], durable: bool) -> io::Result<()>;
    fn copy_file(
        &self,
        source: &AbsPath,
        destination: &AbsPath,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> io::Result<()>;
    fn hard_link(&self, source: &AbsPath, target: &AbsPath) -> io::Result<()>;
    fn is_readonly(&self, path: &AbsPath) -> io::Result<bool>;
    fn is_directory_following(&self, path: &AbsPath) -> io::Result<bool>;
    fn is_directory_empty(&self, path: &AbsPath) -> io::Result<bool>;

    fn rename_with_retry(
        &self,
        from: &AbsPath,
        to: &AbsPath,
        replace: bool,
        policy: RetryPolicy,
        cancel: Option<&CancelToken>,
    ) -> Result<(), RetryError> {
        retry::run(policy, cancel, false, || self.rename(from, to, replace))
    }

    fn remove_file_with_retry(
        &self,
        path: &AbsPath,
        policy: RetryPolicy,
        cancel: Option<&CancelToken>,
    ) -> Result<(), RetryError> {
        retry::run(policy, cancel, false, || self.remove_file(path))
    }

    fn remove_dir_with_retry(
        &self,
        path: &AbsPath,
        policy: RetryPolicy,
        cancel: Option<&CancelToken>,
    ) -> Result<(), RetryError> {
        retry::run(policy, cancel, true, || self.remove_dir(path))
    }

    fn remove_dir_all_with_retry(
        &self,
        path: &AbsPath,
        policy: RetryPolicy,
        cancel: Option<&CancelToken>,
    ) -> Result<(), RetryError> {
        retry::run(policy, cancel, true, || self.remove_dir_all(path))
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct SystemBackend;

impl Backend for SystemBackend {
    fn file_id(&self, path: &AbsPath) -> io::Result<Option<FileId>> {
        file_id(path.as_path())
    }

    fn file_id_following(&self, path: &AbsPath) -> io::Result<Option<FileId>> {
        file_id_following(path.as_path())
    }

    fn is_file_following(&self, path: &AbsPath) -> io::Result<bool> {
        Ok(fs::metadata(path.as_path())?.is_file())
    }

    fn entry_kind(&self, path: &AbsPath) -> io::Result<Option<EntryKind>> {
        match fs::symlink_metadata(path.as_path()) {
            Ok(metadata) => {
                let kind = metadata.file_type();
                if read::metadata_is_link(&metadata) {
                    Ok(Some(EntryKind::Link))
                } else if kind.is_dir() {
                    Ok(Some(EntryKind::Dir))
                } else if kind.is_file() {
                    Ok(Some(EntryKind::File))
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unsupported filesystem entry type",
                    ))
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn rename(&self, from: &AbsPath, to: &AbsPath, replace: bool) -> io::Result<()> {
        rename(from.as_path(), to.as_path(), replace)
    }

    fn remove_file(&self, path: &AbsPath) -> io::Result<()> {
        fs::remove_file(path.as_path())
    }

    fn remove_dir(&self, path: &AbsPath) -> io::Result<()> {
        fs::remove_dir(path.as_path())
    }

    fn remove_dir_all(&self, path: &AbsPath) -> io::Result<()> {
        fs::remove_dir_all(path.as_path())
    }

    fn create_dir(&self, path: &AbsPath) -> io::Result<()> {
        fs::create_dir(path.as_path())
    }

    fn create_file(&self, path: &AbsPath, contents: &[u8], durable: bool) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path.as_path())?;
        file.write_all(contents)?;
        if durable {
            file.sync_all()?;
        }
        Ok(())
    }

    fn copy_file(
        &self,
        source: &AbsPath,
        destination: &AbsPath,
        cancel: &CancelToken,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> io::Result<()> {
        super::copy::copy_file(source.as_path(), destination.as_path(), cancel, progress)
    }

    fn hard_link(&self, source: &AbsPath, target: &AbsPath) -> io::Result<()> {
        fs::hard_link(source.as_path(), target.as_path())
    }

    fn is_readonly(&self, path: &AbsPath) -> io::Result<bool> {
        Ok(fs::metadata(path.as_path())?.permissions().readonly())
    }

    fn is_directory_following(&self, path: &AbsPath) -> io::Result<bool> {
        Ok(fs::metadata(path.as_path())?.is_dir())
    }

    fn is_directory_empty(&self, path: &AbsPath) -> io::Result<bool> {
        Ok(fs::read_dir(path.as_path())?.next().is_none())
    }
}
