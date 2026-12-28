use std::{ffi::OsString, fs, io, path::Path};

use fwin_path::AbsPath;

use crate::{FsError, Op, txn::journal::JournalRecord};

pub(crate) fn new_root(path: impl AsRef<Path>) -> Result<AbsPath, FsError> {
    let path = AbsPath::new(path)?;
    if path.is_root() {
        return Err(invalid(&path, "a drive or share root cannot be a scope"));
    }
    let resolved = resolve(&path, true)?;
    match fs::metadata(resolved.as_path()) {
        Ok(metadata) if !metadata.is_dir() => Err(FsError::NotADirectory(resolved)),
        Ok(_) => Ok(resolved),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(resolved),
        Err(source) => Err(FsError::Io {
            op: Op::Stat,
            path: resolved,
            source,
        }),
    }
}

pub(crate) fn check(scope: &AbsPath, path: &AbsPath, follow_final: bool) -> Result<(), FsError> {
    let resolved = resolve(path, follow_final)?;
    if resolved.starts_with_ignore_case(scope) {
        Ok(())
    } else {
        Err(FsError::OutsideScope {
            path: path.clone(),
            scope: scope.clone(),
        })
    }
}

pub(crate) fn is_root(
    scope: &AbsPath,
    path: &AbsPath,
    follow_final: bool,
) -> Result<bool, FsError> {
    Ok(resolve(path, follow_final)?.eq_ignore_case(scope))
}

pub(crate) fn resolve(path: &AbsPath, follow_final: bool) -> Result<AbsPath, FsError> {
    if !follow_final && !path.is_root() {
        let parent = path
            .parent()
            .ok_or_else(|| invalid(path, "path has no parent"))?;
        let resolved_parent = resolve_deepest(&parent)?;
        let name = path
            .file_name()
            .ok_or_else(|| invalid(path, "path has no final component"))?;
        return resolved_parent.join(name).map_err(FsError::Path);
    }
    resolve_deepest(path)
}

pub(crate) fn validate_journal(
    scope: &AbsPath,
    records: &[JournalRecord],
    journal_id: &str,
) -> Result<(), FsError> {
    let folders: Vec<&AbsPath> = records
        .iter()
        .filter_map(|record| match record {
            JournalRecord::Folder { path, .. } => Some(path),
            _ => None,
        })
        .collect();
    let mkdirs: Vec<&AbsPath> = records
        .iter()
        .filter_map(|record| match record {
            JournalRecord::Mkdir { path, .. } => Some(path),
            _ => None,
        })
        .collect();

    for record in records {
        match record {
            JournalRecord::Folder { path, .. } => {
                validate_folder(scope, path, journal_id, &mkdirs)?;
            }
            JournalRecord::Mkdir { path, .. } => {
                if !within(scope, path, false)?
                    && !is_created_scope_parent(scope, path, journal_id, &folders, &mkdirs)
                {
                    return Err(outside(path, scope));
                }
            }
            JournalRecord::Create { path, .. } | JournalRecord::Defer { path, .. } => {
                check(scope, path, false)?;
            }
            JournalRecord::Keep { path, staged, .. } => {
                check(scope, path, false)?;
                validate_staged_path(path, staged, journal_id, &folders, scope)?;
            }
            JournalRecord::Stage { path, staged, .. } => {
                check(scope, path, false)?;
                validate_staged_path(path, staged, journal_id, &folders, scope)?;
            }
            JournalRecord::Move { from, to, .. } => {
                check(scope, from, false)?;
                check(scope, to, false)?;
            }
            JournalRecord::Committing | JournalRecord::Done => {}
        }
    }
    Ok(())
}

