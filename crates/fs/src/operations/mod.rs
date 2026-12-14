mod copy;
mod create_file;
mod move_op;
mod remove;
mod target;

use crate::{Fs, FsError, Plan, Report};
pub use copy::Copy;
pub use create_file::CreateFile;
pub use move_op::Move;
pub use remove::Remove;

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// A high-level filesystem operation, such as creating a file.
///
/// Sealed: only this crate implements it. Run one with [`Fs::run`].
pub trait Operation: sealed::Sealed {
    /// What [`Fs::run`] returns for this operation.
    type Output;

    /// Works out the steps. May read the disk, never changes it, and does not
    /// look at paths that earlier steps of the same plan will create.
    ///
    /// # Errors
    ///
    /// Returns an error if the operation cannot be done as asked, for example
    /// because the target exists and overwriting is not allowed.
    fn plan(&self, fs: &Fs) -> Result<Plan, FsError>;

    /// Turns the executor's report into this operation's typed result. Pure:
    /// it reads only the plan and the report, so a dry run gives the same
    /// answer as a real one.
    fn finish(&self, plan: &Plan, report: Report) -> Self::Output;
}
