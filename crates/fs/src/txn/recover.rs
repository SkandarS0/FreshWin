use std::{fs, io};

use fwin_path::AbsPath;

use super::{
    journal::{Journal, JournalRecord},
    undo,
};
use crate::{
    FsError, Op, RecoveryReport, RetryPolicy, RollbackFailure,
    read::EntryKind,
    retry::{self, RetryError},
    scope,
    sys::{backend::Backend, fault::FaultInjector},
};

pub(crate) struct RecoveryOutcome {
    pub(crate) report: RecoveryReport,
    pub(crate) has_blocking_failures: bool,
}

pub(crate) fn recover(
    journal_dir: &AbsPath,
    durable: bool,
    retry_policy: RetryPolicy,
    scope_root: Option<&AbsPath>,
    backend: &impl Backend,
    faults: &FaultInjector,
) -> Result<RecoveryOutcome, FsError> {
    let entries = fs::read_dir(journal_dir.as_path()).map_err(|source| FsError::Io {
        op: Op::Read,
        path: journal_dir.clone(),
        source,
    })?;
    let mut report = RecoveryReport::default();
    let (mut journals, mut has_blocking_failures) = collect_journals(
        entries.map(|entry| entry.map(|entry| entry.path())),
        journal_dir,
        &mut report,
    );
    journals.sort();
    for path in journals {
        has_blocking_failures |= recover_one(
            &path,
            durable,
            retry_policy,
            scope_root,
            backend,
            faults,
            &mut report,
        );
        if backend.crash_requested() || faults.crashed() {
            break;
        }
    }
    Ok(RecoveryOutcome {
        report,
        has_blocking_failures,
    })
}

fn collect_journals(
    entries: impl IntoIterator<Item = io::Result<std::path::PathBuf>>,
    journal_dir: &AbsPath,
    report: &mut RecoveryReport,
) -> (Vec<AbsPath>, bool) {
    let mut journals = Vec::new();
    let mut has_blocking_failures = false;
    for entry in entries {
        let path = match entry {
            Ok(path) => path,
            Err(error) => {
                report.failed.push(RollbackFailure::new(
                    journal_dir,
                    format!("could not enumerate journals: {error}"),
                ));
                has_blocking_failures = true;
                continue;
            }
        };
        if path
            .extension()
            .is_none_or(|extension| extension != "journal")
        {
            continue;
        }
        match AbsPath::new(path) {
            Ok(path) => journals.push(path),
            Err(error) => {
                report.failed.push(RollbackFailure::new(
                    journal_dir,
                    format!("journal path is invalid: {error}"),
                ));
                has_blocking_failures = true;
            }
        }
    }
    (journals, has_blocking_failures)
}

fn recover_one(
    path: &AbsPath,
    durable: bool,
    retry_policy: RetryPolicy,
    scope_root: Option<&AbsPath>,
    backend: &impl Backend,
    faults: &FaultInjector,
    report: &mut RecoveryReport,
) -> bool {
    let (mut journal, records) = match Journal::open_for_recovery(path, durable, faults.clone()) {
        Ok(opened) => opened,
        Err(error) => {
            report.failed.push(RollbackFailure::new(
                path,
                format!(
                    "journal was rejected or could not be opened safely: {error}; run elevated when access is denied, and without elevation if an elevated run found a user-owned journal"
                ),
            ));
            return true;
        }
    };
    let committing = records
        .iter()
        .any(|record| matches!(record, JournalRecord::Committing));
    let done = records
        .iter()
        .any(|record| matches!(record, JournalRecord::Done));
    if let Some(scope_root) = scope_root
        && let Err(error) = scope::validate_journal(scope_root, &records, journal.id())
    {
        report.failed.push(RollbackFailure::new(
            path,
            format!("journal contains a path outside the configured scope: {error}"),
        ));
        return true;
    }
    if done && !committing {
        report.failed.push(RollbackFailure::new(
            path,
            "journal contains DONE without the COMMITTING commit point",
        ));
        return true;
    }
    if committing {
        if durable && let Err(error) = journal.flush() {
            report.failed.push(RollbackFailure::new(
                path,
                format!("could not flush committed journal before recovery: {error}"),
            ));
            return true;
        }
        let failures = roll_forward(&records, backend, retry_policy);
        if !failures.is_empty() {
            report
                .leftovers
                .extend(failures.into_iter().map(|failure| failure.path));
            return false;
        }
        if !done && journal.append(&JournalRecord::Done).is_err() {
            report.leftovers.push(path.clone());
            return false;
        }
        drop(journal);
        if remove_journal_with_retry(path, retry_policy).is_err() {
            report.leftovers.push(path.clone());
            return false;
        }
        report.rolled_forward = report.rolled_forward.saturating_add(1);
    } else {
        let failures = undo::undo_with_retry(&records, backend, retry_policy);
        if !failures.is_empty() {
            report.failed.extend(failures);
            return true;
        }
        drop(journal);
        if let Err(error) = remove_journal_with_retry(path, retry_policy) {
            report.failed.push(RollbackFailure::new(
                path,
                format!("could not remove rolled-back journal: {error}"),
            ));
            return true;
        }
        report.rolled_back = report.rolled_back.saturating_add(1);
    }
    false
}

