use std::{fs, io, path::PathBuf};

use crate::{Fs, FsError, Op, Operation, Plan, RemoveOutcome, Report, Step};

use super::sealed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Tree,
}

/// Removes a file, or a directory with everything in it.
///
/// ```ignore
/// fs.run(Remove::file(&project.config))?;
/// fs.run(Remove::tree(&project.temp).missing_ok(true))?;
/// ```
///
/// Links are never followed: a symlink or junction is removed as itself,
/// whichever constructor is used, and a tree walk removes links inside it
/// without entering them. Read-only files are removed too. A path that does
/// not exist is an error unless [`missing_ok`](Self::missing_ok) is set.
#[derive(Debug, Clone)]
pub struct Remove {
    path: PathBuf,
    kind: Kind,
    missing_ok: bool,
}

impl Remove {
    /// Removes the file (or link) at `path`. A real directory is an error.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::new(path.into(), Kind::File)
    }

    /// Removes the directory at `path` and everything below it. A regular
    /// file is an error.
    pub fn tree(path: impl Into<PathBuf>) -> Self {
        Self::new(path.into(), Kind::Tree)
    }

    fn new(path: PathBuf, kind: Kind) -> Self {
        Self {
            path,
            kind,
            missing_ok: false,
        }
    }

    /// Whether a path that does not exist is fine (`Missing`) instead of an
    /// error.
    #[must_use]
    pub fn missing_ok(mut self, ok: bool) -> Self {
        self.missing_ok = ok;
        self
    }
}

impl sealed::Sealed for Remove {}

impl Operation for Remove {
    type Output = RemoveOutcome;

    fn plan(&self, _fs: &Fs) -> Result<Plan, FsError> {
        let path = self.path.as_path();

        // A drive root, `..` and the like have no name of their own.
        let absolute = std::path::absolute(path).map_err(|e| FsError::io(Op::Stat, path, e))?;
        if absolute.file_name().is_none() {
            return Err(FsError::Invalid {
                path: self.path.clone(),
                reason: "this path has no name of its own to remove".into(),
            });
        }

        let remove_file = || Step::RemoveFile {
            path: self.path.clone(),
        };
        let steps = match fs::symlink_metadata(path) {
            // A link is removed as itself, never followed.
            Ok(meta) if meta.file_type().is_symlink() => vec![remove_file()],
            Ok(meta) if meta.is_dir() => match self.kind {
                Kind::Tree => vec![Step::RemoveTree {
                    path: self.path.clone(),
                }],
                Kind::File => return Err(FsError::not_a_file(path)),
            },
            Ok(_) => match self.kind {
                Kind::File => vec![remove_file()],
                Kind::Tree => return Err(FsError::not_a_directory(path)),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if self.missing_ok {
                    Vec::new()
                } else {
                    return Err(FsError::io(Op::Stat, path, error));
                }
            }
            Err(error) => return Err(FsError::io(Op::Stat, path, error)),
        };
        Ok(Plan::from(steps))
    }

    fn finish(&self, plan: &Plan, report: Report) -> RemoveOutcome {
        if plan.is_empty() {
            RemoveOutcome::Missing
        } else {
            RemoveOutcome::Removed {
                files: report.removed_files,
                dirs: report.removed_dirs,
            }
        }
    }
}
