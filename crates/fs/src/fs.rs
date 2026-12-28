use std::{
    cell::{Cell, RefCell},
    error::Error,
    fmt,
    path::Path,
};

use fwin_path::AbsPath;

use crate::{
    CancelToken, CopyOptions, Event, FsError, Observer, RetryPolicy, RollbackFailure, SkipReason,
    Skipped,
    dry_run::DryRun,
    read::{self, EntryKind},
    scope,
    sys::{backend::Backend, fault::FaultInjector},
    txn::{
        journal::{Journal, JournalRecord},
        lock::{self, Lock},
        operations::Operations,
        recover,
    },
};

#[cfg(not(feature = "test-hooks"))]
use crate::sys::backend::SystemBackend;
#[cfg(feature = "test-hooks")]
use crate::sys::fault::FaultBackend;

#[cfg(feature = "test-hooks")]
type FsBackend = FaultBackend;
#[cfg(not(feature = "test-hooks"))]
type FsBackend = SystemBackend;

/// How journal and new-file data are flushed to storage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Durability {
    /// Flush journal and new-file contents; power-loss recovery remains best effort.
    #[default]
    Durable,
    /// Skip flushes; errors and process crashes are handled, but power loss is not.
    Fast,
}

/// Policy for a destination that already exists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Existing {
    /// Return an error if the destination exists.
    #[default]
    Fail,
    /// Leave the destination unchanged.
    Skip,
    /// Preserve the destination for rollback, then replace it.
    Replace,
}

/// Result of a write or rename operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Written {
    /// A new destination was created.
    Created,
    /// An existing destination was replaced.
    Replaced,
    /// The existing destination was left unchanged.
    Skipped,
}

/// A change completed by a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Change {
    /// A directory was created.
    CreateDir(AbsPath),
    /// A file was written.
    Write(AbsPath),
    /// A file was copied.
    Copy {
        /// Source file path.
        from: AbsPath,
        /// Destination file path.
        to: AbsPath,
    },
    /// An item was renamed.
    Rename {
        /// Original item path.
        from: AbsPath,
        /// Destination item path.
        to: AbsPath,
    },
    /// An item was staged for removal.
    Remove(AbsPath),
}

impl fmt::Display for Change {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateDir(path) => write!(formatter, "create directory {path}"),
            Self::Write(path) => write!(formatter, "write {path}"),
            Self::Copy { from, to } => write!(formatter, "copy {from} to {to}"),
            Self::Rename { from, to } => write!(formatter, "rename {from} to {to}"),
            Self::Remove(path) => write!(formatter, "remove {path}"),
        }
    }
}

/// Summary of a completed transaction.
#[derive(Debug, Default)]
pub struct Report {
    /// Whether this report came from a dry run.
    pub dry_run: bool,
    /// Changes performed by the transaction.
    pub changes: Vec<Change>,
    /// Number of bytes written.
    pub bytes: u64,
    /// Items skipped by the transaction.
    pub skipped: Vec<Skipped>,
    /// Paths that could not be removed during commit cleanup.
    pub leftovers: Vec<AbsPath>,
}

/// Summary of journals processed by recovery.
#[derive(Debug, Default)]
pub struct RecoveryReport {
    /// Number of journals successfully rolled back.
    pub rolled_back: u32,
    /// Number of journals successfully rolled forward.
    pub rolled_forward: u32,
    /// Journals or items recovery could not safely process.
    pub failed: Vec<RollbackFailure>,
    /// Paths left for a later retry after committed cleanup.
    pub leftovers: Vec<AbsPath>,
}

/// A filesystem configured to use a journal directory.
#[derive(Clone)]
pub struct Fs {
    journal_dir: AbsPath,
    durability: Durability,
    backend: FsBackend,
    faults: FaultInjector,
    scope: Option<AbsPath>,
    dry_run: bool,
    cancel_token: CancelToken,
    retry_policy: RetryPolicy,
    observer: Option<std::sync::Arc<dyn Observer>>,
}

impl fmt::Debug for Fs {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Fs")
            .field("journal_dir", &self.journal_dir)
            .field("durability", &self.durability)
            .field("scope", &self.scope)
            .field("dry_run", &self.dry_run)
            .field("retry_policy", &self.retry_policy)
            .finish_non_exhaustive()
    }
}

impl Fs {
    /// Creates a filesystem handle without creating or changing any files.
    ///
    /// # Errors
    ///
    /// Returns [`FsError`] if the journal directory path is invalid.
    pub fn new(journal_dir: impl AsRef<Path>) -> Result<Self, FsError> {
        Ok(Self {
            journal_dir: AbsPath::new(journal_dir)?,
            durability: Durability::default(),
            backend: FsBackend::default(),
            faults: FaultInjector::default(),
            scope: None,
            dry_run: false,
            cancel_token: CancelToken::default(),
            retry_policy: RetryPolicy::default(),
            observer: None,
        })
    }

