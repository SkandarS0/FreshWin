//! Versioned TOML config files for FreshWin.
//!
//! Every config file starts with a `version = N` number. Reading a file looks
//! at that field first, deserializes the matching `...V<N>` struct, and
//! upgrades it to the latest one with `From` impls. Writing always produces
//! the latest version.
//!
//! The [`Config`] trait provides the API; import it to use it:
//!
//! ```ignore
//! use fwin_config::{Config, app::AppConfig};
//! use fwin_fs::Fs;
//!
//! let fs = Fs::new(r"C:\fwin\journal")?;
//! let config = fs.transaction(|tx| {
//!     AppConfig::update(tx, r"C:\fwin\fwin.toml", |c| c.project("other"))
//! })?;
//! ```
//!
//! # Adding a version
//!
//! Say `AppConfigV1` is the latest and you want a V2:
//!
//! 1. Copy `app/v1.rs` to `app/v2.rs`, rename the struct to `AppConfigV2` and
//!    make your changes.
//! 2. Add `impl From<AppConfigV1> for AppConfigV2` in `v2.rs`.
//! 3. In `app/mod.rs`, add `mod v2;` and point the re-export at the new struct
//!    (`pub use v2::AppConfigV2 as AppConfig;`).
//! 4. In the `impl Config`, set `LATEST = 2`, migrate the old arm and add the
//!    new one:
//!
//! ```ignore
//! match version {
//!     1 => versioned::read::<AppConfigV1>(text, 1).map(Into::into),
//!     2 => versioned::read(text, 2),
//!     other => Err(ConfigError::UnknownVersion(other)),
//! }
//! ```
//!
//! For a V3, chain the impls on the older arms: `.map(AppConfigV2::from)
//! .map(AppConfigV3::from)` on the V1 arm, `.map(Into::into)` on the V2 arm.
//!
//! `src/tests.rs` has a complete two-version example.

mod config;
mod error;
mod versioned;

pub mod app;
pub mod project;

pub use config::Config;
pub use error::ConfigError;

#[cfg(test)]
mod tests;
