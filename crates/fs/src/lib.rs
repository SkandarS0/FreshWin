//! Windows filesystem reads and transaction support for FreshWin.

#![allow(clippy::disallowed_methods)]
#![warn(missing_docs)]

#[cfg(not(windows))]
compile_error!("fwin-fs only supports Windows");

mod cancel;
mod copy;
mod dry_run;
mod error;
mod fs;
mod read;
mod retry;
mod scope;
#[allow(unsafe_code)]
mod sys;
pub(crate) mod txn;

pub use cancel::CancelToken;
pub use copy::{CopyOptions, Event, Observer, Preserve, Progress, SkipReason, Skipped, Verify};
pub use error::{FsError, Op, RollbackFailure};
pub use fs::{
    Change, Durability, Existing, Fs, RecoveryReport, Report, Transaction, TransactionError,
    Written,
};
pub use read::{EntryKind, entry_kind, read, read_to_string};
pub use retry::RetryPolicy;

#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod test_hooks {
    pub use crate::sys::fault::{Fault, FaultAction, FaultOperation, FaultStage};
}
