use std::path::Path;

use crate::error::Result;

/// A group of children (directories and files) that lives inside a `Dir<T>`.
///
/// This trait is what lets a struct be used as `Dir<T>`. It is implemented by
/// `#[derive(Layout)]` and is not meant to be implemented by hand. The unit
/// type `()` is the empty layout, which is why a plain `Dir` is a `Dir<()>`.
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
