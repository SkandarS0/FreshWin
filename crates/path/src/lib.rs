//! Windows component validation and normalized absolute paths.
//!
//! [`validate_component`] checks names that will be created. [`AbsPath`] represents
//! an absolute path normalized for use with Windows filesystem APIs.

#![warn(missing_docs)]

mod error;
mod name;

#[cfg(windows)]
mod abs;
#[cfg(windows)]
mod compare;

#[cfg(windows)]
pub use abs::AbsPath;
pub use error::PathError;
pub use name::{NameError, validate_component};
