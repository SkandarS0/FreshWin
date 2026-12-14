//! Filesystem helpers shared by the fwin crates.
//!
//! - [`name`]: one rule for "is this a safe single path component on
//!   Windows?", shared by the `#[derive(Layout)]` macro (checked at compile
//!   time) and the CLI (checked on user input).
//!
//! This crate must stay light on dependencies: the proc-macro crate depends
//! on it, so anything added here is compiled for every build of the macro,
//! and it must never depend on `fwin-project-layout` (dependency cycle).

#![warn(missing_docs)]

pub mod name;

pub use name::{NameError, validate_component};
