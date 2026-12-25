//! Describe a project's directory tree as Rust types.
//!
//! A *layout* is a struct whose fields are the files and directories that
//! should exist under some root. Deriving `Layout` gives you typed paths
//! (`project.source.main.path()` instead of `root.join("Source").join("main.rs")`)
//! and an ordered description of the whole tree.
//!
//! # Example
//!
//! ```no_run
//! use fwin_project_layout::{Dir, File, Layout};
//!
//! #[derive(Layout)]
//! #[layout(rename_all = "PascalCase")]
//! struct Source {
//!     #[layout(name = "main.rs", content = "fn main() {}\n")]
//!     main: File,
//! }
//!
//! #[derive(Layout)]
//! #[layout(rename_all = "PascalCase")]
//! struct Project {
//!     #[layout(name = "project.toml", empty)]
//!     config: File,
//!     source: Dir<Source>,
//!     logs: Dir,
//! }
//!
//! # fn main() {
//! // Describing the layout only computes paths; the disk is untouched.
//! let project = Project::at("my-project");
//! assert!(!project.exists());
//!
//! // Entries are ordered with each directory before its children.
//! let entries = project.entries();
//! assert_eq!(entries.len(), 4);
//!
//! // Children are plain fields, because `Dir<T>` dereferences to `T`.
//! let main_rs = project.source.main.path();
//! # let _ = main_rs;
//! # }
//! ```
//!
//! # The pieces
//!
//! - [`Dir`] is a directory. `Dir` alone is an empty directory; `Dir<T>` is a
//!   directory whose children are described by the layout struct `T`.
//! - [`File`] is a file, optionally seeded with content.
//! - `#[derive(Layout)]` turns a struct of [`Dir`] and [`File`] fields into a
//!   layout and generates its `at` constructor. Its attributes are documented
//!   on the derive macro.
//! - [`Entry`] describes a directory or seeded file in the layout.
//!
//! # Using paths
//!
//! You rarely need `.path()`. A borrowed [`File`] or [`Dir`] can be passed
//! anywhere a path is accepted:
//!
//! ```no_run
//! # use fwin_project_layout::{Dir, File, Layout};
//! # #[derive(Layout)]
//! # struct Project { #[layout(empty)] config: File, logs: Dir }
//! # fn main() -> std::io::Result<()> {
//! let project = Project::at("my-project");
//!
//! // Anything that takes `impl AsRef<Path>` accepts `&File` and `&Dir`.
//! let text = std::fs::read_to_string(&project.config)?;
//! let backup = std::path::Path::new("backup").join(&project.logs);
//!
//! // Anything that takes `impl AsRef<OsStr>` does too.
//! std::process::Command::new("notepad").arg(&project.config).status()?;
//!
//! // Both implement `Display`, and `PathBuf::from(&x)` works through `AsRef<OsStr>`.
//! println!("config is at {}", project.config);
//! let owned = std::path::PathBuf::from(&project.logs);
//! # let _ = (text, backup, owned);
//! # Ok(())
//! # }
//! ```
//!
//! Pass a reference (`&project.config`), because the field cannot be moved
//! out of a [`Dir`]. For a child that the layout does not declare, such as a
//! folder named by the user, use [`Dir::join`].
//!
//! # Behavior
//!
//! - **Describing is free.** `Project::at(root)` and everything reachable from
//!   it only compute paths. Use [`Dir::entries`] to get the ordered entries.
//! - **Unseeded files are only tracked.** A [`File`] field with none of
//!   `content`, `content_file` or `empty` gives you its path, but it is omitted
//!   from entries. This is for files another part of your program writes.
//! - **Names are checked at compile time.** Every name must be a single path
//!   component that Windows can create, and two fields may not resolve to the
//!   same name when compared case-insensitively. A violation is a compile
//!   error that points at the field.

#![warn(missing_docs)]

mod dir;
mod file;
mod layout;

pub use dir::{Dir, Entry};
pub use file::File;
pub use layout::Layout;

pub use fwin_project_layout_derive::Layout;

/// Used by the code `#[derive(Layout)]` generates. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    use std::path::PathBuf;

    pub use crate::file::Seed;
    use crate::{Dir, Entry, File, Layout};

    pub fn new_file(path: PathBuf, seed: Seed) -> File {
        File::new(path, seed)
    }

    pub fn append_dir<T: Layout>(dir: &Dir<T>, entries: &mut Vec<Entry>) {
        dir.append_entries(entries);
    }

    pub fn append_file(file: &File, entries: &mut Vec<Entry>) {
        if let Seed::Content(content) = file.seed() {
            entries.push(Entry::File {
                path: file.path().to_path_buf(),
                content,
            });
        }
    }
}
