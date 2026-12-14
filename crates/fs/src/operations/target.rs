//! Planning shared by the operations that put a file at a target path.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{Backup, FsError, Op, Overwrite, Plan, Step, WriteOutcome};

/// The steps that put a file at `target`, following the overwrite policy.
///
/// `make(replace)` builds the step that writes the target itself (a
/// `WriteFile` or a `CopyFile`). Only the target, its backup path and the
/// target's ancestors are inspected, never anything an earlier step of the
/// same plan will create.
pub(super) fn plan_target(
    target: &Path,
    overwrite: &Overwrite,
    parents: bool,
    make: impl Fn(bool) -> Step,
) -> Result<Vec<Step>, FsError> {
    match fs::symlink_metadata(target) {
        Ok(meta) if meta.is_dir() => Err(FsError::not_a_file(target)),
        Ok(_) => match overwrite {
            Overwrite::Fail => Err(FsError::already_exists(target)),
            Overwrite::Skip => Ok(Vec::new()),
            Overwrite::Replace => Ok(vec![make(true)]),
            Overwrite::Backup(backup) => backup_steps(target, backup, make),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut steps = Vec::new();
            if parents {
                steps.extend(
                    missing_parents(target)?
                        .into_iter()
                        .map(|path| Step::CreateDir { path }),
                );
            }
            steps.push(make(false));
            Ok(steps)
        }
        Err(error) => Err(FsError::io(Op::Stat, target, error)),
    }
}

/// Copy the old file aside, then replace it atomically. Whatever happens
/// between the two steps, the target holds the old or the new content.
fn backup_steps(
    target: &Path,
    backup: &Backup,
    make: impl Fn(bool) -> Step,
) -> Result<Vec<Step>, FsError> {
    let backup_path = backup.target_for(target)?;
    let replace = match fs::symlink_metadata(&backup_path) {
        Ok(meta) if meta.is_dir() => return Err(FsError::not_a_file(&backup_path)),
        Ok(_) => true, // an older backup of the same name is replaced
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(FsError::io(Op::Stat, &backup_path, error)),
    };
    Ok(vec![
        Step::CopyFile {
            from: target.to_path_buf(),
            to: backup_path,
            replace,
        },
        make(true),
    ])
}

/// The ancestors of `path` that do not exist yet, outermost first.
///
/// # Errors
///
/// Fails if the nearest existing ancestor is a file, because nothing can be
/// created below it.
fn missing_parents(path: &Path) -> Result<Vec<PathBuf>, FsError> {
    let mut missing = Vec::new();
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        match fs::metadata(ancestor) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => return Err(FsError::not_a_directory(ancestor)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.to_path_buf());
            }
            Err(error) => return Err(FsError::io(Op::Stat, ancestor, error)),
        }
    }
    missing.reverse();
    Ok(missing)
}

/// Whether two paths lead to the same file. A path that does not exist is
/// not the same as anything.
///
/// Hard links to one file are not detected.
pub(super) fn same_file(a: &Path, b: &Path) -> Result<bool, FsError> {
    let a_real = fs::canonicalize(a).map_err(|e| FsError::io(Op::Stat, a, e))?;
    match fs::canonicalize(b) {
        Ok(b_real) => Ok(a_real == b_real),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(FsError::io(Op::Stat, b, error)),
    }
}

/// The outcome of a plan made by [`plan_target`] for `target`. Pure: it reads
/// only the plan, so a dry run gives the same answer as a real one.
pub(super) fn write_outcome(plan: &Plan, target: &Path) -> WriteOutcome {
    let backup = plan.steps().iter().find_map(|step| match step {
        Step::CopyFile { from, to, .. } if from == target => Some(to.clone()),
        _ => None,
    });
    let replaced = plan.steps().iter().any(|step| match step {
        Step::WriteFile {
            path,
            replace: true,
            ..
        } => path == target,
        Step::CopyFile {
            to, replace: true, ..
        }
        | Step::Rename {
            to, replace: true, ..
        } => to == target,
        _ => false,
    });

    if plan.is_empty() {
        WriteOutcome::Skipped
    } else if replaced {
        WriteOutcome::Replaced { backup }
    } else {
        WriteOutcome::Created
    }
}

/// Refuses to replace the source with itself, or to let a backup land on it.
/// Does nothing when the target does not exist.
pub(super) fn guard_source(from: &Path, to: &Path, overwrite: &Overwrite) -> Result<(), FsError> {
    if fs::symlink_metadata(to).is_err() {
        return Ok(());
    }
    let invalid = |reason: &str| FsError::Invalid {
        path: to.to_path_buf(),
        reason: reason.to_owned(),
    };

    if same_file(from, to)? {
        return Err(invalid("the source and the target are the same file"));
    }
    if let Overwrite::Backup(backup) = overwrite {
        let backup_path = backup.target_for(to)?;
        if same_file(from, &backup_path)? {
            return Err(invalid("the backup would overwrite the source file"));
        }
    }
    Ok(())
}
