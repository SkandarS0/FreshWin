use std::io;

use fwin_path::AbsPath;

use super::journal::JournalRecord;
use crate::{RetryPolicy, RollbackFailure, read::EntryKind, retry, sys::backend::Backend};

pub(crate) fn undo_with_retry<B: Backend + ?Sized>(
    records: &[JournalRecord],
    backend: &B,
    retry_policy: RetryPolicy,
) -> Vec<RollbackFailure> {
    let transaction_items = records
        .iter()
        .filter_map(|record| match record {
            JournalRecord::Create { path, id } => Some((path, *id)),
            JournalRecord::Move { to, id, .. } => Some((to, *id)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let created_items = records
        .iter()
        .filter_map(|record| match record {
            JournalRecord::Create { path, id } => Some((path, *id)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut failures = Vec::new();
    let mut failed_move_targets = Vec::new();
    for (index, record) in records.iter().enumerate().rev() {
        let context = UndoContext {
            later_records: &records[index + 1..],
            transaction_items: &transaction_items,
            created_items: &created_items,
        };
        if let Some(failure) = undo_record(
            record,
            &context,
            &failed_move_targets,
            !failures.is_empty(),
            backend,
            retry_policy,
        ) {
            if let JournalRecord::Move { to, .. } = record {
                failed_move_targets.push(to.clone());
            }
            failures.push(failure);
        }
        if backend.crash_requested() {
            break;
        }
    }
    failures
}

#[cfg(test)]
pub(crate) fn undo<B: Backend + ?Sized>(
    records: &[JournalRecord],
    backend: &B,
) -> Vec<RollbackFailure> {
    undo_with_retry(records, backend, RetryPolicy::default())
}

struct UndoContext<'a> {
    later_records: &'a [JournalRecord],
    transaction_items: &'a [(&'a AbsPath, crate::sys::FileId)],
    created_items: &'a [(&'a AbsPath, crate::sys::FileId)],
}

fn undo_record<B: Backend + ?Sized>(
    record: &JournalRecord,
    context: &UndoContext<'_>,
    failed_move_targets: &[AbsPath],
    earlier_failure: bool,
    backend: &B,
    retry_policy: RetryPolicy,
) -> Option<RollbackFailure> {
    match record {
        JournalRecord::Folder { path, id } => match item_id(backend, path) {
            Ok(None) => None,
            Ok(Some(found)) if found == *id => {
                if earlier_failure {
                    None
                } else {
                    backend
                        .remove_dir_all_with_retry(path, retry_policy, None)
                        .err()
                        .map(|error| {
                            failure(
                                path,
                                "could not remove owned staging folder",
                                retry::into_io(error),
                            )
                        })
                }
            }
            Ok(Some(found)) => {
                if context.later_records.iter().any(|later| {
                    matches!(
                        later,
                        JournalRecord::Folder {
                            path: later_path,
                            id: later_id,
                        } if path.eq_ignore_case(later_path) && *later_id == found
                    )
                }) {
                    None
                } else {
                    Some(RollbackFailure::new(
                        path,
                        "staging folder identity changed; it was left alone",
                    ))
                }
            }
            Err(error) => Some(error),
        },
        JournalRecord::Mkdir { path, id } => match item_id(backend, path) {
            Ok(Some(found)) if found == *id => match backend.entry_kind(path) {
                Ok(Some(EntryKind::Dir)) => backend
                    .remove_dir_with_retry(path, retry_policy, None)
                    .err()
                    .map(|error| {
                        failure(
                            path,
                            "created directory was not empty or removable",
                            retry::into_io(error),
                        )
                    }),
                Ok(_) => Some(RollbackFailure::new(
                    path,
                    "created directory identity no longer names a directory",
                )),
                Err(error) => Some(failure(path, "could not inspect created directory", error)),
            },
            Ok(_) => None,
            Err(error) => Some(error),
        },
        JournalRecord::Create { path, id } => match item_id(backend, path) {
            Ok(Some(found)) if found == *id => remove_identified(path, backend, retry_policy),
            Ok(_) => None,
            Err(error) => Some(error),
        },
        JournalRecord::Keep { path, staged, id } => undo_keep(
            path,
            staged,
            *id,
            context.transaction_items,
            failed_move_targets,
            backend,
            retry_policy,
        ),
        JournalRecord::Stage { path, staged, id } => {
            undo_stage(path, staged, *id, backend, retry_policy)
        }
        JournalRecord::Move { from, to, id } => {
            undo_move(from, to, *id, context.created_items, backend, retry_policy)
        }
        JournalRecord::Defer { .. } | JournalRecord::Committing | JournalRecord::Done => None,
    }
}

fn undo_keep<B: Backend + ?Sized>(
    path: &AbsPath,
    staged: &AbsPath,
    id: crate::sys::FileId,
    transaction_items: &[(&AbsPath, crate::sys::FileId)],
    failed_move_targets: &[AbsPath],
    backend: &B,
    retry_policy: RetryPolicy,
) -> Option<RollbackFailure> {
    let target_id = match item_id(backend, path) {
        Ok(target_id) => target_id,
        Err(error) => return Some(error),
    };
    let staged_id = match item_id(backend, staged) {
        Ok(staged_id) => staged_id,
        Err(error) => return Some(error),
    };

    if target_id == Some(id) {
        return match staged_id {
            Some(staged_found) if staged_found == id => backend
                .remove_file_with_retry(staged, retry_policy, None)
                .err()
                .map(|error| {
                    failure(
                        staged,
                        "could not remove retained hard link",
                        retry::into_io(error),
                    )
                }),
            None => None,
            Some(_) => Some(RollbackFailure::new(
                staged,
                "retained path identity changed; it was left alone",
            )),
        };
    }

    let target_is_free = target_id.is_none();
    let target_is_transaction_item = target_id.is_some_and(|found| {
        transaction_items
            .iter()
            .any(|(item_path, item_id)| *item_id == found && item_path.eq_ignore_case(path))
    });
    if target_is_transaction_item
        && failed_move_targets
            .iter()
            .any(|failed_target| failed_target.eq_ignore_case(path))
    {
        return Some(RollbackFailure::new(
            path,
            "an earlier move could not be undone; retained original was left alone",
        ));
    }
    if staged_id != Some(id) || (!target_is_free && !target_is_transaction_item) {
        return Some(RollbackFailure::new(
            path,
            "retained original or transaction target changed; neither item was overwritten",
        ));
    }
    backend
        .rename_with_retry(staged, path, target_is_transaction_item, retry_policy, None)
        .err()
        .map(|error| {
            failure(
                path,
                "could not restore retained original",
                retry::into_io(error),
            )
        })
}

fn undo_stage<B: Backend + ?Sized>(
    path: &AbsPath,
    staged: &AbsPath,
    id: crate::sys::FileId,
    backend: &B,
    retry_policy: RetryPolicy,
) -> Option<RollbackFailure> {
    match item_id(backend, path) {
        Ok(Some(found)) if found == id => return None,
        Ok(_) => {}
        Err(error) => return Some(error),
    }
    match item_id(backend, staged) {
        Ok(Some(found)) if found == id => match item_id(backend, path) {
            Ok(None) => backend
                .rename_with_retry(staged, path, false, retry_policy, None)
                .err()
                .map(|error| failure(path, "could not restore staged item", retry::into_io(error))),
            Ok(Some(_)) => Some(RollbackFailure::new(
                path,
                "target is occupied; staged original was left alone",
            )),
            Err(error) => Some(error),
        },
        Ok(_) => Some(RollbackFailure::new(
            path,
            "staged original is missing or has a different identity",
        )),
        Err(error) => Some(error),
    }
}

fn undo_move<B: Backend + ?Sized>(
    from: &AbsPath,
    to: &AbsPath,
    id: crate::sys::FileId,
    created_items: &[(&AbsPath, crate::sys::FileId)],
    backend: &B,
    retry_policy: RetryPolicy,
) -> Option<RollbackFailure> {
    let from_id = match item_id(backend, from) {
        Ok(from_id) => from_id,
        Err(error) => return Some(error),
    };
    if from_id == Some(id) {
        return None;
    }
    let to_id = match item_id(backend, to) {
        Ok(to_id) => to_id,
        Err(error) => return Some(error),
    };
    if to_id == Some(id) {
        return match from_id {
            None => backend
                .rename_with_retry(to, from, false, retry_policy, None)
                .err()
                .map(|error| failure(from, "could not undo move", retry::into_io(error))),
            Some(_) => Some(RollbackFailure::new(
                from,
                "move source is occupied; moved item was left alone",
            )),
        };
    }
    let was_created_at_source = created_items
        .iter()
        .any(|(path, created_id)| *created_id == id && path.eq_ignore_case(from));
    if from_id.is_none() && was_created_at_source {
        None
    } else {
        Some(RollbackFailure::new(
            to,
            "moved item is missing or has a different identity",
        ))
    }
}

fn remove_identified<B: Backend + ?Sized>(
    path: &AbsPath,
    backend: &B,
    retry_policy: RetryPolicy,
) -> Option<RollbackFailure> {
    match backend.entry_kind(path) {
        Ok(Some(EntryKind::Dir)) => backend
            .remove_dir_with_retry(path, retry_policy, None)
            .err()
            .map(|error| {
                failure(
                    path,
                    "created directory could not be removed",
                    retry::into_io(error),
                )
            }),
        Ok(Some(EntryKind::File | EntryKind::Link)) => backend
            .remove_file_with_retry(path, retry_policy, None)
            .err()
            .map(|error| {
                failure(
                    path,
                    "created file or link could not be removed",
                    retry::into_io(error),
                )
            }),
        Ok(None) => None,
        Err(error) => Some(failure(path, "could not inspect created item", error)),
    }
}

fn item_id<B: Backend + ?Sized>(
    backend: &B,
    path: &AbsPath,
) -> Result<Option<crate::sys::FileId>, RollbackFailure> {
    backend
        .file_id(path)
        .map_err(|error| failure(path, "could not read filesystem identity", error))
}

fn failure(path: &AbsPath, context: &str, error: io::Error) -> RollbackFailure {
    let elevation = if error.raw_os_error() == Some(5) {
        "; retry recovery with elevation"
    } else {
        ""
    };
    RollbackFailure::new(path, format!("{context}: {error}{elevation}"))
}

#[cfg(test)]
mod tests {
    use std::{error::Error, fs, io, path::Path};

    use fwin_path::AbsPath;

    use super::undo;
    use crate::{
        sys::{
            FileId,
            backend::{Backend, SystemBackend},
        },
        txn::journal::JournalRecord,
    };

    fn abs(path: &Path) -> Result<AbsPath, fwin_path::PathError> {
        AbsPath::new(path)
    }

    fn id(path: &AbsPath, backend: &SystemBackend) -> Result<FileId, Box<dyn Error>> {
        backend
            .file_id(path)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "expected item identity").into())
    }

    fn write_file(path: &AbsPath, contents: &[u8]) -> Result<(), Box<dyn Error>> {
        fs::write(path.as_path(), contents)?;
        Ok(())
    }

    #[test]
    fn create_and_mkdir_are_repeatable_and_leave_replacements_alone() -> Result<(), Box<dyn Error>>
    {
        let temp = tempfile::tempdir()?;
        let backend = SystemBackend;
        let root = abs(temp.path())?;
        let dir = root.join("created-dir")?;
        fs::create_dir(dir.as_path())?;
        let dir_id = id(&dir, &backend)?;
        let file = root.join("created.txt")?;
        write_file(&file, b"created")?;
        let file_id = id(&file, &backend)?;
        let mkdir = JournalRecord::Mkdir {
            path: dir.clone(),
            id: dir_id,
        };
        let create = JournalRecord::Create {
            path: file.clone(),
            id: file_id,
        };
        assert!(undo(std::slice::from_ref(&create), &backend).is_empty());
        assert!(undo(std::slice::from_ref(&create), &backend).is_empty());
        assert!(undo(std::slice::from_ref(&mkdir), &backend).is_empty());
        assert!(undo(std::slice::from_ref(&mkdir), &backend).is_empty());
        assert_eq!(backend.file_id(&file)?, None);
        assert_eq!(backend.file_id(&dir)?, None);

        write_file(&file, b"not transaction data")?;
        assert!(undo(std::slice::from_ref(&create), &backend).is_empty());
        assert_eq!(fs::read(file.as_path())?, b"not transaction data");

        let replacement_dir = root.join("replacement-dir")?;
        fs::create_dir(replacement_dir.as_path())?;
        let replacement_dir_id = id(&replacement_dir, &backend)?;
        backend.rename(&replacement_dir, &dir, false)?;
        assert_ne!(replacement_dir_id, dir_id);
        assert!(undo(std::slice::from_ref(&mkdir), &backend).is_empty());
        assert_eq!(backend.file_id(&dir)?, Some(replacement_dir_id));
        Ok(())
    }

    #[test]
    fn records_for_changes_that_never_happened_are_harmless() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let original = root.join("original.txt")?;
        write_file(&original, b"unchanged")?;
        let original_id = id(&original, &backend)?;
        let records = [
            JournalRecord::Folder {
                path: root.join("missing-folder")?,
                id: original_id,
            },
            JournalRecord::Mkdir {
                path: root.join("missing-dir")?,
                id: original_id,
            },
            JournalRecord::Create {
                path: root.join("missing-file")?,
                id: original_id,
            },
            JournalRecord::Keep {
                path: original.clone(),
                staged: root.join("missing-keep")?,
                id: original_id,
            },
            JournalRecord::Stage {
                path: original.clone(),
                staged: root.join("missing-stage")?,
                id: original_id,
            },
            JournalRecord::Move {
                from: original.clone(),
                to: root.join("missing-move")?,
                id: original_id,
            },
            JournalRecord::Defer {
                path: original.clone(),
                id: original_id,
            },
            JournalRecord::Committing,
            JournalRecord::Done,
        ];
        assert!(undo(&records, &backend).is_empty());
        assert_eq!(fs::read(original.as_path())?, b"unchanged");
        Ok(())
    }

    #[test]
    fn keep_restores_original_after_new_item_is_undone() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let target = root.join("target.txt")?;
        let retained = root.join("retained.txt")?;
        let new_temp = root.join("new.tmp")?;
        let backend = SystemBackend;
        write_file(&target, b"old")?;
        let old_id = id(&target, &backend)?;
        fs::hard_link(target.as_path(), retained.as_path())?;
        write_file(&new_temp, b"new")?;
        let new_id = id(&new_temp, &backend)?;
        backend.rename(&new_temp, &target, true)?;
        let records = [
            JournalRecord::Keep {
                path: target.clone(),
                staged: retained.clone(),
                id: old_id,
            },
            JournalRecord::Create {
                path: new_temp.clone(),
                id: new_id,
            },
            JournalRecord::Move {
                from: new_temp,
                to: target.clone(),
                id: new_id,
            },
        ];
        let failures = undo(&records, &backend);
        assert!(failures.is_empty(), "rollback failures: {failures:?}");
        assert_eq!(fs::read(target.as_path())?, b"old");
        assert!(undo(&records, &backend).is_empty());
        assert_eq!(fs::read(target.as_path())?, b"old");
        assert_eq!(backend.file_id(&retained)?, None);
        Ok(())
    }

    #[test]
    fn stage_move_and_folder_undo_only_identified_items() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let target = root.join("target.txt")?;
        let staged = root.join("staged.txt")?;
        write_file(&target, b"original")?;
        let original_id = id(&target, &backend)?;
        backend.rename(&target, &staged, false)?;
        let stage = JournalRecord::Stage {
            path: target.clone(),
            staged,
            id: original_id,
        };
        assert!(undo(std::slice::from_ref(&stage), &backend).is_empty());
        assert_eq!(fs::read(target.as_path())?, b"original");

        let moved_to = root.join("moved.txt")?;
        let moved_id = id(&target, &backend)?;
        backend.rename(&target, &moved_to, false)?;
        let movement = JournalRecord::Move {
            from: target.clone(),
            to: moved_to,
            id: moved_id,
        };
        assert!(undo(std::slice::from_ref(&movement), &backend).is_empty());
        assert_eq!(backend.file_id(&target)?, Some(moved_id));

        let folder = root.join(".fwin-txn-test")?;
        fs::create_dir(folder.as_path())?;
        let folder_id = id(&folder, &backend)?;
        write_file(&folder.join("owned.tmp")?, b"temporary")?;
        let folder_record = JournalRecord::Folder {
            path: folder.clone(),
            id: folder_id,
        };
        assert!(undo(std::slice::from_ref(&folder_record), &backend).is_empty());
        assert_eq!(backend.file_id(&folder)?, None);
        assert!(undo(std::slice::from_ref(&folder_record), &backend).is_empty());
        Ok(())
    }

    #[test]
    fn keep_and_stage_leave_unexpected_targets_and_report_failures() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;

        let keep_target = root.join("keep-target.txt")?;
        let keep_staged = root.join("keep-staged.txt")?;
        let keep_replacement = root.join("keep-replacement.tmp")?;
        write_file(&keep_target, b"original keep")?;
        let keep_id = id(&keep_target, &backend)?;
        fs::hard_link(keep_target.as_path(), keep_staged.as_path())?;
        write_file(&keep_replacement, b"unexpected keep target")?;
        let keep_replacement_id = id(&keep_replacement, &backend)?;
        backend.rename(&keep_replacement, &keep_target, true)?;
        assert_ne!(keep_id, keep_replacement_id);
        let keep = JournalRecord::Keep {
            path: keep_target.clone(),
            staged: keep_staged.clone(),
            id: keep_id,
        };
        let failures = undo(std::slice::from_ref(&keep), &backend);
        assert_eq!(failures.len(), 1);
        assert_eq!(backend.file_id(&keep_target)?, Some(keep_replacement_id));
        assert_eq!(backend.file_id(&keep_staged)?, Some(keep_id));
        assert_eq!(fs::read(keep_target.as_path())?, b"unexpected keep target");

        let stage_target = root.join("stage-target.txt")?;
        let stage_backup = root.join("stage-backup.txt")?;
        write_file(&stage_target, b"original stage")?;
        let stage_id = id(&stage_target, &backend)?;
        backend.rename(&stage_target, &stage_backup, false)?;
        write_file(&stage_target, b"unexpected stage target")?;
        let stage_replacement_id = id(&stage_target, &backend)?;
        assert_ne!(stage_id, stage_replacement_id);
        let stage = JournalRecord::Stage {
            path: stage_target.clone(),
            staged: stage_backup.clone(),
            id: stage_id,
        };
        let failures = undo(std::slice::from_ref(&stage), &backend);
        assert_eq!(failures.len(), 1);
        assert_eq!(backend.file_id(&stage_target)?, Some(stage_replacement_id));
        assert_eq!(backend.file_id(&stage_backup)?, Some(stage_id));
        assert_eq!(
            fs::read(stage_target.as_path())?,
            b"unexpected stage target"
        );
        assert_eq!(fs::read(stage_backup.as_path())?, b"original stage");
        Ok(())
    }

    #[test]
    fn folder_with_unexpected_identity_is_reported_and_left_alone() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let folder = root.join("staging")?;
        let old_location = root.join("old-staging")?;
        fs::create_dir(folder.as_path())?;
        let folder_id = id(&folder, &backend)?;
        backend.rename(&folder, &old_location, false)?;
        fs::create_dir(folder.as_path())?;
        let replacement_id = id(&folder, &backend)?;
        assert_ne!(folder_id, replacement_id);
        let record = JournalRecord::Folder {
            path: folder.clone(),
            id: folder_id,
        };
        let failures = undo(std::slice::from_ref(&record), &backend);
        assert_eq!(failures.len(), 1);
        assert_eq!(backend.file_id(&folder)?, Some(replacement_id));
        Ok(())
    }

    #[test]
    fn folder_matching_a_later_record_is_not_reported_but_foreign_identity_is()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;

        let folder = root.join("staging")?;
        let old_location = root.join("old-staging")?;
        fs::create_dir(folder.as_path())?;
        let old_id = id(&folder, &backend)?;
        backend.rename(&folder, &old_location, false)?;
        fs::create_dir(folder.as_path())?;
        let current_id = id(&folder, &backend)?;

        let invalid_mkdir = root.join("not-a-directory")?;
        write_file(&invalid_mkdir, b"leave in place")?;
        let invalid_mkdir_id = id(&invalid_mkdir, &backend)?;
        let records = [
            JournalRecord::Folder {
                path: folder.clone(),
                id: old_id,
            },
            JournalRecord::Folder {
                path: folder.clone(),
                id: current_id,
            },
            JournalRecord::Mkdir {
                path: invalid_mkdir.clone(),
                id: invalid_mkdir_id,
            },
        ];
        let failures = undo(&records, &backend);
        assert_eq!(failures.len(), 1);
        assert_eq!(backend.file_id(&folder)?, Some(current_id));
        assert_eq!(fs::read(invalid_mkdir.as_path())?, b"leave in place");

        let foreign_folder = root.join("foreign-staging")?;
        fs::create_dir(foreign_folder.as_path())?;
        let foreign_id = id(&foreign_folder, &backend)?;
        let foreign_records = [
            JournalRecord::Folder {
                path: foreign_folder.clone(),
                id: old_id,
            },
            JournalRecord::Folder {
                path: foreign_folder.clone(),
                id: current_id,
            },
        ];
        let failures = undo(&foreign_records, &backend);
        assert!(!failures.is_empty());
        assert_eq!(backend.file_id(&foreign_folder)?, Some(foreign_id));
        Ok(())
    }

    #[test]
    fn move_with_unexpected_occupant_is_reported_without_overwrite() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let from = root.join("source.txt")?;
        let to = root.join("destination.txt")?;
        let backend = SystemBackend;
        write_file(&to, b"transaction item")?;
        let moved_id = id(&to, &backend)?;
        write_file(&from, b"unrelated item")?;
        let record = JournalRecord::Move {
            from: from.clone(),
            to: to.clone(),
            id: moved_id,
        };
        let failures = undo(std::slice::from_ref(&record), &backend);
        assert_eq!(failures.len(), 1);
        assert_eq!(fs::read(from.as_path())?, b"unrelated item");
        assert_eq!(fs::read(to.as_path())?, b"transaction item");
        Ok(())
    }

    #[test]
    fn keep_does_not_replace_item_when_its_move_undo_failed() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let from = root.join("source.txt")?;
        let target = root.join("target.txt")?;
        let retained = root.join("retained.txt")?;
        write_file(&target, b"original")?;
        let original_id = id(&target, &backend)?;
        fs::hard_link(target.as_path(), retained.as_path())?;
        write_file(&from, b"transaction item")?;
        let moved_id = id(&from, &backend)?;
        backend.rename(&from, &target, true)?;
        write_file(&from, b"unrelated occupant")?;

        let records = [
            JournalRecord::Keep {
                path: target.clone(),
                staged: retained.clone(),
                id: original_id,
            },
            JournalRecord::Create {
                path: from.clone(),
                id: moved_id,
            },
            JournalRecord::Move {
                from: from.clone(),
                to: target.clone(),
                id: moved_id,
            },
        ];
        let failures = undo(&records, &backend);

        assert_eq!(fs::read(from.as_path())?, b"unrelated occupant");
        assert_eq!(fs::read(target.as_path())?, b"transaction item");
        assert_eq!(fs::read(retained.as_path())?, b"original");
        assert_eq!(failures.len(), 2);
        Ok(())
    }

    #[test]
    fn deferred_item_is_untouched_and_staging_folder_survives_earlier_failure()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let folder = root.join(".fwin-txn-preserved")?;
        fs::create_dir(folder.as_path())?;
        let folder_id = id(&folder, &backend)?;
        let deferred = root.join("deferred.txt")?;
        write_file(&deferred, b"keep until commit")?;
        let deferred_id = id(&deferred, &backend)?;
        let missing = root.join("missing.txt")?;
        write_file(&missing, b"unrelated occupant")?;
        let records = [
            JournalRecord::Folder {
                path: folder.clone(),
                id: folder_id,
            },
            JournalRecord::Move {
                from: missing,
                to: deferred.clone(),
                id: deferred_id,
            },
            JournalRecord::Defer {
                path: deferred.clone(),
                id: deferred_id,
            },
        ];
        let failures = undo(&records, &backend);
        assert_eq!(failures.len(), 1);
        assert_eq!(backend.file_id(&folder)?, Some(folder_id));
        assert_eq!(fs::read(deferred.as_path())?, b"keep until commit");
        Ok(())
    }
}
