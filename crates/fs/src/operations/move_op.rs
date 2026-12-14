use std::{fs, path::PathBuf};

use crate::{Fs, FsError, Op, Operation, Overwrite, Plan, Report, Step, WriteOutcome};

use super::{
    sealed,
    target::{guard_source, plan_target, write_outcome},
};

/// Moves a file, a directory or a link, by default failing if the target
/// exists.
///
/// ```ignore
/// fs.run(Move::new(&out_iso, &final_iso).overwrite(Overwrite::Fail))?;
/// ```
///
/// A move changes both ends, so with a scoped [`Fs`] both paths must be
/// inside the scope. To bring a file in from outside, use `Copy`.
///
/// A directory can only be moved to a path that does not exist yet. A file
/// can replace or back up an existing target like in `Copy`. Across volumes
/// only files can be moved: they are copied, checked and then removed from
/// the source.
///
/// The outcome is [`WriteOutcome`]: `Created` means the target did not exist
/// and now does, and `Skipped` leaves the source where it was.
#[derive(Debug, Clone)]
pub struct Move {
    from: PathBuf,
    to: PathBuf,
    overwrite: Overwrite,
    parents: bool,
}

impl Move {
    /// Moves `from` to the path `to` (the full target path, not a directory
    /// to move into).
    pub fn new(from: impl Into<PathBuf>, to: impl Into<PathBuf>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            overwrite: Overwrite::Fail,
            parents: true,
        }
    }

    /// What to do if the target already exists.
    #[must_use]
    pub fn overwrite(mut self, overwrite: Overwrite) -> Self {
        self.overwrite = overwrite;
        self
    }

    /// Whether to create missing parent directories of the target (the
    /// default).
    #[must_use]
    pub fn parents(mut self, create: bool) -> Self {
        self.parents = create;
        self
    }

    /// Planning for a source that is a real directory: it can only go to a
    /// path that does not exist, and never into itself.
    fn check_directory(&self) -> Result<Option<Plan>, FsError> {
        let abs =
            |path: &PathBuf| std::path::absolute(path).map_err(|e| FsError::io(Op::Stat, path, e));
        // Lexical, so it can miss a case difference or a link; the operating
        // system refuses those moves itself.
        if abs(&self.to)?.starts_with(abs(&self.from)?) {
            return Err(FsError::Invalid {
                path: self.to.clone(),
                reason: "a directory cannot be moved into itself".into(),
            });
        }
        if fs::symlink_metadata(&self.to).is_err() {
            return Ok(None);
        }
        match self.overwrite {
            Overwrite::Fail => Err(FsError::already_exists(&self.to)),
            Overwrite::Skip => Ok(Some(Plan::new())),
            _ => Err(FsError::Invalid {
                path: self.to.clone(),
                reason: "replacing an existing directory is not supported".into(),
            }),
        }
    }
}

impl sealed::Sealed for Move {}

impl Operation for Move {
    type Output = WriteOutcome;

    fn plan(&self, _fs: &Fs) -> Result<Plan, FsError> {
        let meta =
            fs::symlink_metadata(&self.from).map_err(|e| FsError::io(Op::Stat, &self.from, e))?;

        if meta.is_dir() {
            if let Some(plan) = self.check_directory()? {
                return Ok(plan);
            }
        } else {
            guard_source(&self.from, &self.to, &self.overwrite)?;
        }

        plan_target(&self.to, &self.overwrite, self.parents, |replace| {
            Step::Rename {
                from: self.from.clone(),
                to: self.to.clone(),
                replace,
            }
        })
        .map(Plan::from)
    }

    fn finish(&self, plan: &Plan, _report: Report) -> WriteOutcome {
        write_outcome(plan, &self.to)
    }
}
