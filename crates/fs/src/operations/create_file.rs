use std::path::PathBuf;

use crate::{Content, Fs, FsError, Operation, Overwrite, Plan, Report, Step, WriteOutcome};

use super::{
    sealed,
    target::{plan_target, write_outcome},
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
}

impl sealed::Sealed for CreateFile {}

impl Operation for CreateFile {
    type Output = WriteOutcome;

    fn plan(&self, _fs: &Fs) -> Result<Plan, FsError> {
        plan_target(&self.path, &self.overwrite, self.parents, |replace| {
            Step::WriteFile {
                path: self.path.clone(),
                content: self.content.clone(),
                replace,
            }
        })
        .map(Plan::from)
    }

    fn finish(&self, plan: &Plan, _report: Report) -> WriteOutcome {
        write_outcome(plan, &self.path)
    }
}