fn validate_folder(
    scope: &AbsPath,
    folder: &AbsPath,
    journal_id: &str,
    mkdirs: &[&AbsPath],
) -> Result<(), FsError> {
    if !valid_folder_name(folder, journal_id) {
        return Err(outside(folder, scope));
    }
    let parent = folder
        .parent()
        .ok_or_else(|| invalid(folder, "staging folder has no parent"))?;
    if within(scope, folder, false)?
        || mkdirs.iter().any(|mkdir| {
            mkdir
                .parent()
                .is_some_and(|mkdir_parent| mkdir_parent.eq_ignore_case(&parent))
                && scope_is_at_or_below(scope, mkdir).unwrap_or(false)
        })
    {
        Ok(())
    } else {
        Err(outside(folder, scope))
    }
}

fn validate_staged_path(
    original: &AbsPath,
    staged: &AbsPath,
    journal_id: &str,
    folders: &[&AbsPath],
    scope: &AbsPath,
) -> Result<(), FsError> {
    let valid = folders.iter().any(|folder| {
        valid_folder_name(folder, journal_id)
            && folder.parent().is_some_and(|parent| {
                original
                    .parent()
                    .is_some_and(|original_parent| parent.eq_ignore_case(&original_parent))
            })
            && staged.starts_with_ignore_case(folder)
            && !staged.eq_ignore_case(folder)
    });
    if valid {
        Ok(())
    } else {
        Err(outside(staged, scope))
    }
}

fn is_created_scope_parent(
    scope: &AbsPath,
    path: &AbsPath,
    journal_id: &str,
    folders: &[&AbsPath],
    mkdirs: &[&AbsPath],
) -> bool {
    scope_is_strictly_below(scope, path).unwrap_or(false)
        && mkdirs.iter().any(|top| {
            scope_is_strictly_below(scope, top).unwrap_or(false)
                && resolve(path, false)
                    .ok()
                    .zip(resolve(top, false).ok())
                    .is_some_and(|(path, top)| path.starts_with_ignore_case(&top))
                && folders.iter().any(|folder| {
                    valid_folder_name(folder, journal_id)
                        && top.parent().zip(folder.parent()).is_some_and(
                            |(top_parent, folder_parent)| top_parent.eq_ignore_case(&folder_parent),
                        )
                })
        })
}

fn scope_is_at_or_below(scope: &AbsPath, path: &AbsPath) -> Result<bool, FsError> {
    Ok(scope.starts_with_ignore_case(&resolve(path, false)?))
}

fn scope_is_strictly_below(scope: &AbsPath, path: &AbsPath) -> Result<bool, FsError> {
    let resolved = resolve(path, false)?;
    Ok(scope.starts_with_ignore_case(&resolved) && !scope.eq_ignore_case(&resolved))
}

fn valid_folder_name(path: &AbsPath, journal_id: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == format!(".fwin-txn-{journal_id}"))
}

fn within(scope: &AbsPath, path: &AbsPath, follow_final: bool) -> Result<bool, FsError> {
    Ok(resolve(path, follow_final)?.starts_with_ignore_case(scope))
}

fn resolve_deepest(path: &AbsPath) -> Result<AbsPath, FsError> {
    let mut current = path.clone();
    let mut suffix = Vec::<OsString>::new();
    loop {
        match fs::canonicalize(current.as_path()) {
            Ok(canonical) => {
                let mut resolved = AbsPath::new(canonical)?;
                for component in suffix.iter().rev() {
                    resolved = resolved.join(component)?;
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound && !current.is_root() => {
                let name = current
                    .file_name()
                    .ok_or_else(|| invalid(&current, "path has no final component"))?;
                suffix.push(name.to_os_string());
                current = current
                    .parent()
                    .ok_or_else(|| invalid(path, "path has no existing ancestor"))?;
            }
            Err(source) => {
                return Err(FsError::Io {
                    op: Op::Stat,
                    path: current,
                    source,
                });
            }
        }
    }
}

fn invalid(path: &AbsPath, reason: &str) -> FsError {
    FsError::Invalid {
        path: path.clone(),
        reason: reason.to_owned(),
    }
}

fn outside(path: &AbsPath, scope: &AbsPath) -> FsError {
    FsError::OutsideScope {
        path: path.clone(),
        scope: scope.clone(),
    }
}
