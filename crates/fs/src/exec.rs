//! The functions that actually change the disk. Called only by `Fs::execute`.

use std::{
    fs::{self, File, OpenOptions},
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
        } => {
            let bytes = content.as_bytes();
            let fill = |file: &mut File| file.write_all(bytes);
            if *replace {
                replace_with(path, Op::Write, fill)
            } else {
                create_new_with(path, Op::Write, fill)
            }
        }
        Step::CopyFile { from, to, replace } => copy_file(from, to, *replace),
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

fn copy_file(from: &Path, to: &Path, replace: bool) -> Result<(), FsError> {
    let mut source = File::open(from).map_err(|e| {
        if from.is_dir() {
            FsError::not_a_file(from)
        } else {
            FsError::io(Op::Read, from, e)
        }
    })?;
    if source.metadata().is_ok_and(|meta| meta.is_dir()) {
        return Err(FsError::not_a_file(from));
    }

    let fill = |file: &mut File| io::copy(&mut source, file).map(|_| ());
    if replace {
        replace_with(to, Op::Copy, fill)
    } else {
        create_new_with(to, Op::Copy, fill)
    }
}

/// Creates the file, failing if it exists. `create_new` makes "does it
/// exist?" and "create it" one atomic step. A partly written file is removed
/// again, because this call created it.
fn create_new_with(
    path: &Path,
    op: Op,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), FsError> {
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

    if let Err(source) = fill(&mut file).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(FsError::io(op, path, source));
    }
    Ok(())
}

/// Fills a temp file next to `path` and renames it into place, so a crash
/// never leaves a half-written file, and readers see the old content or the
/// new, never something in between. The new file gets default permissions,
/// not the old file's.
fn replace_with(
    path: &Path,
    op: Op,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), FsError> {
    if path.is_dir() {
        return Err(FsError::not_a_file(path));
    }
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };

    let mut tmp = NamedTempFile::new_in(dir).map_err(|e| FsError::io(Op::Create, path, e))?;
    fill(tmp.as_file_mut())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| FsError::io(op, path, e))?;
    tmp.persist(path)
        .map_err(|e| FsError::io(Op::Replace, path, e.error))?;
    Ok(())
}