    /// Configures deterministic backend and journal failures for tests.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn with_faults(mut self, faults: Vec<crate::test_hooks::Fault>) -> Self {
        self.backend = FaultBackend::with_faults(faults);
        self.faults = self.backend.faults.clone();
        self
    }

    /// Sets the durability policy for transactions created by this handle.
    pub fn durability(mut self, durability: Durability) -> Self {
        self.durability = durability;
        self
    }

    /// Restricts mutations and transaction reads to a directory tree.
    pub fn scoped(mut self, root: impl AsRef<Path>) -> Result<Self, FsError> {
        let root = scope::new_root(root)?;
        if let Some(existing) = &self.scope {
            scope::check(existing, &root, true)?;
        }
        self.scope = Some(root);
        Ok(self)
    }

    /// Enables or disables the in-memory dry-run overlay.
    pub fn dry_run(mut self, on: bool) -> Self {
        self.dry_run = on;
        self
    }

    /// Sets the cancellation token shared by transactions from this handle.
    pub fn cancel_token(mut self, token: CancelToken) -> Self {
        self.cancel_token = token;
        self
    }

    /// Sets the retry policy for transient copy, rename, and removal failures.
    pub fn retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry_policy = policy;
        self
    }

    /// Sets the observer that receives transaction events.
    pub fn on_event(mut self, observer: impl Observer + 'static) -> Self {
        self.observer = Some(std::sync::Arc::new(observer));
        self
    }

    /// Begins a transaction, recovering earlier journals first.
    ///
    /// # Errors
    ///
    /// Returns [`FsError`] if the journal directory, lock, journal, or recovery cannot be used.
    pub fn begin(&self) -> Result<Transaction<'_>, FsError> {
        if self.cancel_token.is_cancelled() {
            return Err(FsError::Cancelled);
        }
        if self.dry_run {
            return Ok(Transaction {
                state: RefCell::new(TransactionState::Preview(DryRun::new(self.scope.clone()))),
                lock: RefCell::new(None),
                backend: &self.backend,
                created_dirs: RefCell::new(Vec::new()),
                changes: RefCell::new(Vec::new()),
                bytes: Cell::new(0),
                rollback_failure: RefCell::new(None),
                faults: self.faults.clone(),
                scope: self.scope.clone(),
                cancel_token: self.cancel_token.clone(),
                retry_policy: self.retry_policy,
                observer: self.observer.clone(),
                skipped: RefCell::new(Vec::new()),
            });
        }
        let mut created_dirs = recover::ensure_directory(&self.journal_dir)?;
        let lock = match Lock::acquire(&self.journal_dir) {
            Ok(lock) => lock,
            Err(error) if error.is_not_found() => {
                match recover::ensure_directory(&self.journal_dir) {
                    Ok(directories) => created_dirs.extend(directories),
                    Err(directory_error) => {
                        recover::cleanup_directories(&created_dirs);
                        return Err(directory_error);
                    }
                }
                match Lock::acquire(&self.journal_dir) {
                    Ok(lock) => lock,
                    Err(error) => {
                        recover::cleanup_directories(&created_dirs);
                        return Err(error);
                    }
                }
            }
            Err(error) => {
                recover::cleanup_directories(&created_dirs);
                return Err(error);
            }
        };
        let recovery = match recover::recover(
            &self.journal_dir,
            self.durability == Durability::Durable,
            self.retry_policy,
            self.scope.as_ref(),
            &self.backend,
            &self.faults,
        ) {
            Ok(report) => report,
            Err(error) => {
                if self.faults.crashed() {
                    drop(lock);
                    return Err(FsError::InjectedCrash);
                }
                release_failed_begin(lock, &created_dirs);
                return Err(error);
            }
        };
        if self.faults.crashed() {
            drop(lock);
            return Err(FsError::InjectedCrash);
        }
        if recovery.has_blocking_failures {
            release_failed_begin(lock, &created_dirs);
            return Err(FsError::RecoveryRequired {
                failures: recovery.report.failed,
            });
        }
        let journal = match Journal::create(
            &self.journal_dir,
            self.durability == Durability::Durable,
            self.faults.clone(),
        ) {
            Ok(journal) => journal,
            Err(error) => {
                release_failed_begin(lock, &created_dirs);
                return Err(error);
            }
        };
        Ok(Transaction {
            state: RefCell::new(TransactionState::Real(Operations::new_with_policy(
                journal,
                &self.backend,
                self.retry_policy,
                self.cancel_token.clone(),
                self.observer.clone(),
            ))),
            lock: RefCell::new(Some(lock)),
            backend: &self.backend,
            created_dirs: RefCell::new(created_dirs),
            changes: RefCell::new(Vec::new()),
            bytes: Cell::new(0),
            rollback_failure: RefCell::new(None),
            faults: self.faults.clone(),
            scope: self.scope.clone(),
            cancel_token: self.cancel_token.clone(),
            retry_policy: self.retry_policy,
            observer: self.observer.clone(),
            skipped: RefCell::new(Vec::new()),
        })
    }

    /// Recovers unfinished journals while holding the journal-directory lock.
    ///
    /// # Errors
    ///
    /// Returns [`FsError`] if the journal directory or lock cannot be used.
    pub fn recover(&self) -> Result<RecoveryReport, FsError> {
        if self.cancel_token.is_cancelled() {
            return Err(FsError::Cancelled);
        }
        if self.dry_run {
            return Ok(RecoveryReport::default());
        }
        recover::ensure_directory(&self.journal_dir)?;
        let _lock = Lock::acquire(&self.journal_dir)?;
        recover::recover(
            &self.journal_dir,
            self.durability == Durability::Durable,
            self.retry_policy,
            self.scope.as_ref(),
            &self.backend,
            &self.faults,
        )
        .map(|outcome| outcome.report)
    }

    /// Runs work in a transaction and commits it when the closure succeeds.
    pub fn transaction<T, E: From<FsError>>(
        &self,
        work: impl FnOnce(&mut Transaction<'_>) -> Result<T, E>,
    ) -> Result<T, TransactionError<E>> {
        let mut transaction = self.begin().map_err(|error| TransactionError {
            error: E::from(error),
            rollback: None,
        })?;
        match work(&mut transaction) {
            Ok(value) => transaction
                .commit()
                .map(|_| value)
                .map_err(|error| TransactionError {
                    error: E::from(error),
                    rollback: None,
                }),
            Err(error) => {
                let rollback = if transaction.is_active() {
                    transaction.rollback().err()
                } else {
                    transaction.rollback_failure_error()
                };
                Err(TransactionError { error, rollback })
            }
        }
    }
}

/// A filesystem transaction that rolls back when dropped before it ends.
pub struct Transaction<'a> {
    state: RefCell<TransactionState<'a>>,
    lock: RefCell<Option<Lock>>,
    backend: &'a dyn Backend,
    created_dirs: RefCell<Vec<AbsPath>>,
    changes: RefCell<Vec<Change>>,
    bytes: Cell<u64>,
    rollback_failure: RefCell<Option<(AbsPath, Vec<RollbackFailure>)>>,
    faults: FaultInjector,
    scope: Option<AbsPath>,
    cancel_token: CancelToken,
    retry_policy: RetryPolicy,
    observer: Option<std::sync::Arc<dyn Observer>>,
    skipped: RefCell<Vec<Skipped>>,
}

enum TransactionState<'a> {
    Real(Operations<'a>),
    Preview(DryRun),
    Done,
}

impl TransactionState<'_> {
    fn create_dir(&mut self, path: &AbsPath, must_be_new: bool) -> Result<bool, FsError> {
        match self {
            Self::Real(operations) => {
                if must_be_new {
                    operations.create_dir_new(path).map(|()| true)
                } else {
                    operations.create_dir(path)
                }
            }
            Self::Preview(dry_run) => dry_run.create_dir(path, must_be_new),
            Self::Done => Err(FsError::Aborted),
        }
    }

    fn write(
        &mut self,
        path: &AbsPath,
        contents: &[u8],
        existing: Existing,
    ) -> Result<Written, FsError> {
        match self {
            Self::Real(operations) => operations.write(path, contents, existing),
            Self::Preview(dry_run) => dry_run.write(path, contents, existing),
            Self::Done => Err(FsError::Aborted),
        }
    }

    fn copy_file(
        &mut self,
        from: &AbsPath,
        to: &AbsPath,
        options: &CopyOptions,
        backend: &dyn Backend,
    ) -> Result<(Written, u64), FsError> {
        match self {
            Self::Real(operations) => operations.copy_file(from, to, options),
            Self::Preview(dry_run) => dry_run.copy_file(from, to, options, backend),
            Self::Done => Err(FsError::Aborted),
        }
    }

    fn rename(
        &mut self,
        from: &AbsPath,
        to: &AbsPath,
        existing: Existing,
        backend: &dyn Backend,
    ) -> Result<(Written, u64), FsError> {
        match self {
            Self::Real(operations) => operations.rename(from, to, existing),
            Self::Preview(dry_run) => dry_run.rename(from, to, existing, backend),
            Self::Done => Err(FsError::Aborted),
        }
    }

    fn remove(&mut self, path: &AbsPath, tree: bool) -> Result<bool, FsError> {
        match self {
            Self::Real(operations) => {
                if tree {
                    operations.remove_tree(path)
                } else {
                    operations.remove_file(path)
                }
            }
            Self::Preview(dry_run) => dry_run.remove(path, tree),
            Self::Done => Err(FsError::Aborted),
        }
    }
}

