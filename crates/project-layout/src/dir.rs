use std::{
    fs,
    ops::Deref,
    path::{Path, PathBuf},
};

use crate::{
    error::{LayoutError, Result},
    layout::Layout,
};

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
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.is_dir()
    }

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

    pub fn create_all(&self) -> Result<()> {
        self.create_all_with(false)
    }

    pub fn force_create_all(&self) -> Result<()> {
        self.create_all_with(true)
    }

    #[doc(hidden)]
    pub fn create_all_with(&self, force: bool) -> Result<()> {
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
