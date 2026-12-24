use std::io;

use fwin_path::{AbsPath, validate_component};

use crate::{FsError, Op, read::EntryKind};

pub(crate) fn validate_target(path: &AbsPath) -> Result<(), FsError> {
    if path.is_root() {
        Err(invalid(path, "a drive or share root cannot be changed"))
    } else {
        Ok(())
    }
}

pub(crate) fn validate_new_name(path: &AbsPath) -> Result<(), FsError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid(path, "new component is not valid Unicode"))?;
    validate_component(name).map_err(|error| invalid(path, error.to_string()))
}

pub(crate) fn parent(path: &AbsPath) -> Result<AbsPath, FsError> {
    path.parent()
        .ok_or_else(|| invalid(path, "a drive or share root has no parent"))
}

pub(crate) fn missing_parents(
    path: &AbsPath,
    mut entry_kind: impl FnMut(&AbsPath) -> Result<Option<EntryKind>, FsError>,
    mut is_directory_following: impl FnMut(&AbsPath) -> Result<bool, FsError>,
) -> Result<Vec<AbsPath>, FsError> {
    let mut current = parent(path)?;
    let mut missing = Vec::new();
    loop {
        match entry_kind(&current)? {
            Some(EntryKind::Dir) => break,
            Some(EntryKind::Link) if is_directory_following(&current)? => break,
            Some(_) => return Err(FsError::NotADirectory(current)),
            None if current.is_root() => {
                return Err(io_error(
                    Op::Stat,
                    &current,
                    io::Error::from(io::ErrorKind::NotFound),
                ));
            }
            None => {
                missing.push(current.clone());
                current = parent(&current)?;
            }
        }
    }
    missing.reverse();
    Ok(missing)
}

fn invalid(path: &AbsPath, reason: impl Into<String>) -> FsError {
    FsError::Invalid {
        path: path.clone(),
        reason: reason.into(),
    }
}

fn io_error(op: Op, path: &AbsPath, source: io::Error) -> FsError {
    FsError::Io {
        op,
        path: path.clone(),
        source,
    }
}
