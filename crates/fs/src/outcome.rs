use std::path::PathBuf;

/// What an operation that writes a file did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteOutcome {
    /// The target did not exist and now does.
    Created,
    /// The target existed and was replaced.
    Replaced {
        /// Where the old content was kept. Always `None` until backups
        /// exist; the field is here now so adding them is not a breaking
        /// change.
        backup: Option<PathBuf>,
    },
    /// The target existed and was left alone.
    Skipped,
}
