//! The folder an executor is limited to.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{FsError, Op, Plan};

#[derive(Debug, Clone)]
pub(super) struct Scope {
    root: PathBuf,
}

impl Scope {
    pub(super) fn new(root: &Path) -> Result<Self, FsError> {
        let root = resolve(root)?;
        if root.parent().is_none() {
            return Err(FsError::Invalid {
                path: root,
                reason: "a drive root is not a useful scope".into(),
            });
        }
        Ok(Self { root })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// Checks every path the plan changes before anything runs.
    pub(super) fn check(&self, plan: &Plan) -> Result<(), FsError> {
        for step in plan.steps() {
            if let Some(path) = step.removes() {
                let entry = resolve_entry(path)?;
                if entry == self.root {
                    return Err(FsError::Invalid {
                        path: path.to_path_buf(),
                        reason: "the folder this executor is limited to cannot be removed".into(),
                    });
                }
                if !entry.starts_with(&self.root) {
                    return Err(self.outside(path));
                }
            }
            for path in step.modified() {
                if !resolve(path)?.starts_with(&self.root) {
                    return Err(self.outside(path));
                }
            }
        }
        Ok(())
    }

    fn outside(&self, path: &Path) -> FsError {
        FsError::OutsideScope {
            path: path.to_path_buf(),
            scope: self.root.clone(),
        }
    }
}

/// Where `path` really leads, even if it does not exist yet: the canonical
/// form of its deepest existing ancestor (which follows symlinks and
/// junctions) followed by the missing names.
///
/// A `..` below a folder that does not exist cannot be resolved honestly, so
/// it is an error rather than a guess.
fn resolve(path: &Path) -> Result<PathBuf, FsError> {
    let absolute = std::path::absolute(path).map_err(|e| FsError::io(Op::Stat, path, e))?;
    let mut tail = Vec::new();
    let mut current = absolute.as_path();

    loop {
        match fs::canonicalize(current) {
            Ok(mut real) => {
                real.extend(tail.iter().rev().copied());
                return Ok(real);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match (current.file_name(), current.parent()) {
                    (Some(name), Some(parent)) => {
                        tail.push(name);
                        current = parent;
                    }
                    _ => {
                        return Err(FsError::Invalid {
                            path: path.to_path_buf(),
                            reason: "cannot tell where this path leads".into(),
                        });
                    }
                }
            }
            Err(error) => return Err(FsError::io(Op::Stat, current, error)),
        }
    }
}

/// Like [`resolve`], but a link in the last component is not followed: only
/// the parent is resolved. Removing a link removes the link, so where it
/// points does not matter.
fn resolve_entry(path: &Path) -> Result<PathBuf, FsError> {
    let absolute = std::path::absolute(path).map_err(|e| FsError::io(Op::Stat, path, e))?;
    match (absolute.file_name(), absolute.parent()) {
        (Some(name), Some(parent)) => Ok(resolve(parent)?.join(name)),
        _ => Err(FsError::Invalid {
            path: path.to_path_buf(),
            reason: "this path has no name of its own to remove".into(),
        }),
    }
}
