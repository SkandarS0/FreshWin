use std::{
    fmt, io,
    path::{Path, PathBuf},
};

/// What the crate was doing when an I/O error happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Op {
    /// Reading metadata.
    Stat,
    /// Creating a directory.
    CreateDir,
    /// Creating a file.
    Create,
    /// Writing file content.
    Write,
    /// Moving a finished file over an existing one.
    Replace,
    /// Reading a file's content.
    Read,
    /// Copying content into a file.
    Copy,
    /// Removing a file or directory.
    Remove,
    /// Moving a file or directory.
    Move,
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stat => "stat",
            Self::CreateDir => "create directory",
            Self::Create => "create",
            Self::Write => "write",
            Self::Replace => "replace",
            Self::Read => "read",
            Self::Copy => "copy",
            Self::Remove => "remove",
            Self::Move => "move",
        })
    }
}

/// Why a filesystem operation failed.
///
/// I/O variants keep the operating system's error as their `source`, and
/// their message does not repeat it. Use [`FsError::kind`] to match on the
/// kind of I/O failure and [`FsError::root`] to look through the step wrapper.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FsError {
    /// An I/O call failed.
    #[error("failed to {op} `{}`", .path.display())]
    Io {
        /// What was being done.
        op: Op,
        /// The path it was done to.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },

    /// The path exists and the step must not replace it.
    #[error("`{}` already exists", .0.display())]
    AlreadyExists(PathBuf),

    /// A directory is at a path where a file was expected.
    #[error("`{}` exists but is not a file", .0.display())]
    NotAFile(PathBuf),

    /// A file is at a path where a directory was expected.
    #[error("`{}` exists but is not a directory", .0.display())]
    NotADirectory(PathBuf),

    /// A step of a plan failed. Earlier steps stay done: there is no rollback.
    #[error("step {number} of {total} failed ({step}); {done} completed")]
    Step {
        /// The failed step's position, counting from 1.
        number: usize,
        /// How many steps the plan has.
        total: usize,
        /// The failed step, as `Step`'s `Display` text.
        step: String,
        /// How many steps completed before it.
        done: usize,
        /// Why it failed.
        #[source]
        source: Box<FsError>,
    },
    /// The operation was asked for something that cannot work, such as a
    /// backup name Windows would reject.
    #[error("invalid request for `{}`: {reason}", .path.display())]
    Invalid {
        /// The path the request was about.
        path: PathBuf,
        /// What is wrong.
        reason: String,
    },
    /// A step would change a path outside the folder the executor is limited to.
    #[error("`{}` is outside `{}`, which this executor is limited to", .path.display(), .scope.display()
    )]
    OutsideScope {
        /// The path the step would change, as given.
        path: PathBuf,
        /// The folder the executor is limited to, resolved.
        scope: PathBuf,
    },
    /// An I/O call that involves two paths failed.
    #[error("failed to {op} `{}` to `{}`", .from.display(), .to.display())]
    Transfer {
        /// What was being done.
        op: Op,
        /// The source path.
        from: PathBuf,
        /// The destination path.
        to: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
}

impl FsError {
    pub(crate) fn io(op: Op, path: &Path, source: io::Error) -> Self {
        Self::Io {
            op,
            path: path.to_path_buf(),
            source,
        }
    }

    pub(crate) fn already_exists(path: &Path) -> Self {
        Self::AlreadyExists(path.to_path_buf())
    }

    pub(crate) fn not_a_file(path: &Path) -> Self {
        Self::NotAFile(path.to_path_buf())
    }

    pub(crate) fn not_a_directory(path: &Path) -> Self {
        Self::NotADirectory(path.to_path_buf())
    }

    /// The kind of the underlying I/O error, if there is one.
    pub fn kind(&self) -> Option<io::ErrorKind> {
        match self {
            Self::Io { source, .. } => Some(source.kind()),
            Self::AlreadyExists(_) => Some(io::ErrorKind::AlreadyExists),
            Self::Step { source, .. } => source.kind(),
            Self::NotAFile(_) | Self::NotADirectory(_) => None,
            Self::Invalid { .. } => None,
            Self::OutsideScope { .. } => None,
            Self::Transfer { source, .. } => Some(source.kind()),
        }
    }

    /// The error with any step wrapper removed, for matching on the actual
    /// failure.
    pub fn root(&self) -> &FsError {
        match self {
            Self::Step { source, .. } => source.root(),
            other => other,
        }
    }
}
