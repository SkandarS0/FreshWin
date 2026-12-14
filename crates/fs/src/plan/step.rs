use crate::Content;
use std::path::Path;
use std::{fmt, path::PathBuf};

/// One primitive change to the disk. Operations plan into lists of these.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// Ensure a directory exists, creating missing parents. Idempotent.
    CreateDir {
        /// The directory.
        path: PathBuf,
    },
    /// Write a file. The parent directory must already exist (an earlier
    /// `CreateDir` step makes sure of that).
    WriteFile {
        /// The file.
        path: PathBuf,
        /// What to write.
        content: Content,
        /// `false`: the file must not exist, and a file that appears after
        /// planning is an error. `true`: replace it atomically.
        replace: bool,
    },
    /// Copy one file's content. The parent of `to` must already exist.
    CopyFile {
        /// The source, which must be a file.
        from: PathBuf,
        /// The destination.
        to: PathBuf,
        /// `false`: `to` must not exist, checked atomically. `true`: replace
        /// it atomically.
        replace: bool,
    },
    /// Remove a file, or a symlink or junction itself (never what it points
    /// to). A path that is already gone counts as done.
    RemoveFile {
        /// The file or link.
        path: PathBuf,
    },
    /// Remove a directory and everything below it. Links inside it are
    /// removed, never followed. A path that is already gone counts as done.
    RemoveTree {
        /// The directory.
        path: PathBuf,
    },
    /// Move a file, directory or link. The parent of `to` must already
    /// exist. Across volumes, a file is copied, checked and then removed
    /// from the source; anything else fails there.
    Rename {
        /// The source.
        from: PathBuf,
        /// The destination.
        to: PathBuf,
        /// `false`: `to` must not exist (checked just before the move, not
        /// atomically). `true`: replace an existing file.
        replace: bool,
    },
}

impl Step {
    pub(crate) fn modified(&self) -> Vec<&Path> {
        match self {
            Self::CreateDir { path } | Self::WriteFile { path, .. } => vec![path.as_path()],
            Self::CopyFile { to, .. } | Self::Rename { to, .. } => vec![to.as_path()],
            Self::RemoveFile { .. } | Self::RemoveTree { .. } => Vec::new(),
        }
    }

    pub(crate) fn removes(&self) -> Option<&Path> {
        match self {
            Self::RemoveFile { path } | Self::RemoveTree { path } => Some(path.as_path()),
            Self::Rename { from, .. } => Some(from.as_path()),
            _ => None,
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateDir { path } => write!(f, "create directory `{}`", path.display()),
            Self::WriteFile {
                path,
                content,
                replace,
            } => {
                let verb = if *replace { "replace" } else { "create" };
                write!(f, "{verb} `{}` ({} bytes)", path.display(), content.len())
            }
            Self::CopyFile { from, to, replace } => {
                let verb = if *replace { "copy over" } else { "copy" };
                write!(f, "{verb} `{}` to `{}`", from.display(), to.display())
            }
            Self::RemoveFile { path } => write!(f, "remove `{}`", path.display()),
            Self::RemoveTree { path } => write!(f, "remove tree `{}`", path.display()),
            Self::Rename { from, to, replace } => {
                let verb = if *replace { "move over" } else { "move" };
                write!(f, "{verb} `{}` to `{}`", from.display(), to.display())
            }
        }
    }
}