pub(crate) fn roll_forward<B: Backend + ?Sized>(
    records: &[JournalRecord],
    backend: &B,
    retry_policy: RetryPolicy,
) -> Vec<RollbackFailure> {
    let mut failures = Vec::new();
    'deferred: for record in records {
        if let JournalRecord::Defer { path, id } = record {
            match backend.file_id(path) {
                Ok(Some(found)) if found == *id => match backend.entry_kind(path) {
                    Ok(Some(EntryKind::Dir)) => {
                        if let Err(error) =
                            backend.remove_dir_all_with_retry(path, retry_policy, None)
                        {
                            failures.push(RollbackFailure::new(
                                path,
                                format!(
                                    "could not remove committed directory: {}",
                                    retry::into_io(error)
                                ),
                            ));
                        }
                    }
                    Ok(Some(_)) => {
                        if let Err(error) = backend.remove_file_with_retry(path, retry_policy, None)
                        {
                            failures.push(RollbackFailure::new(
                                path,
                                format!(
                                    "could not remove committed item: {}",
                                    retry::into_io(error)
                                ),
                            ));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => failures.push(RollbackFailure::new(
                        path,
                        format!("could not inspect committed item: {error}"),
                    )),
                },
                Ok(Some(_)) => failures.push(RollbackFailure::new(
                    path,
                    "committed item identity changed; it was left alone",
                )),
                Ok(None) => {}
                Err(error) => failures.push(RollbackFailure::new(
                    path,
                    format!("could not inspect committed item identity: {error}"),
                )),
            }
        }
        if backend.crash_requested() {
            break 'deferred;
        }
    }
    'folders: for (index, record) in records.iter().enumerate() {
        if let JournalRecord::Folder { path, id } = record {
            if records[index + 1..].iter().any(|later| {
                matches!(later, JournalRecord::Folder { path: later_path, .. } if later_path == path)
            }) {
                continue;
            }
            match backend.file_id(path) {
                Ok(Some(found)) if found == *id => match backend.entry_kind(path) {
                    Ok(Some(EntryKind::Dir)) => {
                        if let Err(error) =
                            backend.remove_dir_all_with_retry(path, retry_policy, None)
                        {
                            failures.push(RollbackFailure::new(
                                path,
                                format!(
                                    "could not remove committed staging folder: {}",
                                    retry::into_io(error)
                                ),
                            ));
                        }
                    }
                    Ok(_) => failures.push(RollbackFailure::new(
                        path,
                        "staging folder identity no longer names a directory",
                    )),
                    Err(error) => failures.push(RollbackFailure::new(
                        path,
                        format!("could not inspect staging folder: {error}"),
                    )),
                },
                Ok(Some(_)) => failures.push(RollbackFailure::new(
                    path,
                    "staging folder identity changed; it was left alone",
                )),
                Ok(None) => {}
                Err(error) => failures.push(RollbackFailure::new(
                    path,
                    format!("could not inspect staging folder identity: {error}"),
                )),
            }
        }
        if backend.crash_requested() {
            break 'folders;
        }
    }
    failures
}

pub(crate) fn remove_journal_with_retry(
    path: &AbsPath,
    retry_policy: RetryPolicy,
) -> io::Result<()> {
    match retry::run(retry_policy, None, false, || {
        fs::remove_file(path.as_path())
    }) {
        Ok(()) => Ok(()),
        Err(RetryError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(RetryError::Io(error)) => Err(error),
        Err(RetryError::Cancelled) => Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "journal removal retry cancelled",
        )),
    }
}

pub(crate) fn ensure_directory(path: &AbsPath) -> Result<Vec<AbsPath>, FsError> {
    let mut ancestors = path.ancestors().collect::<Vec<_>>();
    ancestors.reverse();
    let mut created = Vec::new();
    for directory in ancestors {
        match fs::metadata(directory.as_path()) {
            Ok(metadata) if metadata.is_dir() => continue,
            Ok(_) => {
                cleanup_directories(&created);
                return Err(FsError::NotADirectory(directory));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                cleanup_directories(&created);
                return Err(FsError::Io {
                    op: Op::Stat,
                    path: directory,
                    source,
                });
            }
        }
        match fs::create_dir(directory.as_path()) {
            Ok(()) => created.push(directory),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                match fs::metadata(directory.as_path()) {
                    Ok(metadata) if metadata.is_dir() => {}
                    Ok(_) => {
                        cleanup_directories(&created);
                        return Err(FsError::NotADirectory(directory));
                    }
                    Err(source) => {
                        cleanup_directories(&created);
                        return Err(FsError::Io {
                            op: Op::Stat,
                            path: directory,
                            source,
                        });
                    }
                }
            }
            Err(source) => {
                cleanup_directories(&created);
                return Err(FsError::Io {
                    op: Op::Create,
                    path: directory,
                    source,
                });
            }
        }
    }
    Ok(created)
}

pub(crate) fn cleanup_directories(directories: &[AbsPath]) {
    for directory in directories.iter().rev() {
        let _ = fs::remove_dir(directory.as_path());
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, io};

    use fwin_path::AbsPath;

    use super::collect_journals;
    use crate::RecoveryReport;

    #[test]
    fn enumeration_and_invalid_journal_paths_block_begin() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = AbsPath::new(temp.path())?;

        let mut report = RecoveryReport::default();
        let (journals, blocked) = collect_journals(
            [Err(io::Error::other("enumeration failed"))],
            &journal_dir,
            &mut report,
        );
        assert!(journals.is_empty());
        assert!(blocked);
        assert_eq!(report.failed.len(), 1);

        let mut report = RecoveryReport::default();
        let invalid_path = temp.path().join("invalid?.journal");
        let (journals, blocked) = collect_journals([Ok(invalid_path)], &journal_dir, &mut report);
        assert!(journals.is_empty());
        assert!(blocked);
        assert_eq!(report.failed.len(), 1);
        Ok(())
    }
}
