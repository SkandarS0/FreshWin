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
