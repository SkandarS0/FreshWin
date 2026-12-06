use std::{
    fs,
    ops::Deref,
    path::{Path, PathBuf},
};

use crate::{
    error::{LayoutError, Result},
    layout::Layout,
};

/// A directory in a layout: its path plus the children declared by `T`.
///
/// Children are reached through `Deref`: with a `Dir<Project>` called
/// `project`, write `project.src` directly. A plain `Dir` is `Dir<()>`.
#[derive(Debug, Clone)]
pub struct Dir<T = ()> {
    path: PathBuf,
    children: T,
}

impl<T> AsRef<Path> for Dir<T> {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl<T> Dir<T> {
    /// The directory's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True if the path exists and is a directory.
    pub fn exists(&self) -> bool {
        self.path.is_dir()
    }

    /// Creates this directory only (and any missing parents).
    /// Fails if a file is in the way.
    pub fn create(&self) -> Result<()> {
        if self.path.is_file() {
            return Err(LayoutError::NotADirectory {
                path: self.path.clone(),
            });
        }

        fs::create_dir_all(&self.path).map_err(|source| LayoutError::CreateDir {
            path: self.path.clone(),
            source,
        })
    }
}

impl<T: Layout> Dir<T> {
    /// Computes every child path under `path`. Touches nothing on disk.
    ///
    /// Prefer the `at` constructor that `#[derive(Layout)]` generates.
    #[doc(hidden)]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let children = T::build(&path);
        Self { path, children }
    }

    /// Creates this directory and every child. Existing files are kept.
    pub fn create_all(&self) -> Result<()> {
        self.create_all_with(false)
    }

    /// Like `create_all`, but replaces seeded files that already exist.
    pub fn create_all_overwriting(&self) -> Result<()> {
        self.create_all_with(true)
    }

    pub(crate) fn create_all_with(&self, force: bool) -> Result<()> {
        self.create()?;
        self.children.create_children(force)
    }
}

impl<T> Deref for Dir<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.children
    }
}
