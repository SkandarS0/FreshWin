//! Versioned config files for FreshWin.
//!
//! Every config file carries a `version = "N"` string. Reading a file looks at
//! that field first, deserializes the matching `...V<N>` struct, and upgrades
//! it to the latest one with `From` impls. Writing always produces the latest
//! version.
//!
//! TOML is the default format; JSON is opt-in through [`FileFormat`]:
//!
//! ```ignore
//! let config = AppConfig::read(path)?;                 // TOML
//! config.write_as(path, FileFormat::Json)?;            // JSON
//! AppConfig::update(path, |c| c.project = "other".into())?; // read, edit, write back
//! ```
//!
//! # Adding a version
//!
//! Say `AppConfigV1` is the latest and you want a V2:
//!
//! 1. Copy `app/v1.rs` to `app/v2.rs`, rename the struct to `AppConfigV2` and
//!    make your changes.
//! 2. Add `impl From<AppConfigV1> for AppConfigV2` in `v2.rs`.
//! 3. In `app/mod.rs`, add `mod v2;`, point the re-export at the new struct
//!    (`pub use v2::AppConfigV2 as AppConfig;`) and set `LATEST = 2`.
//! 4. In `AppConfig::parse`, migrate the old arm and add the new one:
//!
//! ```ignore
//! match versioned::peek_version(text, format, LATEST)? {
//!     1 => versioned::read::<AppConfigV1>(text, format, 1).map(Into::into),
//!     2 => versioned::read(text, format, 2),
//!     other => Err(ConfigError::UnknownVersion(other)),
//! }
//! ```
//!
//! For a V3, chain the impls on the older arms: `.map(AppConfigV2::from)
//! .map(AppConfigV3::from)` on the V1 arm, `.map(Into::into)` on the V2 arm.
//!
//! `render` and `write` need no change, they follow `LATEST`. `src/tests.rs`
//! has a complete two-version example.

mod error;
mod file;
mod format;
mod versioned;

pub mod app;
pub mod project;

pub use error::{ConfigError, FormatError};
pub use format::FileFormat;

#[cfg(test)]
mod tests;