impl Transaction<'_> {
    /// Reads a file as UTF-8 text.
    pub fn read_to_string(&self, path: impl AsRef<Path>) -> Result<String, FsError> {
        self.check_start()?;
        let path = AbsPath::new(path).map_err(FsError::Path)?;
        self.check_path(&path, true)?;
        match &*self.state.borrow() {
            TransactionState::Preview(dry_run) => dry_run.read_to_string(&path),
            TransactionState::Real(_) => read::read_to_string(path.as_path()),
            TransactionState::Done => Err(FsError::Aborted),
        }
    }

    /// Returns the kind of a path without following its final link.
    pub fn entry_kind(&self, path: impl AsRef<Path>) -> Result<Option<EntryKind>, FsError> {
        self.check_start()?;
        let path = AbsPath::new(path).map_err(FsError::Path)?;
        self.check_path(&path, false)?;
        match &*self.state.borrow() {
            TransactionState::Preview(dry_run) => dry_run.entry_kind(&path),
            TransactionState::Real(_) => read::entry_kind(path.as_path()),
            TransactionState::Done => Err(FsError::Aborted),
        }
    }

    /// Creates a directory and any missing parents; returns false if it existed.
    pub fn create_dir(&mut self, path: impl AsRef<Path>) -> Result<bool, FsError> {
        self.mutate(|transaction| {
            let path = AbsPath::new(path).map_err(FsError::Path)?;
            transaction.check_path(&path, true)?;
            let created = transaction.state.get_mut().create_dir(&path, false)?;
            Ok((created, created.then_some(Change::CreateDir(path))))
        })
    }

    /// Creates a new directory and any missing parents; errors if it exists.
    pub fn create_dir_new(&mut self, path: impl AsRef<Path>) -> Result<(), FsError> {
        self.mutate(|transaction| {
            let path = AbsPath::new(path).map_err(FsError::Path)?;
            transaction.check_path(&path, true)?;
            transaction.state.get_mut().create_dir(&path, true)?;
            Ok(((), Some(Change::CreateDir(path))))
        })
    }

    /// Writes file contents using the requested existing-target policy.
    pub fn write(
        &mut self,
        path: impl AsRef<Path>,
        contents: impl AsRef<[u8]>,
        existing: Existing,
    ) -> Result<Written, FsError> {
        let contents = contents.as_ref();
        self.mutate(|transaction| {
            let path = AbsPath::new(path).map_err(FsError::Path)?;
            transaction.check_path(&path, false)?;
            let written = transaction
                .state
                .get_mut()
                .write(&path, contents, existing)?;
            if written == Written::Skipped {
                transaction.add_skipped(Skipped {
                    path: path.clone(),
                    reason: SkipReason::Existing,
                });
            }
            let change = (written != Written::Skipped).then(|| {
                transaction.bytes.set(
                    transaction
                        .bytes
                        .get()
                        .saturating_add(contents.len() as u64),
                );
                Change::Write(path)
            });
            Ok((written, change))
        })
    }

    /// Copies a file through a transaction, applying metadata and verification options.
    pub fn copy_file(
        &mut self,
        from: impl AsRef<Path>,
        to: impl AsRef<Path>,
        options: &CopyOptions,
    ) -> Result<Written, FsError> {
        self.mutate(|transaction| {
            let from = AbsPath::new(from).map_err(FsError::Path)?;
            let to = AbsPath::new(to).map_err(FsError::Path)?;
            transaction.check_path(&from, true)?;
            transaction.check_path(&to, false)?;
            if transaction.is_scope_root(&to, false)? {
                return Err(FsError::Invalid {
                    path: to,
                    reason: "the scope root cannot be replaced".to_owned(),
                });
            }
            let (written, bytes) =
                transaction
                    .state
                    .get_mut()
                    .copy_file(&from, &to, options, transaction.backend)?;
            if written == Written::Skipped {
                transaction.add_skipped(Skipped {
                    path: to.clone(),
                    reason: SkipReason::Existing,
                });
            }
            if written != Written::Skipped {
                transaction
                    .bytes
                    .set(transaction.bytes.get().saturating_add(bytes));
            }
            let change = (written != Written::Skipped).then_some(Change::Copy { from, to });
            Ok((written, change))
        })
    }

    /// Renames an item using the requested existing-target policy.
    pub fn rename(
        &mut self,
        from: impl AsRef<Path>,
        to: impl AsRef<Path>,
        existing: Existing,
    ) -> Result<Written, FsError> {
        self.mutate(|transaction| {
            let from = AbsPath::new(from).map_err(FsError::Path)?;
            let to = AbsPath::new(to).map_err(FsError::Path)?;
            transaction.check_path(&from, false)?;
            transaction.check_path(&to, false)?;
            if transaction.is_scope_root(&from, false)? || transaction.is_scope_root(&to, false)? {
                return Err(FsError::Invalid {
                    path: from,
                    reason: "the scope root cannot be renamed".to_owned(),
                });
            }
            let (written, bytes) =
                transaction
                    .state
                    .get_mut()
                    .rename(&from, &to, existing, transaction.backend)?;
            if written == Written::Skipped {
                transaction.add_skipped(Skipped {
                    path: to.clone(),
                    reason: SkipReason::Existing,
                });
            } else {
                transaction
                    .bytes
                    .set(transaction.bytes.get().saturating_add(bytes));
            }
            let change = (written != Written::Skipped).then_some(Change::Rename { from, to });
            Ok((written, change))
        })
    }

    /// Stages a file or link for removal; returns false if it was missing.
    pub fn remove_file(&mut self, path: impl AsRef<Path>) -> Result<bool, FsError> {
        self.remove(path, false)
    }

    /// Stages a file, link, or directory tree for removal; returns false if missing.
    pub fn remove_tree(&mut self, path: impl AsRef<Path>) -> Result<bool, FsError> {
        self.remove(path, true)
    }

    fn remove(&mut self, path: impl AsRef<Path>, tree: bool) -> Result<bool, FsError> {
        self.mutate(|transaction| {
            let path = AbsPath::new(path).map_err(FsError::Path)?;
            transaction.check_path(&path, false)?;
            if transaction.is_scope_root(&path, false)? {
                return Err(FsError::Invalid {
                    path,
                    reason: "the scope root cannot be removed".to_owned(),
                });
            }
            let removed = transaction.state.get_mut().remove(&path, tree)?;
            Ok((removed, removed.then_some(Change::Remove(path))))
        })
    }

    fn mutate<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<(T, Option<Change>), FsError>,
    ) -> Result<T, FsError> {
        self.check_start()?;
        match work(self) {
            Ok((value, change)) => {
                if let Some(change) = change {
                    self.changes.borrow_mut().push(change);
                }
                Ok(value)
            }
            Err(error) => Err(self.abort_with(error)),
        }
    }

    fn add_skipped(&self, skipped: Skipped) {
        self.skipped.borrow_mut().push(skipped.clone());
        if let Some(observer) = &self.observer {
            observer.on_event(&Event::Skipped(&skipped));
        }
    }

    fn emit(&self, event: &Event<'_>) {
        if let Some(observer) = &self.observer {
            observer.on_event(event);
        }
    }

    /// Commits the transaction and returns its report.
    pub fn commit(mut self) -> Result<Report, FsError> {
        self.check_start()?;
        let mut operations = match std::mem::replace(self.state.get_mut(), TransactionState::Done) {
            TransactionState::Preview(_) => {
                return Ok(Report {
                    dry_run: true,
                    changes: std::mem::take(&mut *self.changes.borrow_mut()),
                    bytes: self.bytes.get(),
                    skipped: std::mem::take(&mut *self.skipped.borrow_mut()),
                    ..Report::default()
                });
            }
            TransactionState::Real(operations) => operations,
            TransactionState::Done => return Err(FsError::Aborted),
        };
        let journal_path = operations.journal_path().clone();
        if let Err(cause) = operations.append_control(JournalRecord::Committing) {
            let path = operations.close();
            self.release_lock(false);
            return Err(FsError::CommitUncertain {
                cause: Box::new(cause),
                journal: path,
            });
        }
        let records = operations.records().to_vec();
        let failures = recover::roll_forward(&records, self.backend, self.retry_policy);
        if self.faults.crashed() {
            let _ = operations.close();
            self.release_lock(false);
            return Err(FsError::InjectedCrash);
        }
        let mut report = Report {
            changes: std::mem::take(&mut *self.changes.borrow_mut()),
            bytes: self.bytes.get(),
            skipped: std::mem::take(&mut *self.skipped.borrow_mut()),
            ..Report::default()
        };
        report
            .leftovers
            .extend(failures.into_iter().map(|failure| failure.path));
        if operations.append_control(JournalRecord::Done).is_err() {
            report.leftovers.push(journal_path);
        }
        let path = operations.close();
        if report.leftovers.is_empty()
            && recover::remove_journal_with_retry(&path, self.retry_policy).is_err()
        {
            report.leftovers.push(path);
        }
        self.release_lock(false);
        Ok(report)
    }

    /// Rolls back the transaction.
    pub fn rollback(self) -> Result<(), FsError> {
        self.rollback_active(None)
    }

    fn is_active(&self) -> bool {
        !matches!(*self.state.borrow(), TransactionState::Done)
    }

    fn check_start(&self) -> Result<(), FsError> {
        if !self.is_active() {
            return Err(FsError::Aborted);
        }
        if self.cancel_token.is_cancelled() {
            return Err(self.abort_with(FsError::Cancelled));
        }
        Ok(())
    }

    fn check_path(&self, path: &AbsPath, follow_final: bool) -> Result<(), FsError> {
        if let Some(scope) = &self.scope {
            scope::check(scope, path, follow_final)?;
        }
        Ok(())
    }

    fn is_scope_root(&self, path: &AbsPath, follow_final: bool) -> Result<bool, FsError> {
        match &self.scope {
            Some(scope) => scope::is_root(scope, path, follow_final),
            None => Ok(false),
        }
    }

    fn abort_with(&self, cause: FsError) -> FsError {
        if self.faults.crashed() {
            self.abandon_after_crash();
            return FsError::InjectedCrash;
        }
        match self.rollback_active(Some(cause)) {
            Err(error) => error,
            Ok(()) => FsError::Aborted,
        }
    }

    fn rollback_active(&self, cause: Option<FsError>) -> Result<(), FsError> {
        let state = std::mem::replace(&mut *self.state.borrow_mut(), TransactionState::Done);
        let operations = match state {
            TransactionState::Real(operations) => operations,
            TransactionState::Preview(_) => {
                self.emit(&Event::RollingBack);
                self.emit(&Event::RolledBack { failed: 0 });
                return cause.map_or(Ok(()), Err);
            }
            TransactionState::Done => return Err(FsError::Aborted),
        };
        let journal = operations.journal_path().clone();
        self.emit(&Event::RollingBack);
        let mut failures = operations.undo();
        if self.faults.crashed() {
            let _ = operations.close();
            self.release_lock(false);
            return Err(FsError::InjectedCrash);
        }
        let closed_path = operations.close();
        if failures.is_empty()
            && let Err(error) = recover::remove_journal_with_retry(&closed_path, self.retry_policy)
        {
            failures.push(RollbackFailure::new(
                &closed_path,
                format!("could not remove rolled-back journal: {error}"),
            ));
        }
        self.emit(&Event::RolledBack {
            failed: failures.len(),
        });
        self.release_lock(true);
        if failures.is_empty() {
            return match cause {
                Some(cause) => Err(cause),
                None => Ok(()),
            };
        }
        *self.rollback_failure.borrow_mut() = Some((journal.clone(), failures.clone()));
        let cause = cause.unwrap_or_else(|| FsError::RecoveryRequired {
            failures: failures.clone(),
        });
        Err(FsError::RollbackFailed {
            cause: Box::new(cause),
            failures,
            journal,
        })
    }

    fn rollback_failure_error(&self) -> Option<FsError> {
        self.rollback_failure
            .borrow()
            .as_ref()
            .map(|(journal, failures)| FsError::RollbackFailed {
                cause: Box::new(FsError::RecoveryRequired {
                    failures: failures.clone(),
                }),
                failures: failures.clone(),
                journal: journal.clone(),
            })
    }

    fn abandon_after_crash(&self) {
        let _ = std::mem::replace(&mut *self.state.borrow_mut(), TransactionState::Done);
        self.release_lock(false);
    }

    fn release_lock(&self, rollback: bool) {
        let lock = self.lock.borrow_mut().take();
        if rollback {
            if let Some(lock) = lock {
                let path = lock.path().clone();
                drop(lock);
                lock::remove_lock(&path);
            }
            recover::cleanup_directories(&self.created_dirs.borrow());
        }
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if self.is_active() {
            let _ = self.rollback_active(None);
        }
    }
}

