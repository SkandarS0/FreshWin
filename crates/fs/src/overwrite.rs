use crate::Backup;

/// What to do when the target of an operation already exists.
///
/// The default is [`Fail`](Overwrite::Fail): a tool that deletes and replaces
/// files should refuse unless told otherwise.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Overwrite {
    /// Return an error.
    #[default]
    Fail,
    /// Leave the existing target alone and do nothing.
    Skip,
    /// Replace the existing target atomically.
    Replace,
    /// Keep the old file as described by the [`Backup`], then replace it
    /// atomically. A target that does not exist is simply created.
    Backup(Backup),
}
