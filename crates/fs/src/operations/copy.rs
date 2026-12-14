use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{Fs, FsError, Op, Operation, Overwrite, Plan, Report, Step, WriteOutcome};

use super::{
    sealed,
    target::{plan_target, same_file, write_outcome},
};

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

    /// Replacing a file with itself would destroy it, and so would a backup
    /// that lands on the source.
    fn check_not_destroying_source(&self) -> Result<(), FsError> {
        if fs::symlink_metadata(&self.to).is_err() {
            return Ok(()); // no target yet, so nothing to clash with
        }
        let invalid = |reason: &str| FsError::Invalid {
            path: self.to.clone(),
            reason: reason.to_owned(),
        };

        if same_file(&self.from, &self.to)? {
            return Err(invalid("the source and the target are the same file"));
        }
        if let Overwrite::Backup(backup) = &self.overwrite {
            let backup_path = backup.target_for(&self.to)?;
            if same_file(&self.from, &backup_path)? {
                return Err(invalid("the backup would overwrite the source file"));
            }
        }
        Ok(())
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
        self.check_not_destroying_source()?;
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
