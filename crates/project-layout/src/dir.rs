use std::{
    ffi::OsStr,
    fmt,
    ops::Deref,
    path::{Path, PathBuf},
};

use crate::layout::Layout;

/// A path declared in a layout, ordered with directories before their children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A directory that should be created.
    Dir(PathBuf),
    /// A seeded file that should be written.
    File {
        /// The file's path.
        path: PathBuf,
        /// The file's initial content.
        content: &'static str,
    },
}

/// A directory in a layout: its path, plus the children declared by `T`.
///
/// `Dir<T>` dereferences to `T`, so the children are plain fields. Given a
/// `Dir<Project>` called `project`, write `project.source` rather than
/// reaching through an accessor. A plain `Dir` is `Dir<()>`: a directory with
/// no declared children.
///
/// You get a `Dir` from the `at` constructor that `#[derive(Layout)]`
/// generates, or as a field of another layout. Building one only computes
/// paths; use [`entries`](Dir::entries) to describe its tree.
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

impl<T> AsRef<OsStr> for Dir<T> {
    fn as_ref(&self) -> &OsStr {
        self.path.as_os_str()
    }
}

impl<T> fmt::Display for Dir<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.path.display(), f)
    }
}

impl<T> Dir<T> {
    /// The directory's path, which is the root joined with the names of every
    /// directory above it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Joins `name` onto this directory's path, for a child that the layout
    /// does not declare, such as a project folder named by the user.
    ///
    /// The name is not checked. Validate input from users first, for example
    /// with `fwin-path`: a name like `..` leaves this directory, and an
    /// absolute name replaces the whole path.
    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.path.join(name)
    }

    /// Returns `true` if the path exists and is a directory.
    pub fn exists(&self) -> bool {
        self.path.is_dir()
    }

    /// Computes every declared entry below this directory, including itself.
    /// Directories appear before their children, in field declaration order.
    /// Files without seed content are omitted.
    pub fn entries(&self) -> Vec<Entry>
    where
        T: Layout,
    {
        let mut entries = Vec::new();
        self.append_entries(&mut entries);
        entries
    }

    /// Computes this directory and its children without touching the disk.
    ///
    /// Prefer the `at` constructor that `#[derive(Layout)]` generates.
    #[doc(hidden)]
    pub fn new(path: impl Into<PathBuf>) -> Self
    where
        T: Layout,
    {
        let path = path.into();
        let children = T::build(&path);
        Self { path, children }
    }

    pub(crate) fn append_entries(&self, entries: &mut Vec<Entry>)
    where
        T: Layout,
    {
        entries.push(Entry::Dir(self.path.clone()));
        self.children.append_entries(entries);
    }
}

impl<T> Deref for Dir<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.children
    }
}