/// A closure or commit error and, when present, the error from rolling back.
#[derive(Debug)]
pub struct TransactionError<E> {
    /// The error returned by the closure or commit.
    pub error: E,
    /// The error encountered while rolling back.
    pub rollback: Option<FsError>,
}

impl<E: fmt::Display> fmt::Display for TransactionError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.error)?;
        if let Some(rollback) = &self.rollback {
            write!(formatter, "; rollback also failed: {rollback}")?;
        }
        Ok(())
    }
}

impl<E: Error + 'static> Error for TransactionError<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.error)
    }
}

fn release_failed_begin(lock: Lock, created_dirs: &[AbsPath]) {
    let path = lock.path().clone();
    drop(lock);
    lock::remove_lock(&path);
    recover::cleanup_directories(created_dirs);
}

#[cfg(test)]
mod tests {
    use std::{error::Error, fs, path::Path};

    #[cfg(feature = "test-hooks")]
    use super::RetryPolicy;
    use super::{Durability, Existing, Fs, Written};
    #[cfg(feature = "test-hooks")]
    use crate::test_hooks::{Fault, FaultAction, FaultOperation, FaultStage};
    use crate::{
        CancelToken, CopyOptions, FsError, Preserve, Verify,
        sys::backend::SystemBackend,
        txn::{
            journal::{Journal, JournalRecord},
            operations::Operations,
        },
    };
    #[cfg(feature = "test-hooks")]
    use std::{thread, time::Duration};

    fn fs_handle(root: &Path) -> Result<Fs, FsError> {
        Fs::new(root.join("journals"))
    }

    #[derive(Clone, Copy)]
    enum DestinationOperation {
        Write,
        Copy,
        Rename,
    }

    fn copy_options(existing: Existing) -> CopyOptions {
        CopyOptions {
            existing,
            preserve: Preserve::default(),
            verify: Verify::None,
        }
    }

    fn assert_no_staging_items(path: &Path) -> Result<(), Box<dyn Error>> {
        for entry in fs::read_dir(path)? {
            let name = entry?.file_name();
            assert!(!name.to_string_lossy().starts_with(".fwin-"));
        }
        Ok(())
    }

