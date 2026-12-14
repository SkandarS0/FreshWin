use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{
    Backup, Content, Fs, FsError, Op, Operation, Overwrite, Plan, Report, Step, WriteOutcome,
    operation::sealed,
};

/// Creates a file with some content, by default failing if it exists.
///
/// ```ignore
/// let outcome = fs.run(
///     CreateFile::new(&path)
///         .content("version = 1\n")
///         .overwrite(Overwrite::Skip),
/// )?;
/// ```
///
/// Missing parent directories are created unless [`parents`](Self::parents)
/// says otherwise. Replacing is atomic: readers see the old content or the
/// new, never something in between.
#[derive(Debug, Clone)]
pub struct CreateFile {
    path: PathBuf,
    content: Content,
    overwrite: Overwrite,
    parents: bool,
}

impl CreateFile {
    /// An empty file at `path`. Fails if the path exists, and creates missing
    /// parent directories.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            content: Content::Empty,
            overwrite: Overwrite::Fail,
            parents: true,
        }
    }

    /// The content to write.
    #[must_use]
    pub fn content(mut self, content: impl Into<Content>) -> Self {
        self.content = content.into();
        self
    }

    /// What to do if the file already exists.
    #[must_use]
    pub fn overwrite(mut self, overwrite: Overwrite) -> Self {
        self.overwrite = overwrite;
        self
    }

    /// Whether to create missing parent directories (the default). When
    /// `false`, a missing parent makes the write fail.
    #[must_use]
    pub fn parents(mut self, create: bool) -> Self {
        self.parents = create;
        self
    }

    fn write_step(&self, replace: bool) -> Step {
        Step::WriteFile {
            path: self.path.clone(),
            content: self.content.clone(),
            replace,
        }
    }
    /// Copy the old file aside, then replace it atomically. Whatever happens
    /// between the two steps, the target holds the old or the new content.
    fn backup_steps(&self, backup: &Backup) -> Result<Vec<Step>, FsError> {
        let target = backup.target_for(&self.path)?;
        let replace = match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_dir() => return Err(FsError::not_a_file(&target)),
            Ok(_) => true, // an older backup of the same name is replaced
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(FsError::io(Op::Stat, &target, error)),
        };
        Ok(vec![
            Step::CopyFile {
                from: self.path.clone(),
                to: target,
                replace,
            },
            self.write_step(true),
        ])
    }
}

impl sealed::Sealed for CreateFile {}

impl Operation for CreateFile {
    type Output = WriteOutcome;

    fn plan(&self, _fs: &Fs) -> Result<Plan, FsError> {
        let path = self.path.as_path();

        // Only the target and its ancestors are inspected, never anything an
        // earlier step of this plan will create.
        let steps = match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => return Err(FsError::not_a_file(path)),
            Ok(_) => match &self.overwrite {
                Overwrite::Fail => return Err(FsError::already_exists(path)),
                Overwrite::Skip => Vec::new(),
                Overwrite::Replace => vec![self.write_step(true)],
                Overwrite::Backup(backup) => self.backup_steps(backup)?,
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut steps = Vec::new();
                if self.parents {
                    steps.extend(
                        missing_parents(path)?
                            .into_iter()
                            .map(|path| Step::CreateDir { path }),
                    );
                }
                steps.push(self.write_step(false));
                steps
            }
            Err(error) => return Err(FsError::io(Op::Stat, path, error)),
        };
        Ok(Plan::from(steps))
    }

    fn finish(&self, plan: &Plan, _report: Report) -> WriteOutcome {
        let backup = plan.steps().iter().find_map(|step| match step {
            Step::CopyFile { from, to, .. } if *from == self.path => Some(to.clone()),
            _ => None,
        });
        let replaced = plan
            .steps()
            .iter()
            .any(|step| matches!(step, Step::WriteFile { replace: true, .. }));

        if plan.is_empty() {
            WriteOutcome::Skipped
        } else if replaced {
            WriteOutcome::Replaced { backup }
        } else {
            WriteOutcome::Created
        }
    }
}

/// The ancestors of `path` that do not exist yet, outermost first.
///
/// # Errors
///
/// Fails if the nearest existing ancestor is a file, because nothing can be
/// created below it.
fn missing_parents(path: &Path) -> Result<Vec<PathBuf>, FsError> {
    let mut missing = Vec::new();
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        match fs::metadata(ancestor) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => return Err(FsError::not_a_directory(ancestor)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.to_path_buf());
            }
            Err(error) => return Err(FsError::io(Op::Stat, ancestor, error)),
        }
    }
    missing.reverse();
    Ok(missing)
}
