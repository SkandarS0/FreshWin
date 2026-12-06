use std::{io, path::PathBuf};
use thiserror::Error;

pub(crate) type Result<T, E = LayoutError> = std::result::Result<T, E>;

/// Why a layout could not be created.
///
/// Every variant carries the path that was being created, and the I/O errors
/// keep the operating system's error as their `source`. The enum is
/// `#[non_exhaustive]`: match it with a wildcard arm.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LayoutError {
    /// A directory could not be created, for example because of missing
    /// permissions or an invalid path.
    #[error("failed to create directory `{}`", .path.display())]
    CreateDir {
        /// The directory that could not be created.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },

    /// A file could not be created or written.
    ///
    /// If a new file fails midway, it is removed again. If an existing file
    /// was being overwritten, it was truncated before the write started, and
    /// it is left as it was at the point of failure: empty or partly written.
    /// The previous content is not restored.
    #[error("failed to write file `{}`", .path.display())]
    WriteFile {
        /// The file that could not be written.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },

    /// A directory was expected, but a file is in the way.
    #[error("`{}` exists but is not a directory", .path.display())]
    NotADirectory {
        /// The path that holds a file instead of a directory.
        path: PathBuf,
    },

    /// A file was expected, but a directory is in the way.
    #[error("`{}` exists but is not a file", .path.display())]
    NotAFile {
        /// The path that holds a directory instead of a file.
        path: PathBuf,
    },
}
