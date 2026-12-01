extern crate self as fwin_project_layout;

mod dir;
mod error;
mod file;
mod layout;

pub use dir::Dir;
pub use error::{LayoutError, Result};
pub use file::{File, Seed};
pub use layout::Layout;

pub use fwin_project_layout_derive::Layout;
