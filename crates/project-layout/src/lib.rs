//! Declare a project's directory tree as Rust types, then create it on disk.
//!
//! A *layout* is a struct whose fields are the files and directories that
//! should exist under some root. Deriving `Layout` gives you typed paths
//! (`project.source.main.path()` instead of `root.join("Source").join("main.rs")`)
//! and a single call that creates the whole tree.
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
//! # fn main() -> Result<(), fwin_project_layout::LayoutError> {
//! // Describing the layout only computes paths; the disk is untouched.
//! let project = Project::at("my-project");
//! assert!(!project.exists());
//!
//! // This creates `my-project`, `my-project/Source/main.rs`,
//! // `my-project/project.toml` and `my-project/Logs`.
//! project.create_all()?;
//!
//! // Children are plain fields, because `Dir<T>` dereferences to `T`.
//! let main_rs = project.source.main.path();
//! # let _ = main_rs;
//! # Ok(())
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
//! - [`LayoutError`] is returned when something cannot be created.
//!
//! # Behavior
//!
//! - **Describing is free.** `Project::at(root)` and everything reachable from
//!   it only compute paths. Nothing touches the disk until you call a
//!   `create` method.
//! - **Existing files are kept.** [`Dir::create_all`] skips files that already
//!   exist. [`Dir::create_all_overwriting`] replaces the ones that have seed
//!   content.
//! - **Unseeded files are only tracked.** A [`File`] field with none of
//!   `content`, `content_file` or `empty` gives you its path, but the layout
//!   never creates or touches it. This is for files another part of your
//!   program writes.
//! - **Creation is not transactional.** Creation stops at the first error, in
//!   field declaration order. Whatever was created before the error stays on
//!   disk.
//! - **Names are checked at compile time.** Every name must be a single path
//!   component that Windows can create, and two fields may not resolve to the
//!   same name when compared case-insensitively. A violation is a compile
//!   error that points at the field.

#![warn(missing_docs)]

//! Declare a project's directory tree as Rust types, then create it on disk.
//!
//! A *layout* is a struct whose fields are the files and directories that
//! should exist under some root. Deriving `Layout` gives you typed paths
//! (`project.source.main.path()` instead of `root.join("Source").join("main.rs")`)
//! and a single call that creates the whole tree.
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
//! # fn main() -> Result<(), fwin_project_layout::LayoutError> {
//! // Describing the layout only computes paths; the disk is untouched.
//! let project = Project::at("my-project");
//! assert!(!project.exists());
//!
//! // This creates `my-project`, `my-project/Source/main.rs`,
//! // `my-project/project.toml` and `my-project/Logs`.
//! project.create_all()?;
//!
//! // Children are plain fields, because `Dir<T>` dereferences to `T`.
//! let main_rs = project.source.main.path();
//! # let _ = main_rs;
//! # Ok(())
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
//! - [`LayoutError`] is returned when something cannot be created.
//!
//! # Behavior
//!
//! - **Describing is free.** `Project::at(root)` and everything reachable from
//!   it only compute paths. Nothing touches the disk until you call a
//!   `create` method.
//! - **Existing files are kept.** [`Dir::create_all`] skips files that already
//!   exist. [`Dir::create_all_overwriting`] replaces the ones that have seed
//!   content.
//! - **Unseeded files are only tracked.** A [`File`] field with none of
//!   `content`, `content_file` or `empty` gives you its path, but the layout
//!   never creates or touches it. This is for files another part of your
//!   program writes.
//! - **Creation is not transactional.** Creation stops at the first error, in
//!   field declaration order. Whatever was created before the error stays on
//!   disk. Replacing a file is not atomic either: a failed overwrite can leave
//!   the file empty or partly written.
//! - **Names are checked at compile time.** Every name must be a single path
//!   component that Windows can create, and two fields may not resolve to the
//!   same name when compared case-insensitively. A violation is a compile
//!   error that points at the field.

#![warn(missing_docs)]

//! Declare a project's directory tree as Rust types, then create it on disk.
//!
//! A *layout* is a struct whose fields are the files and directories that
//! should exist under some root. Deriving `Layout` gives you typed paths
//! (`project.source.main.path()` instead of `root.join("Source").join("main.rs")`)
//! and a single call that creates the whole tree.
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
//! # fn main() -> Result<(), fwin_project_layout::LayoutError> {
//! // Describing the layout only computes paths; the disk is untouched.
//! let project = Project::at("my-project");
//! assert!(!project.exists());
//!
//! // This creates `my-project`, `my-project/Source/main.rs`,
//! // `my-project/project.toml` and `my-project/Logs`.
//! project.create_all()?;
//!
//! // Children are plain fields, because `Dir<T>` dereferences to `T`.
//! let main_rs = project.source.main.path();
//! # let _ = main_rs;
//! # Ok(())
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
//! - [`LayoutError`] is returned when something cannot be created.
//!
//! # Behavior
//!
//! - **Describing is free.** `Project::at(root)` and everything reachable from
//!   it only compute paths. Nothing touches the disk until you call a
//!   `create` method.
//! - **Existing files are kept.** [`Dir::create_all`] skips files that already
//!   exist. [`Dir::create_all_overwriting`] replaces the ones that have seed
//!   content.
//! - **Unseeded files are only tracked.** A [`File`] field with none of
//!   `content`, `content_file` or `empty` gives you its path, but the layout
//!   never creates or touches it. This is for files another part of your
//!   program writes.
//! - **Creation is not transactional.** Creation stops at the first error, in
//!   field declaration order. Whatever was created before the error stays on
//!   disk. Replacing a file is not atomic either: a failed overwrite can leave
//!   the file empty or partly written.
//! - **Names are checked at compile time.** Every name must be a single path
//!   component that Windows can create, and two fields may not resolve to the
//!   same name when compared case-insensitively. A violation is a compile
//!   error that points at the field.

#![warn(missing_docs)]

mod dir;
mod error;
mod file;
mod layout;

pub use dir::Dir;
pub use error::LayoutError;
pub use file::File;
pub use layout::Layout;

pub use fwin_project_layout_derive::Layout;

/// Used by the code `#[derive(Layout)]` generates. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    use std::path::PathBuf;

    pub use crate::file::Seed;
    use crate::{Dir, File, Layout, LayoutError};

    pub fn new_file(path: PathBuf, seed: Seed) -> File {
        File::new(path, seed)
    }

    pub fn create_dir<T: Layout>(dir: &Dir<T>, force: bool) -> Result<(), LayoutError> {
        dir.create_all_with(force)
    }

    pub fn create_file(file: &File, force: bool) -> Result<(), LayoutError> {
        file.create_for_bulk(force)
    }
}
