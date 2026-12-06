use std::{
    fs,
    ops::Deref,
    path::{Path, PathBuf},
};

use crate::{
    error::{LayoutError, Result},
    layout::Layout,
};

/// A directory in a layout: its path, plus the children declared by `T`.
///
/// `Dir<T>` dereferences to `T`, so the children are plain fields. Given a
/// `Dir<Project>` called `project`, write `project.source` rather than
/// reaching through an accessor. A plain `Dir` is `Dir<()>`: a directory with
/// no declared children.
///
/// You get a `Dir` from the `at` constructor that `#[derive(Layout)]`
/// generates, or as a field of another layout. Building one only computes
/// paths; use [`create`](Dir::create) or [`create_all`](Dir::create_all) to
/// touch the disk.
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
    /// The directory's path, which is the root joined with the names of every
    /// directory above it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns `true` if the path exists and is a directory.
    pub fn exists(&self) -> bool {
        self.path.is_dir()
    }

    /// Creates this directory, and any missing parents, but none of its
    /// children. Does nothing if the directory already exists.
    ///
    /// To create the children as well, use [`create_all`](Dir::create_all).
    ///
    /// # Errors
    ///
    /// - [`LayoutError::NotADirectory`] if a file is at this path.
    /// - [`LayoutError::CreateDir`] if the directory cannot be created.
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

    /// Creates this directory and everything declared below it, in field
    /// declaration order.
    ///
    /// Directories that already exist are left alone. Files that already
    /// exist are kept as they are, even if their content differs from the
    /// seed. Files without seed content are never created. To replace
    /// existing seeded files, use
    /// [`create_all_overwriting`](Dir::create_all_overwriting).
    ///
    /// # Errors
    ///
    /// Stops at the first failure and returns it. Anything created before the
    /// failure is not removed. See [`LayoutError`] for the possible errors.
    pub fn create_all(&self) -> Result<()> {
        self.create_all_with(false)
    }

    /// Like [`create_all`](Dir::create_all), but replaces the content of
    /// seeded files that already exist.
    ///
    /// Files without seed content are still never touched, so a file the
    /// layout only tracks can never be truncated by this call.
    ///
    /// # Errors
    ///
    /// Stops at the first failure and returns it. Anything created or
    /// replaced before the failure is not rolled back, and a file that was
    /// being replaced can be left empty or partly written (see
    /// [`File::create_overwriting`]).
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
