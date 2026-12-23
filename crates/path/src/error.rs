use std::{io, path::PathBuf};

use crate::NameError;

/// Why an absolute path could not be created.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PathError {
    /// The input path is empty.
    #[error("The path is empty.")]
    Empty,
    /// The input path could not be resolved to an absolute path.
    #[error("The path {path:?} could not be resolved: {source}.")]
    Resolve {
        /// The path as given to the operation.
        path: PathBuf,
        /// The operating system error.
        #[source]
        source: io::Error,
    },
    /// The path uses a Win32 device namespace.
    #[error("The path {0:?} uses a device namespace.")]
    DeviceNamespace(PathBuf),
    /// The path uses an unsupported Windows prefix.
    #[error("The path {0:?} uses an unsupported prefix.")]
    UnsupportedPrefix(PathBuf),
    /// The path contains a dot or parent component in verbatim form.
    #[error("The path {0:?} is not normalized.")]
    NotNormalized(PathBuf),
    /// A path component contains a character that Windows does not allow.
    #[error("The path {path:?} contains an invalid component: {error}.")]
    InvalidComponent {
        /// The path as given to the operation.
        path: PathBuf,
        /// The component validation error.
        #[source]
        error: NameError,
    },
    /// A path passed to `join` is not relative.
    #[error("The path {0:?} is not relative.")]
    NotRelative(PathBuf),
    /// A root path cannot have a filename replaced.
    #[error("The root path {0:?} has no filename to replace.")]
    Root(PathBuf),
    /// The path exceeds the Windows UTF-16 path-length limit.
    #[error("The path {path:?} exceeds the maximum length of {max} UTF-16 code units.")]
    TooLong {
        /// The path as given to the operation.
        path: PathBuf,
        /// The maximum path length, in UTF-16 code units.
        max: usize,
    },
}
