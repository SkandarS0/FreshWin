use std::path::Path;

use crate::error::Result;

/// A group of children (dirs and files) that lives inside a `Dir<T>`.
/// You never write this by hand: `#[derive(Layout)]` generates it.
pub trait Layout: Sized {
    /// Build every child node, with its full path, under `path`.
    #[doc(hidden)]
    fn build(path: &Path) -> Self;

    /// Create this group's children. Called by `Dir::create_all`
    /// and `Dir::create_all_overwriting`.
    #[doc(hidden)]
    fn create_children(&self, force: bool) -> Result<()>;
}

/// `()` is a group with no children, which makes a plain `Dir` just `Dir<()>`.
impl Layout for () {
    fn build(_path: &Path) -> Self {}

    fn create_children(&self, _force: bool) -> Result<()> {
        Ok(())
    }
}
