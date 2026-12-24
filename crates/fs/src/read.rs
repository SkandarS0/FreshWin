use std::{fs, io, os::windows::fs::MetadataExt, path::Path};

use fwin_path::AbsPath;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use crate::{FsError, Op};

/// The kind of a filesystem entry, without following a final link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntryKind {
    /// A regular file.
    File,
    /// A directory.
    Dir,
    /// A symbolic link, junction, or other reparse point.
    Link,
}

pub(crate) fn metadata_is_link(metadata: &fs::Metadata) -> bool {
    let file_type = metadata.file_type();
    is_link(&file_type, metadata.file_attributes())
}

fn is_link(file_type: &fs::FileType, file_attributes: u32) -> bool {
    file_type.is_symlink() || file_attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Reads the contents of a file.
///
/// # Errors
///
/// Returns [`FsError`] when the path cannot be resolved or read.
pub fn read(path: impl AsRef<Path>) -> Result<Vec<u8>, FsError> {
    let path = AbsPath::new(path)?;
    fs::read(path.as_path()).map_err(|source| FsError::Io {
        op: Op::Read,
        path,
        source,
    })
}

/// Reads a file as UTF-8 text.
///
/// # Errors
///
/// Returns [`FsError`] when the path cannot be resolved, read, or decoded as UTF-8.
pub fn read_to_string(path: impl AsRef<Path>) -> Result<String, FsError> {
    let path = AbsPath::new(path)?;
    fs::read_to_string(path.as_path()).map_err(|source| FsError::Io {
        op: Op::Read,
        path,
        source,
    })
}

/// Returns the kind of a path without following its final link.
///
/// # Errors
///
/// Returns [`FsError`] when metadata cannot be read or the entry has an unsupported kind.
pub fn entry_kind(path: impl AsRef<Path>) -> Result<Option<EntryKind>, FsError> {
    let path = AbsPath::new(path)?;
    match fs::symlink_metadata(path.as_path()) {
        Ok(metadata) => {
            let file_type = metadata.file_type();
            if metadata_is_link(&metadata) {
                Ok(Some(EntryKind::Link))
            } else if file_type.is_dir() {
                Ok(Some(EntryKind::Dir))
            } else if file_type.is_file() {
                Ok(Some(EntryKind::File))
            } else {
                Err(FsError::Io {
                    op: Op::Stat,
                    path,
                    source: io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unsupported filesystem entry type",
                    ),
                })
            }
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(FsError::Io {
            op: Op::Stat,
            path,
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    #[test]
    fn non_symlink_reparse_point_is_a_link() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("file");
        fs::write(&path, b"contents")?;
        let file_type = fs::symlink_metadata(path)?.file_type();

        assert!(!file_type.is_symlink());
        assert!(is_link(&file_type, FILE_ATTRIBUTE_REPARSE_POINT));

        Ok(())
    }
}
