use std::path::PathBuf;

/// What an operation that writes a file did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteOutcome {
    /// The target did not exist and now does.
    Created,
    /// The target existed and was replaced.
    Replaced {
        /// Where the old content was kept, if a backup was made.
        backup: Option<PathBuf>,
    },
    /// The target existed and was left alone.
    Skipped,
}

/// What a [`Remove`](crate::Remove) did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemoveOutcome {
    /// The path existed and is gone.
    Removed {
        /// Files and links removed. 0 in a dry run, which cannot count them.
        files: u64,
        /// Directories removed. 0 in a dry run.
        dirs: u64,
    },
    /// The path did not exist and `missing_ok` allowed that.
    Missing,
}
