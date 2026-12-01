extern crate self as fwin_project_layout;

mod dir;
mod error;
mod file;
mod layout;

pub use dir::Dir;
pub use error::{LayoutError, Result};
pub use file::{File, Seed};
pub use layout::Layout;

// Re-export the derive macro. It has the same name as the trait above, which
// is allowed: traits and derive macros live in different namespaces, so
// `use fwin_project_layout::Layout;` brings in both at once (serde does this too).
pub use fwin_project_layout_derive::Layout;
