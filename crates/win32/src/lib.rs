//! Safe wrappers over the process-level Win32 calls used by FreshWin.

#![allow(unsafe_code)]
#![warn(missing_docs)]

#[cfg(not(windows))]
compile_error!("fwin-win32 only supports Windows");

mod console;
mod error;
mod token;
mod version;

pub use console::{Interrupt, set_interrupt_handler};
pub use error::Win32Error;
pub use token::{Privilege, enable_privilege, is_elevated, is_trusted_journal, protect_journal};
pub use version::{WindowsVersion, require_supported_windows, windows_version};

/// The first supported Windows build.
pub const MIN_SUPPORTED_BUILD: u32 = 26100;
