use std::{io, path::PathBuf};
use thiserror::Error;

pub(crate) type Result<T, E = LayoutError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LayoutError {
    #[error("failed to create directory `{}`", .path.display())]
    CreateDir { path: PathBuf, source: io::Error },

    #[error("failed to write file `{}`", .path.display())]
    WriteFile { path: PathBuf, source: io::Error },

    #[error("`{}` exists but is not a directory", .path.display())]
    NotADirectory { path: PathBuf },

    #[error("`{}` exists but is not a file", .path.display())]
    NotAFile { path: PathBuf },
}
