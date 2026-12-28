use std::io;

use fwin_path::{AbsPath, PathError};

/// A filesystem operation named in an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Op {
    /// Read file contents.
    Read,
    /// Query filesystem metadata.
    Stat,
    /// Write journal data.
    Write,
    /// Flush journal or file data.
    Flush,
    /// Copy file data or metadata.
    Copy,
    /// Verify copied file data.
    Verify,
    /// Create a file or directory.
    Create,
    /// Rename an item.
    Rename,
    /// Remove an item.
    Remove,
}

impl std::fmt::Display for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Read => "read",
            Self::Stat => "stat",
            Self::Write => "write",
            Self::Flush => "flush",
            Self::Copy => "copy",
            Self::Verify => "verify",
            Self::Create => "create",
            Self::Rename => "rename",
            Self::Remove => "remove",
        };
        f.write_str(name)
    }
}

/// Why a filesystem operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FsError {
    /// An operating-system operation failed.
    #[error("{op} failed for {path}")]
    Io {
        /// The failed operation.
        op: Op,
        /// The affected path.
        path: AbsPath,
        /// The operating-system error.
        #[source]
        source: io::Error,
    },
    /// A transfer between two paths failed.
    #[error("{op} failed from {from} to {to}")]
    Transfer {
        /// The failed operation.
        op: Op,
        /// The source path.
        from: AbsPath,
        /// The destination path.
        to: AbsPath,
        /// The operating-system error.
        #[source]
        source: io::Error,
    },
    /// A path already exists.
    #[error("{0} already exists")]
    AlreadyExists(AbsPath),
    /// The path is not a file.
    #[error("{0} is not a file")]
    NotAFile(AbsPath),
    /// The path is not a directory.
    #[error("{0} is not a directory")]
    NotADirectory(AbsPath),
    /// A requested filesystem operation is invalid.
    #[error("invalid operation for {path}: {reason}")]
    Invalid {
        /// The affected path.
        path: AbsPath,
        /// Why the operation is invalid.
        reason: String,
    },
    /// A path is outside a scoped filesystem root.
    #[error("{path} is outside the scope rooted at {scope}")]
    OutsideScope {
        /// The out-of-scope path.
        path: AbsPath,
        /// The scope root.
        scope: AbsPath,
    },
    /// An absolute path could not be constructed.
    #[error(transparent)]
    Path(#[from] PathError),
    /// An operation was cancelled.
    #[error("the operation was cancelled")]
    Cancelled,
    /// Another transaction holds the journal directory lock.
    #[error("another transaction is active for journal directory {journal_dir}")]
    Busy {
        /// The locked journal directory.
        journal_dir: AbsPath,
    },
    /// Recovery could not safely process one or more journals.
    #[error("recovery is required")]
    RecoveryRequired {
        /// Failures encountered while recovering.
        failures: Vec<RollbackFailure>,
    },
    /// A rollback failed and its journal was retained.
    #[error("rollback failed; journal retained at {journal}")]
    RollbackFailed {
        /// The original error that caused rollback.
        cause: Box<FsError>,
        /// Items that could not be restored safely.
        failures: Vec<RollbackFailure>,
        /// The retained journal path.
        journal: AbsPath,
    },
    /// The commit marker could not be confirmed, so no cleanup was attempted.
    #[error("commit status is uncertain; journal retained at {journal}")]
    CommitUncertain {
        /// The failed marker write or flush error.
        cause: Box<FsError>,
        /// The retained journal path.
        journal: AbsPath,
    },
    /// The transaction has already failed.
    #[error("the transaction has already been aborted")]
    Aborted,
    /// The copied data did not match the source.
    #[error("verification failed for {path}: {reason}")]
    VerifyFailed {
        /// The destination path that failed verification.
        path: AbsPath,
        /// Why verification failed.
        reason: &'static str,
    },
    /// A required Windows privilege is not available.
    #[error("the {privilege} privilege is required")]
    PrivilegeRequired {
        /// The name of the required privilege.
        privilege: &'static str,
    },
    /// A test hook simulated process termination.
    #[doc(hidden)]
    #[error("simulated process crash")]
    InjectedCrash,
}

impl FsError {
    /// Returns the underlying I/O error kind, when this error contains one.
    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        self.io_error().map(io::Error::kind)
    }

    /// Returns the underlying raw operating-system error, when present.
    pub fn raw_os_error(&self) -> Option<i32> {
        self.io_error().and_then(io::Error::raw_os_error)
    }

    /// Returns whether the underlying error indicates a missing path.
    pub fn is_not_found(&self) -> bool {
        self.io_kind() == Some(io::ErrorKind::NotFound)
    }

    /// Returns whether the underlying error indicates an existing path.
    pub fn is_already_exists(&self) -> bool {
        self.io_kind() == Some(io::ErrorKind::AlreadyExists)
    }

    /// Returns whether this error represents cancellation.
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    fn io_error(&self) -> Option<&io::Error> {
        match self {
            Self::Io { source, .. } | Self::Transfer { source, .. } => Some(source),
            Self::RollbackFailed { cause, .. } | Self::CommitUncertain { cause, .. } => {
                cause.io_error()
            }
            _ => None,
        }
    }
}

/// A rollback item that could not be handled without risking unrelated data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackFailure {
    /// The path involved in the failed undo.
    pub path: AbsPath,
    /// A human-readable explanation.
    pub reason: String,
}

impl RollbackFailure {
    pub(crate) fn new(path: &AbsPath, reason: impl Into<String>) -> Self {
        Self {
            path: path.clone(),
            reason: reason.into(),
        }
    }
}
