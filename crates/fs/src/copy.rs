use fwin_path::AbsPath;

use crate::fs::Existing;

/// Options controlling a file copy.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CopyOptions {
    /// Policy for an existing destination.
    pub existing: Existing,
    /// Metadata to preserve from the source.
    pub preserve: Preserve,
    /// Verification to perform after copying.
    pub verify: Verify,
}

/// Metadata selected for preservation during a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preserve {
    /// Preserve creation, access, and write timestamps.
    pub timestamps: bool,
    /// Preserve the source DACL and its inheritance protection.
    pub security: bool,
    /// Preserve the source owner and group, requiring `SeRestorePrivilege`.
    pub owner: bool,
}

impl Default for Preserve {
    fn default() -> Self {
        Self {
            timestamps: true,
            security: false,
            owner: false,
        }
    }
}

/// Verification performed after copying a file.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verify {
    /// Do not verify copied content.
    #[default]
    None,
    /// Compare source and destination lengths.
    Size,
    /// Compare source and destination content in blocks.
    Content,
}

/// Progress reported for a copy or verification operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Progress {
    /// Bytes copied so far.
    Bytes {
        /// Number of bytes copied.
        done: u64,
        /// Total bytes in the file.
        total: u64,
    },
    /// Bytes verified so far.
    Verifying {
        /// Number of bytes verified.
        done: u64,
        /// Total bytes to verify.
        total: u64,
    },
    /// Items processed so far, with an optional total.
    Items {
        /// Number of items processed.
        done: u64,
        /// Total number of items when known.
        total: Option<u64>,
    },
}

/// Why an item was skipped by a filesystem operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SkipReason {
    /// The destination already existed and the policy requested skipping it.
    Existing,
    /// The item was a link and the operation does not process links.
    Link,
}

/// An item skipped by an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Path of the skipped item.
    pub path: AbsPath,
    /// Reason the item was skipped.
    pub reason: SkipReason,
}

/// An event emitted while a transaction is running.
#[derive(Debug)]
#[non_exhaustive]
pub enum Event<'a> {
    /// A copy or verification progress update.
    Progress {
        /// Path associated with the progress update.
        path: &'a AbsPath,
        /// Current progress values.
        progress: Progress,
    },
    /// A retry will be attempted after a transient I/O failure.
    Retrying {
        /// Path associated with the retry.
        path: &'a AbsPath,
        /// Number of the next attempt, starting at two.
        attempt: u32,
    },
    /// An item was skipped.
    Skipped(&'a Skipped),
    /// A transaction rollback is starting.
    RollingBack,
    /// A transaction rollback has finished.
    RolledBack {
        /// Number of items that could not be restored safely.
        failed: usize,
    },
}

/// Receives transaction progress and lifecycle events.
pub trait Observer: Send + Sync {
    /// Handles one transaction event.
    fn on_event(&self, event: &Event<'_>);
}

impl<F> Observer for F
where
    F: for<'a> Fn(&Event<'a>) + Send + Sync,
{
    fn on_event(&self, event: &Event<'_>) {
        self(event);
    }
}
