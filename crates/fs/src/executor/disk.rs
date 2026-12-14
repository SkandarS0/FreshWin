//! The functions that actually change the disk. Called only by `Fs::execute`.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::Path,
};

use tempfile::NamedTempFile;

use crate::{FsError, Op, Step};

/// What a step removed, for the report.
#[derive(Debug, Default)]
pub(crate) struct Removed {
    pub(crate) files: u64,
    pub(crate) dirs: u64,
}

pub(crate) fn run_step(step: &Step) -> Result<Removed, FsError> {
    match step {
        Step::CreateDir { path } => create_dir(path)?,
        Step::WriteFile {
            path,
            content,
            replace,
        } => {
            let bytes = content.as_bytes();
            let fill = |file: &mut File| file.write_all(bytes);
            if *replace {
                replace_with(path, Op::Write, fill)?;
            } else {
                create_new_with(path, Op::Write, fill)?;
            }
        }
        Step::CopyFile { from, to, replace } => copy_file(from, to, *replace)?,
        Step::RemoveFile { path } => return remove_file_step(path),
        Step::RemoveTree { path } => return remove_tree_step(path),
        Step::Rename { from, to, replace } => rename(from, to, *replace)?,
    }
    Ok(Removed::default())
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

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Windows refuses to delete read-only files. Clears the attribute and says
/// whether it did, so the caller can retry. Links and directories are left
/// alone.
#[allow(clippy::permissions_set_readonly_false)] // this crate only runs on Windows
fn clear_readonly(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || meta.is_dir() || !meta.permissions().readonly() {
        return false;
    }
    let mut permissions = meta.permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions).is_ok()
}

/// Removes a file, or a link itself. A directory symlink or junction is
/// removed with `remove_dir`, which never touches what it points to.
fn remove_file_entry(path: &Path) -> io::Result<()> {
    let error = match fs::remove_file(path) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    if is_link(path) && fs::remove_dir(path).is_ok() {
        return Ok(());
    }
    if clear_readonly(path) {
        return fs::remove_file(path);
    }
    Err(error)
}

fn remove_dir_entry(path: &Path) -> io::Result<()> {
    match fs::remove_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            // A read-only attribute on the directory itself, if that is it.
            let mut permissions = fs::metadata(path)?.permissions();
            if !permissions.readonly() {
                return Err(error);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
            fs::remove_dir(path)
        }
        other => other,
    }
}

fn remove_file_step(path: &Path) -> Result<Removed, FsError> {
    match remove_file_entry(path) {
        Ok(()) => Ok(Removed { files: 1, dirs: 0 }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Removed::default()),
        Err(error) => Err(if path.is_dir() && !is_link(path) {
            FsError::not_a_file(path)
        } else {
            FsError::io(Op::Remove, path, error)
        }),
    }
}

fn remove_tree_step(path: &Path) -> Result<Removed, FsError> {
    // The plan said "directory", but the path may have become a link since.
    // `read_dir` would follow it, so remove only the link.
    if is_link(path) {
        return remove_file_step(path);
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_dir() => return Err(FsError::not_a_directory(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Removed::default()),
        Err(error) => return Err(FsError::io(Op::Stat, path, error)),
        Ok(_) => {}
    }
    remove_tree(path)
}

/// Depth-first removal that never follows links: `DirEntry::file_type` does
/// not resolve them, so a link is reported as a link and removed as one.
fn remove_tree(path: &Path) -> Result<Removed, FsError> {
    let mut removed = Removed::default();
    let entries = fs::read_dir(path).map_err(|e| FsError::io(Op::Read, path, e))?;

    for entry in entries {
        let entry = entry.map_err(|e| FsError::io(Op::Read, path, e))?;
        let child = entry.path();
        let kind = entry
            .file_type()
            .map_err(|e| FsError::io(Op::Stat, &child, e))?;

        if kind.is_dir() {
            let inner = remove_tree(&child)?;
            removed.files += inner.files;
            removed.dirs += inner.dirs;
        } else {
            remove_file_entry(&child).map_err(|e| FsError::io(Op::Remove, &child, e))?;
            removed.files += 1;
        }
    }

    remove_dir_entry(path).map_err(|e| FsError::io(Op::Remove, path, e))?;
    removed.dirs += 1;
    Ok(removed)
}

fn crosses_devices(error: &io::Error) -> bool {
    // ERROR_NOT_SAME_DEVICE is 17; the raw code is a fallback in case the
    // kind mapping misses it.
    error.kind() == io::ErrorKind::CrossesDevices || error.raw_os_error() == Some(17)
}

fn rename(from: &Path, to: &Path, replace: bool) -> Result<(), FsError> {
    // `fs::rename` replaces an existing file silently, so look first.
    match fs::symlink_metadata(to) {
        Ok(meta) => {
            if !replace {
                return Err(FsError::already_exists(to));
            }
            if meta.is_dir() {
                return Err(FsError::not_a_file(to));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(FsError::io(Op::Stat, to, error)),
    }

    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if crosses_devices(&error) => move_across_volumes(from, to, replace),
        Err(source) => Err(FsError::Transfer {
            op: Op::Move,
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source,
        }),
    }
}

/// Copy, compare sizes, then remove the source. The source is only removed
/// after the copy is complete and has the right size.
fn move_across_volumes(from: &Path, to: &Path, replace: bool) -> Result<(), FsError> {
    let meta = fs::symlink_metadata(from).map_err(|e| FsError::io(Op::Stat, from, e))?;
    if !meta.is_file() {
        return Err(FsError::Invalid {
            path: from.to_path_buf(),
            reason: "only files can be moved to another volume for now".into(),
        });
    }

    copy_file(from, to, replace)?;

    let copied = fs::metadata(to)
        .map_err(|e| FsError::io(Op::Stat, to, e))?
        .len();
    if copied != meta.len() {
        if !replace {
            let _ = fs::remove_file(to); // this call created it
        }
        return Err(FsError::Invalid {
            path: to.to_path_buf(),
            reason: "the copy has a different size than the source; the source was kept".into(),
        });
    }

    remove_file_entry(from).map_err(|e| FsError::io(Op::Remove, from, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn cross_volume_fallback_copies_then_removes_the_source() -> TestResult {
        let root = tempfile::tempdir()?;
        let (from, to) = (root.path().join("a"), root.path().join("b"));
        fs::write(&from, "data")?;

        move_across_volumes(&from, &to, false)?;

        assert_eq!(fs::read_to_string(&to)?, "data");
        assert!(!from.exists());
        Ok(())
    }

    #[test]
    fn cross_volume_fallback_keeps_the_source_when_the_copy_fails() -> TestResult {
        let root = tempfile::tempdir()?;
        let (from, to) = (root.path().join("a"), root.path().join("b"));
        fs::write(&from, "new")?;
        fs::write(&to, "existing")?;

        let result = move_across_volumes(&from, &to, false);

        assert!(matches!(result, Err(FsError::AlreadyExists(_))));
        assert_eq!(fs::read_to_string(&from)?, "new");
        assert_eq!(fs::read_to_string(&to)?, "existing");
        Ok(())
    }

    #[test]
    fn cross_volume_fallback_refuses_directories() -> TestResult {
        let root = tempfile::tempdir()?;
        let from = root.path().join("d");
        fs::create_dir(&from)?;

        let result = move_across_volumes(&from, &root.path().join("e"), false);

        assert!(matches!(result, Err(FsError::Invalid { .. })));
        assert!(from.is_dir());
        Ok(())
    }
}
