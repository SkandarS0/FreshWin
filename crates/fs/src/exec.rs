//! The functions that actually change the disk. Called only by `Fs::execute`.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

use tempfile::NamedTempFile;

use crate::{FsError, Op, Step};

pub(crate) fn run_step(step: &Step) -> Result<(), FsError> {
    match step {
        Step::CreateDir { path } => create_dir(path),
        Step::WriteFile {
            path,
            content,
            replace,
        } => write_file(path, content.as_bytes(), *replace),
    }
}

fn create_dir(path: &Path) -> Result<(), FsError> {
    fs::create_dir_all(path).map_err(|source| {
        if path.is_file() {
            FsError::not_a_directory(path)
        } else {
            FsError::io(Op::CreateDir, path, source)
        }
    })
}

fn write_file(path: &Path, bytes: &[u8], replace: bool) -> Result<(), FsError> {
    if replace {
        write_atomic(path, bytes)
    } else {
        write_new(path, bytes)
    }
}

/// Creates the file, failing if it exists. `create_new` makes "does it
/// exist?" and "create it" one atomic step. A partly written file is removed
/// again, because this call created it.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), FsError> {
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(source) => {
            return Err(if path.is_dir() {
                FsError::not_a_file(path)
            } else if source.kind() == io::ErrorKind::AlreadyExists {
                FsError::already_exists(path)
            } else {
                FsError::io(Op::Create, path, source)
            });
        }
    };

    if let Err(source) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(FsError::io(Op::Write, path, source));
    }
    Ok(())
}

/// Writes to a temp file next to `path` and renames it into place, so a crash
/// never leaves a half-written file, and readers see the old content or the
/// new, never something in between.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), FsError> {
    if path.is_dir() {
        return Err(FsError::not_a_file(path));
    }
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };

    let mut tmp = NamedTempFile::new_in(dir).map_err(|e| FsError::io(Op::Create, path, e))?;
    tmp.write_all(bytes)
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| FsError::io(Op::Write, path, e))?;
    tmp.persist(path)
        .map_err(|e| FsError::io(Op::Replace, path, e.error))?;
    Ok(())
}