    fn scoped_outside_link_destination(
        operation: DestinationOperation,
    ) -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let scope_root = temp.path().join("scope");
        let outside = temp.path().join("outside");
        fs::create_dir(&scope_root)?;
        fs::create_dir(&outside)?;
        let target = scope_root.join("target.txt");
        let source = scope_root.join("source.txt");
        let link = outside.join("link.txt");
        fs::write(&target, b"original target")?;
        fs::write(&source, b"source contents")?;
        if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
            eprintln!("skipping scoped destination symlink test: {error}");
            return Ok(());
        }

        let handle = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .scoped(&scope_root)?;
        let mut transaction = handle.begin()?;
        let result = match operation {
            DestinationOperation::Write => transaction
                .write(&link, b"replacement", Existing::Replace)
                .map(|_| ()),
            DestinationOperation::Copy => transaction
                .copy_file(&source, &link, &copy_options(Existing::Replace))
                .map(|_| ()),
            DestinationOperation::Rename => transaction
                .rename(&source, &link, Existing::Replace)
                .map(|_| ()),
        };

        assert!(matches!(result, Err(FsError::OutsideScope { .. })));
        assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
        assert_eq!(fs::read(&link)?, b"original target");
        assert_eq!(fs::read(&target)?, b"original target");
        assert_no_staging_items(&outside)?;
        Ok(())
    }

    fn scoped_inside_link_destination_replacement(
        operation: DestinationOperation,
    ) -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let scope_root = temp.path().join("scope");
        let outside = temp.path().join("outside");
        fs::create_dir(&scope_root)?;
        fs::create_dir(&outside)?;
        let target = outside.join("target.txt");
        let source = scope_root.join("source.txt");
        let link = scope_root.join("link.txt");
        fs::write(&target, b"outside original")?;
        fs::write(&source, b"replacement")?;
        if let Err(error) = std::os::windows::fs::symlink_file(&target, &link) {
            eprintln!("skipping scoped destination symlink test: {error}");
            return Ok(());
        }

        let handle = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .scoped(&scope_root)?;
        let mut transaction = handle.begin()?;
        let written = match operation {
            DestinationOperation::Write => {
                transaction.write(&link, b"replacement", Existing::Replace)?
            }
            DestinationOperation::Copy => {
                transaction.copy_file(&source, &link, &copy_options(Existing::Replace))?
            }
            DestinationOperation::Rename => {
                transaction.rename(&source, &link, Existing::Replace)?
            }
        };
        assert_eq!(written, Written::Replaced);
        transaction.commit()?;

        assert!(!fs::symlink_metadata(&link)?.file_type().is_symlink());
        assert_eq!(fs::read(&link)?, b"replacement");
        assert_eq!(fs::read(&target)?, b"outside original");
        Ok(())
    }

    #[test]
    fn commit_removes_staged_data_and_returns_report() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let handle = fs_handle(temp.path())?;
        let target = temp.path().join("created.txt");
        let mut transaction = handle.begin()?;
        assert_eq!(
            transaction.write(&target, b"committed", Existing::Fail)?,
            Written::Created
        );
        let report = transaction.commit()?;
        assert_eq!(fs::read(&target)?, b"committed");
        assert_eq!(report.bytes, 9);
        assert!(report.leftovers.is_empty());
        Ok(())
    }

    #[test]
    fn repeated_staging_folder_incarnations_commit_cleanly() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let handle = fs_handle(temp.path())?;
        let first = temp.path().join("first.txt");
        let second = temp.path().join("second.txt");
        let mut transaction = handle.begin()?;
        transaction.write(&first, b"one", Existing::Fail)?;
        transaction.write(&second, b"two", Existing::Fail)?;
        let report = transaction.commit()?;
        assert!(report.leftovers.is_empty());
        assert_eq!(fs::read(first)?, b"one");
        assert_eq!(fs::read(second)?, b"two");
        Ok(())
    }

    #[test]
    fn explicit_and_drop_rollback_restore_state() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let handle = fs_handle(temp.path())?;
        let existing = temp.path().join("existing.txt");
        let created = temp.path().join("dropped.txt");
        fs::write(&existing, b"original")?;

        let mut transaction = handle.begin()?;
        transaction.write(&existing, b"replacement", Existing::Replace)?;
        transaction.rollback()?;
        assert_eq!(fs::read(&existing)?, b"original");

        {
            let mut transaction = handle.begin()?;
            transaction.write(&created, b"discarded", Existing::Fail)?;
        }
        assert!(!created.exists());
        Ok(())
    }

    #[test]
    fn failed_operation_rolls_back_and_aborts_later_calls() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let handle = fs_handle(temp.path())?;
        let target = temp.path().join("target.txt");
        let mut transaction = handle.begin()?;
        transaction.write(&target, b"temporary", Existing::Fail)?;
        assert!(matches!(
            transaction.create_dir_new(&target),
            Err(FsError::AlreadyExists(_))
        ));
        assert!(!target.exists());
        assert!(matches!(
            transaction.write(&target, b"again", Existing::Fail),
            Err(FsError::Aborted)
        ));
        Ok(())
    }

    #[test]
    fn failed_reads_leave_the_transaction_open() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let scope_root = temp.path().join("scope");
        fs::create_dir(&scope_root)?;
        let handle = Fs::new(temp.path().join("journals"))?.scoped(&scope_root)?;
        let missing = scope_root.join("missing.txt");
        let outside = temp.path().join("outside.txt");
        let target = scope_root.join("written.txt");
        let mut transaction = handle.begin()?;

        assert!(transaction.read_to_string(&missing).is_err());
        assert!(matches!(
            transaction.entry_kind(&outside),
            Err(FsError::OutsideScope { .. })
        ));
        transaction.write(&target, b"still active", Existing::Fail)?;
        transaction.commit()?;

        assert_eq!(fs::read(target)?, b"still active");
        Ok(())
    }

    #[test]
    fn create_existing_parent_after_replacement_is_harmless() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let handle = fs_handle(temp.path())?;
        let parent = temp.path().join("parent");
        fs::create_dir(&parent)?;
        let target = parent.join("target.txt");
        fs::write(&target, b"original")?;
        let mut transaction = handle.begin()?;

        transaction.write(&target, b"replacement", Existing::Replace)?;
        assert!(!transaction.create_dir(&parent)?);
        transaction.commit()?;

        assert_eq!(fs::read(target)?, b"replacement");
        Ok(())
    }

    #[test]
    fn second_transaction_is_busy_while_lock_is_held() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let handle = fs_handle(temp.path())?;
        let _first = handle.begin()?;
        assert!(matches!(handle.begin(), Err(FsError::Busy { .. })));
        Ok(())
    }

    #[test]
    fn recovery_rolls_back_a_journal_without_commit_marker() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        fs::create_dir(&journal_dir)?;
        let journal_dir = fwin_path::AbsPath::new(journal_dir)?;
        let target = fwin_path::AbsPath::new(temp.path().join("crash.txt"))?;
        let backend = SystemBackend;
        let journal = Journal::create(
            &journal_dir,
            false,
            crate::sys::fault::FaultInjector::default(),
        )?;
        let mut operations = Operations::new(journal, &backend);
        operations.write(&target, b"uncommitted", Existing::Fail)?;
        drop(operations);

        let handle = Fs::new(&journal_dir)?;
        let report = handle.recover()?;
        assert_eq!(report.rolled_back, 1);
        assert!(report.failed.is_empty());
        assert!(!target.as_path().exists());
        assert_eq!(handle.recover()?.rolled_back, 0);
        Ok(())
    }

    #[test]
    fn recovery_rolls_forward_after_commit_marker() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        fs::create_dir(&journal_dir)?;
        let journal_dir = fwin_path::AbsPath::new(journal_dir)?;
        let target = fwin_path::AbsPath::new(temp.path().join("committed.txt"))?;
        let backend = SystemBackend;
        let journal = Journal::create(
            &journal_dir,
            false,
            crate::sys::fault::FaultInjector::default(),
        )?;
        let mut operations = Operations::new(journal, &backend);
        operations.write(&target, b"committed", Existing::Fail)?;
        operations.append_control(JournalRecord::Committing)?;
        drop(operations);

        let handle = Fs::new(&journal_dir)?.durability(Durability::Fast);
        let report = handle.recover()?;
        assert_eq!(report.rolled_forward, 1);
        assert!(report.failed.is_empty());
        assert_eq!(fs::read(target.as_path())?, b"committed");
        assert_eq!(handle.recover()?.rolled_forward, 0);
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn failed_committing_flush_is_uncertain_and_recovery_rolls_forward()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let target = temp.path().join("target.txt");
        let handle = Fs::new(&journal_dir)?.with_faults(vec![Fault {
            operation: FaultOperation::JournalFlush,
            call: 3,
            repeat: 1,
            stage: FaultStage::Before,
            action: FaultAction::Fail { os_error: 5 },
        }]);
        let mut transaction = handle.begin()?;
        transaction.write(&target, b"committed", Existing::Fail)?;
        assert!(matches!(
            transaction.commit(),
            Err(FsError::CommitUncertain { .. })
        ));
        assert_eq!(fs::read(&target)?, b"committed");

        let recovery = Fs::new(&journal_dir)?;
        let report = recovery.recover()?;
        assert_eq!(report.rolled_forward, 1);
        assert!(report.failed.is_empty());
        assert_eq!(fs::read(&target)?, b"committed");
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn marker_write_failure_remains_uncertain_and_recovery_rolls_back() -> Result<(), Box<dyn Error>>
    {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let target = temp.path().join("target.txt");
        let handle = Fs::new(&journal_dir)?.with_faults(vec![Fault {
            operation: FaultOperation::JournalWrite,
            call: 3,
            repeat: 1,
            stage: FaultStage::Before,
            action: FaultAction::Fail { os_error: 5 },
        }]);
        let mut transaction = handle.begin()?;
        transaction.write(&target, b"uncommitted", Existing::Fail)?;
        assert!(matches!(
            transaction.commit(),
            Err(FsError::CommitUncertain { .. })
        ));
        assert!(target.exists());

        let recovery = Fs::new(&journal_dir)?;
        let report = recovery.recover()?;
        assert_eq!(report.rolled_back, 1);
        assert!(report.failed.is_empty());
        assert!(!target.exists());
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn post_rename_failure_is_undone_before_returning() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let target = temp.path().join("target.txt");
        let handle = Fs::new(&journal_dir)?.with_faults(vec![Fault {
            operation: FaultOperation::Rename,
            call: 1,
            repeat: 1,
            stage: FaultStage::After,
            action: FaultAction::Fail { os_error: 5 },
        }]);
        let mut transaction = handle.begin()?;
        assert!(matches!(
            transaction.write(&target, b"temporary", Existing::Fail),
            Err(FsError::Transfer { .. })
        ));
        assert!(!target.exists());
        assert!(Fs::new(&journal_dir)?.recover()?.failed.is_empty());
        Ok(())
    }

    #[test]
    fn failed_first_operation_removes_new_journal_directories() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("new-parent").join("journals");
        let existing = temp.path().join("existing.txt");
        fs::write(&existing, b"unchanged")?;
        let handle = Fs::new(&journal_dir)?;
        let mut transaction = handle.begin()?;
        assert!(matches!(
            transaction.write(&existing, b"no", Existing::Fail),
            Err(FsError::AlreadyExists(_))
        ));
        assert!(!journal_dir.exists());
        assert!(!journal_dir.parent().is_some_and(Path::exists));
        assert_eq!(fs::read(existing)?, b"unchanged");
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn crash_after_rename_leaves_journal_for_recovery() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let target = temp.path().join("target.txt");
        let handle = Fs::new(&journal_dir)?.with_faults(vec![Fault {
            operation: FaultOperation::Rename,
            call: 1,
            repeat: 1,
            stage: FaultStage::After,
            action: FaultAction::Crash,
        }]);
        let mut transaction = handle.begin()?;
        assert!(matches!(
            transaction.write(&target, b"interrupted", Existing::Fail),
            Err(FsError::InjectedCrash)
        ));
        assert!(target.exists());

        let recovery = Fs::new(&journal_dir)?;
        let report = recovery.recover()?;
        assert_eq!(report.rolled_back, 1);
        assert!(report.failed.is_empty());
        assert!(!target.exists());
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn crash_before_staged_write_keeps_readonly_target_until_recovery() -> Result<(), Box<dyn Error>>
    {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let target = temp.path().join("readonly.txt");
        fs::write(&target, b"original contents")?;
        let mut permissions = fs::metadata(&target)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&target, permissions)?;

        let handle = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .with_faults(vec![Fault {
                operation: FaultOperation::Write,
                call: 1,
                repeat: 1,
                stage: FaultStage::Before,
                action: FaultAction::Crash,
            }]);
        let mut transaction = handle.begin()?;
        assert!(matches!(
            transaction.write(&target, b"replacement", Existing::Replace),
            Err(FsError::InjectedCrash)
        ));
        assert!(target.exists());
        assert_eq!(fs::read(&target)?, b"original contents");

        let recovery = Fs::new(&journal_dir)?.durability(Durability::Fast);
        let report = recovery.recover()?;
        assert_eq!(report.rolled_back, 1);
        assert!(report.failed.is_empty());
        assert!(target.exists());
        assert_eq!(fs::read(&target)?, b"original contents");

        crate::sys::clear_readonly(&target)?;
        Ok(())
    }

    #[test]
    fn replacing_a_readonly_file_rolls_back_with_original_contents() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("readonly.txt");
        fs::write(&target, b"original contents")?;
        let mut permissions = fs::metadata(&target)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&target, permissions)?;

        let handle = fs_handle(temp.path())?;
        let mut transaction = handle.begin()?;
        assert_eq!(
            transaction.write(&target, b"replacement", Existing::Replace)?,
            Written::Replaced
        );
        transaction.rollback()?;
        assert_eq!(fs::read(&target)?, b"original contents");
        assert!(fs::metadata(&target)?.permissions().readonly());

        crate::sys::clear_readonly(&target)?;
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn crash_during_recovery_stops_and_can_be_replayed() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        fs::create_dir(&journal_dir)?;
        let journal_dir = fwin_path::AbsPath::new(journal_dir)?;
        let target = fwin_path::AbsPath::new(temp.path().join("crash.txt"))?;
        let backend = SystemBackend;
        let journal = Journal::create(
            &journal_dir,
            false,
            crate::sys::fault::FaultInjector::default(),
        )?;
        let mut operations = Operations::new(journal, &backend);
        operations.write(&target, b"uncommitted", Existing::Fail)?;
        drop(operations);

        let interrupted = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .with_faults(vec![Fault {
                operation: FaultOperation::RemoveFile,
                call: 1,
                repeat: 1,
                stage: FaultStage::After,
                action: FaultAction::Crash,
            }]);
        let report = interrupted.recover()?;
        assert!(!report.failed.is_empty());
        assert!(!target.as_path().exists());

        let recovery = Fs::new(&journal_dir)?.durability(Durability::Fast);
        let report = recovery.recover()?;
        assert!(report.failed.is_empty());
        assert_eq!(report.rolled_back, 1);
        Ok(())
    }

    #[test]
    fn dry_run_sees_planned_writes_renames_and_removals_without_disk_changes()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let parent = temp.path().join("parent");
        fs::create_dir(&parent)?;
        let source = parent.join("source.txt");
        let moved = parent.join("moved.txt");
        let handle = Fs::new(&journal_dir)?.dry_run(true);
        let mut transaction = handle.begin()?;

        assert_eq!(
            transaction.write(&source, b"planned", Existing::Fail)?,
            Written::Created
        );
        assert_eq!(transaction.read_to_string(&source)?, "planned");
        assert_eq!(
            transaction.entry_kind(&source)?,
            Some(crate::EntryKind::File)
        );
        assert_eq!(
            transaction.rename(&source, &moved, Existing::Fail)?,
            Written::Created
        );
        assert_eq!(transaction.read_to_string(&moved)?, "planned");
        assert!(transaction.remove_file(&moved)?);
        assert_eq!(transaction.entry_kind(&moved)?, None);

        let report = transaction.commit()?;
        assert!(report.dry_run);
        assert_eq!(report.changes.len(), 3);
        assert_eq!(report.bytes, 7);
        assert!(!source.exists());
        assert!(!moved.exists());
        assert!(!journal_dir.exists());
        Ok(())
    }

    #[test]
    fn dry_run_recreated_directory_hides_old_children_but_shows_new_writes()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("tree");
        let old_child = root.join("old.txt");
        let new_child = root.join("new.txt");
        fs::create_dir(&root)?;
        fs::write(&old_child, b"old")?;
        let handle = Fs::new(temp.path().join("journals"))?.dry_run(true);
        let mut transaction = handle.begin()?;

        assert!(transaction.remove_tree(&root)?);
        assert!(transaction.create_dir(&root)?);
        assert_eq!(transaction.entry_kind(&old_child)?, None);
        transaction.write(&new_child, b"new", Existing::Fail)?;
        assert_eq!(transaction.read_to_string(&new_child)?, "new");

        let report = transaction.commit()?;
        assert!(report.dry_run);
        assert_eq!(fs::read(&old_child)?, b"old");
        assert!(!new_child.exists());
        Ok(())
    }

    #[test]
    fn dry_run_rename_replaces_removed_tree_mask() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let removed = temp.path().join("removed");
        let source = temp.path().join("source");
        fs::create_dir(&removed)?;
        fs::create_dir(&source)?;
        fs::write(removed.join("old.txt"), b"old")?;
        fs::write(source.join("file.txt"), b"source content")?;
        let handle = Fs::new(&journal_dir)?.dry_run(true);
        let mut transaction = handle.begin()?;

        assert!(transaction.remove_tree(&removed)?);
        transaction.rename(&source, &removed, Existing::Replace)?;
        assert_eq!(
            transaction.read_to_string(removed.join("file.txt"))?,
            "source content"
        );

        let report = transaction.commit()?;
        assert!(report.dry_run);
        assert_eq!(fs::read(source.join("file.txt"))?, b"source content");
        assert_eq!(fs::read(removed.join("old.txt"))?, b"old");
        Ok(())
    }

    #[test]
    fn scoped_operations_reject_sibling_prefix_and_allow_root_rollback()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let scope_root = temp.path().join("scope");
        fs::create_dir(&scope_root)?;
        let sibling = temp.path().join("scope-sibling").join("outside.txt");
        let handle = Fs::new(temp.path().join("journals"))?.scoped(&scope_root)?;
        let mut transaction = handle.begin()?;
        assert!(matches!(
            transaction.write(&sibling, b"outside", Existing::Fail),
            Err(FsError::OutsideScope { .. })
        ));
        assert!(!sibling.exists());

        let missing_root = temp.path().join("new-parent").join("scoped-root");
        let scoped = Fs::new(temp.path().join("other-journals"))?.scoped(&missing_root)?;
        let mut transaction = scoped.begin()?;
        assert!(transaction.create_dir(&missing_root)?);
        transaction.rollback()?;
        assert!(!missing_root.exists());
        assert!(!missing_root.parent().is_some_and(Path::exists));

        let drive_root = temp
            .path()
            .ancestors()
            .last()
            .ok_or_else(|| std::io::Error::other("temporary path has no root"))?;
        assert!(matches!(
            Fs::new(temp.path().join("root-journals"))?.scoped(drive_root),
            Err(FsError::Invalid { .. })
        ));
        let scope_file = temp.path().join("scope-file");
        fs::write(&scope_file, b"not a directory")?;
        assert!(matches!(
            Fs::new(temp.path().join("file-journals"))?.scoped(&scope_file),
            Err(FsError::NotADirectory(_))
        ));
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn scoped_recovery_allows_journaled_creation_of_root_parents() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let created_parent = temp.path().join("new-parent");
        let scope_root = created_parent.join("middle").join("scoped-root");
        let handle = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .scoped(&scope_root)?
            .with_faults(vec![Fault {
                operation: FaultOperation::Rename,
                call: 1,
                repeat: 1,
                stage: FaultStage::After,
                action: FaultAction::Crash,
            }]);
        let mut transaction = handle.begin()?;
        assert!(matches!(
            transaction.create_dir(&scope_root),
            Err(FsError::InjectedCrash)
        ));
        assert!(created_parent.exists());
        assert!(scope_root.parent().is_some_and(Path::exists));

        let recovery = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .scoped(&scope_root)?;
        let report = recovery.recover()?;
        assert_eq!(report.rolled_back, 1);
        assert!(report.failed.is_empty());
        assert!(!scope_root.exists());
        assert!(!created_parent.exists());
        Ok(())
    }

    #[test]
    fn scoped_write_rejects_an_outside_link_to_an_inside_target() -> Result<(), Box<dyn Error>> {
        scoped_outside_link_destination(DestinationOperation::Write)
    }

    #[test]
    fn scoped_copy_rejects_an_outside_link_to_an_inside_target() -> Result<(), Box<dyn Error>> {
        scoped_outside_link_destination(DestinationOperation::Copy)
    }

    #[test]
    fn scoped_rename_rejects_an_outside_link_to_an_inside_target() -> Result<(), Box<dyn Error>> {
        scoped_outside_link_destination(DestinationOperation::Rename)
    }

    #[test]
    fn scoped_write_replaces_an_inside_link_without_touching_its_outside_target()
    -> Result<(), Box<dyn Error>> {
        scoped_inside_link_destination_replacement(DestinationOperation::Write)
    }

    #[test]
    fn scoped_copy_replaces_an_inside_link_without_touching_its_outside_target()
    -> Result<(), Box<dyn Error>> {
        scoped_inside_link_destination_replacement(DestinationOperation::Copy)
    }

    #[test]
    fn scoped_rename_replaces_an_inside_link_without_touching_its_outside_target()
    -> Result<(), Box<dyn Error>> {
        scoped_inside_link_destination_replacement(DestinationOperation::Rename)
    }

    #[test]
    fn scoped_removal_does_not_follow_the_final_link() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("scope");
        let outside = temp.path().join("outside");
        fs::create_dir(&root)?;
        fs::create_dir(&outside)?;
        let external_file = outside.join("kept.txt");
        fs::write(&external_file, b"preserve")?;
        let link = root.join("external-link");
        if let Err(error) = std::os::windows::fs::symlink_dir(&outside, &link) {
            eprintln!("skipping symlink scope test: {error}");
            return Ok(());
        }

        let outside_child = link.join("new.txt");
        let moved_link = root.join("moved-link");
        let dry_run = Fs::new(temp.path().join("dry-run-journals"))?
            .durability(Durability::Fast)
            .dry_run(true)
            .scoped(&root)?;
        let mut transaction = dry_run.begin()?;
        assert_eq!(
            transaction.rename(&link, &moved_link, Existing::Fail)?,
            Written::Created
        );
        assert!(matches!(
            transaction.read_to_string(moved_link.join("kept.txt")),
            Err(FsError::OutsideScope { .. })
        ));

        let scoped = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .scoped(&root)?;
        let mut transaction = scoped.begin()?;
        assert!(matches!(
            transaction.write(&outside_child, b"outside", Existing::Fail),
            Err(FsError::OutsideScope { .. })
        ));
        assert!(!outside_child.exists());

        let scoped = Fs::new(temp.path().join("remove-journals"))?
            .durability(Durability::Fast)
            .scoped(&root)?;
        let mut transaction = scoped.begin()?;
        assert!(transaction.remove_file(&link)?);
        transaction.commit()?;
        assert!(external_file.exists());
        assert!(!link.exists());
        Ok(())
    }

    #[test]
    fn scoped_recovery_rejects_journal_paths_outside_the_root() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        fs::create_dir(&journal_dir)?;
        let scope_root = temp.path().join("scope");
        fs::create_dir(&scope_root)?;
        let journal_dir = fwin_path::AbsPath::new(journal_dir)?;
        let outside = fwin_path::AbsPath::new(temp.path().join("outside.txt"))?;
        let journal = Journal::create(
            &journal_dir,
            false,
            crate::sys::fault::FaultInjector::default(),
        )?;
        let backend = SystemBackend;
        let mut operations = Operations::new(journal, &backend);
        operations.write(&outside, b"must remain", Existing::Fail)?;
        drop(operations);

        let report = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .scoped(&scope_root)?
            .recover()?;
        assert_eq!(report.failed.len(), 1);
        assert!(outside.as_path().exists());
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn scoped_recovery_accepts_a_renamed_link_that_targets_outside() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let journal_dir = temp.path().join("journals");
        let root = temp.path().join("scope");
        let outside = temp.path().join("outside");
        fs::create_dir(&root)?;
        fs::create_dir(&outside)?;
        let external_file = outside.join("kept.txt");
        fs::write(&external_file, b"preserve")?;
        let link = root.join("external-link");
        if let Err(error) = std::os::windows::fs::symlink_dir(&outside, &link) {
            eprintln!("skipping symlink scope test: {error}");
            return Ok(());
        }
        let moved_link = root.join("moved-link");
        let handle = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .scoped(&root)?
            .with_faults(vec![Fault {
                operation: FaultOperation::Rename,
                call: 1,
                repeat: 1,
                stage: FaultStage::After,
                action: FaultAction::Crash,
            }]);
        let mut transaction = handle.begin()?;

        assert!(matches!(
            transaction.rename(&link, &moved_link, Existing::Fail),
            Err(FsError::InjectedCrash)
        ));
        assert!(moved_link.exists());
        assert!(!link.exists());

        let recovery = Fs::new(&journal_dir)?
            .durability(Durability::Fast)
            .scoped(&root)?;
        let report = recovery.recover()?;
        assert!(
            report.failed.is_empty(),
            "recovery failures: {:?}",
            report.failed
        );
        assert_eq!(report.rolled_back, 1);
        assert!(link.exists());
        assert!(!moved_link.exists());
        assert!(external_file.exists());
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn committed_cleanup_failures_do_not_block_begin_and_are_retried() -> Result<(), Box<dyn Error>>
    {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("target.txt");
        fs::write(&target, b"original")?;
        let handle = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .retry_policy(RetryPolicy {
                attempts: 2,
                initial_delay: Duration::ZERO,
                max_delay: Duration::ZERO,
            })
            .with_faults(vec![Fault {
                operation: FaultOperation::RemoveDirAll,
                call: 1,
                repeat: 6,
                stage: FaultStage::Before,
                action: FaultAction::Fail { os_error: 32 },
            }]);
        let mut transaction = handle.begin()?;
        transaction.write(&target, b"replacement", Existing::Replace)?;
        let report = transaction.commit()?;
        assert!(!report.leftovers.is_empty());

        let transaction = handle.begin()?;
        transaction.rollback()?;
        let retry_report = handle.recover()?;
        assert!(retry_report.failed.is_empty());
        assert!(!retry_report.leftovers.is_empty());
        let recovered = handle.recover()?;
        assert!(
            recovered.failed.is_empty(),
            "recovery failures: {:?}",
            recovered.failed
        );
        assert!(recovered.leftovers.is_empty());
        assert_eq!(recovered.rolled_forward, 1);
        assert_eq!(fs::read(target)?, b"replacement");
        Ok(())
    }

    #[test]
    fn cancellation_aborts_and_rolls_back_the_open_transaction() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let token = CancelToken::new();
        let handle = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .cancel_token(token.clone());
        let target = temp.path().join("cancelled.txt");
        let mut transaction = handle.begin()?;
        transaction.write(&target, b"temporary", Existing::Fail)?;
        token.cancel();
        assert!(matches!(
            transaction.entry_kind(&target),
            Err(FsError::Cancelled)
        ));
        assert!(!target.exists());
        assert!(matches!(
            transaction.write(&target, b"later", Existing::Fail),
            Err(FsError::Aborted)
        ));
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn retry_policy_retries_transient_rename_failures() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("retry.txt");
        let handle = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .retry_policy(RetryPolicy {
                attempts: 2,
                initial_delay: Duration::ZERO,
                max_delay: Duration::ZERO,
            })
            .with_faults(vec![Fault {
                operation: FaultOperation::Rename,
                call: 1,
                repeat: 1,
                stage: FaultStage::Before,
                action: FaultAction::Fail { os_error: 32 },
            }]);
        let mut transaction = handle.begin()?;
        transaction.write(&target, b"retried", Existing::Fail)?;
        transaction.commit()?;
        assert_eq!(fs::read(target)?, b"retried");
        Ok(())
    }

    #[cfg(feature = "test-hooks")]
    #[test]
    fn cancellation_is_checked_after_a_retry_wait() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let token = CancelToken::new();
        let handle = Fs::new(temp.path().join("journals"))?
            .durability(Durability::Fast)
            .cancel_token(token.clone())
            .retry_policy(RetryPolicy {
                attempts: 3,
                initial_delay: Duration::from_millis(100),
                max_delay: Duration::from_millis(100),
            })
            .with_faults(vec![Fault {
                operation: FaultOperation::Rename,
                call: 1,
                repeat: 1,
                stage: FaultStage::Before,
                action: FaultAction::Fail { os_error: 32 },
            }]);
        let target = temp.path().join("cancel-retry.txt");
        let mut transaction = handle.begin()?;
        let cancel_thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            token.cancel();
        });
        assert!(matches!(
            transaction.write(&target, b"must roll back", Existing::Fail),
            Err(FsError::Cancelled)
        ));
        cancel_thread
            .join()
            .map_err(|_| std::io::Error::other("cancellation thread panicked"))?;
        assert!(!target.exists());
        Ok(())
    }
}
