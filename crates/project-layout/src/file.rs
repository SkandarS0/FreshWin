use std::{
    ffi::OsStr,
    fmt,
    path::{Path, PathBuf},
};

/// Initial contents declared for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seed {
    /// No seed content; the layout only records where the file lives.
    #[default]
    Skip,
    /// Describe it with this content. An empty string describes an empty file.
    Content(&'static str),
}

/// A file in a layout: its path, and optionally the content it is created with.
///
/// What the layout does with the file is chosen with a `#[layout(...)]`
/// attribute on the field:
///
/// - `content = "..."` or `content_file = "path"`: the layout describes the
///   file with this content.
/// - `empty`: the layout describes an empty file.
/// - none of these: the layout only records where the file lives and never
///   includes it in [`Dir::entries`](crate::Dir::entries). Use this for files
///   that another part of your program writes.
///
/// A `File` is obtained as a field of a layout; it is not constructed
/// directly.
#[derive(Debug, Clone)]
pub struct File {
    path: PathBuf,
    seed: Seed,
}

impl AsRef<Path> for File {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<OsStr> for File {
    fn as_ref(&self) -> &OsStr {
        self.path.as_os_str()
    }
}

impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.path.display(), f)
    }
}

impl File {
    /// Used by `__private::new_file`; not part of the public API.
    pub(crate) fn new(path: impl Into<PathBuf>, seed: Seed) -> Self {
        Self {
            path: path.into(),
            seed,
        }
    }

    /// The file's path, which is the root joined with the names of every
    /// directory above it and the file's own name.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns `true` if the path exists and is a file.
    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    pub(crate) fn seed(&self) -> Seed {
        self.seed
    }
}
