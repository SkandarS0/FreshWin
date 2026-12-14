//! Filesystem operations for FreshWin, built as plans.
//!
//! Every operation compiles down to a [`Plan`]: a list of primitive [`Step`]s.
//! One executor, [`Fs`], is the only code that touches the disk, so scope
//! checks, dry-run, retries and progress live in one place.
//!
//! ```text
//! Operation  --plan()-->  Plan (Vec<Step>)  --execute()-->  Report
//! ```
//!
//! A plan is a description, not a guarantee: the disk can change between
//! planning and executing, so steps carry their own preconditions
//! (`replace: false` means "must not exist", checked atomically).

#![warn(missing_docs)]

mod backup;
mod content;
mod error;
mod executor;
mod operations;
mod outcome;
mod overwrite;
mod plan;

pub use backup::Backup;
pub use content::Content;
pub use error::{FsError, Op};
pub use executor::{Fs, Report};
pub use operations::{Copy, CreateFile, Move, Operation, Remove};
pub use outcome::{RemoveOutcome, WriteOutcome};
pub use overwrite::Overwrite;
pub use plan::{Plan, Step};
