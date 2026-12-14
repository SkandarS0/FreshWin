use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::{
    sealed,
    target::{plan_target, write_outcome},
};
use crate::operations::target::guard_source;
use crate::{Fs, FsError, Op, Operation, Overwrite, Plan, Report, Step, WriteOutcome};

/// Copies one file, by default failing if the target exists.
///
/// ```ignore
/// let outcome = fs.run(
///     Copy::new(&iso, &project.iso.r#in).overwrite(Overwrite::Replace),
/// )?;
/// ```
///
/// Missing parent directories of the target are created unless
/// [`parents`](Self::parents) says otherwise. The source must be a file;
/// copying a directory is not supported yet. Replacing is atomic.
#[derive(Debug, Clone)]
pub struct Copy {
    from: PathBuf,
    to: PathBuf,
    overwrite: Overwrite,
    parents: bool,
}

impl Copy {
    /// Copies the file `from` to the path `to` (the full target path, not a
    /// directory to copy into).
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
    /// default). When `false`, a missing parent makes the copy fail.
    #[must_use]
    pub fn parents(mut self, create: bool) -> Self {
        self.parents = create;
        self
    }

    /// The source must be an existing file.
    fn check_source(&self) -> Result<(), FsError> {
        match fs::metadata(&self.from) {
            Ok(meta) if meta.is_dir() => Err(FsError::not_a_file(&self.from)),
            Ok(_) => Ok(()),
            Err(error) => Err(FsError::io(Op::Stat, &self.from, error)),
        }
    }

    fn copy_step(&self, replace: bool) -> Step {
        Step::CopyFile {
            from: self.from.clone(),
            to: self.to.clone(),
            replace,
        }
    }
}

impl sealed::Sealed for Copy {}

impl Operation for Copy {
    type Output = WriteOutcome;

    fn plan(&self, _fs: &Fs) -> Result<Plan, FsError> {
        self.check_source()?;
        guard_source(&self.from, &self.to, &self.overwrite)?;
        plan_target(&self.to, &self.overwrite, self.parents, |replace| {
            self.copy_step(replace)
        })
        .map(Plan::from)
    }

    fn finish(&self, plan: &Plan, _report: Report) -> WriteOutcome {
        write_outcome(plan, &self.to)
    }
}

// Keeps the compiler honest about unused imports if a helper above is removed.
#[allow(dead_code)]
fn _types(_: &Path, _: io::ErrorKind) {}
