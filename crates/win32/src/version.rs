use std::mem::size_of;

use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{RtlNtStatusToDosError, STATUS_SUCCESS},
        System::SystemInformation::OSVERSIONINFOW,
    },
};

use crate::{MIN_SUPPORTED_BUILD, Win32Error};

/// A Windows version returned by `RtlGetVersion`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsVersion {
    /// The major version.
    pub major: u32,
    /// The minor version.
    pub minor: u32,
    /// The build number.
    pub build: u32,
}

/// Returns the actual Windows version without compatibility-manifest version virtualization.
///
/// # Errors
///
/// Returns an error when `RtlGetVersion` fails.
pub fn windows_version() -> Result<WindowsVersion, Win32Error> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` points to a writable, correctly sized version structure.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status != STATUS_SUCCESS {
        // SAFETY: `RtlNtStatusToDosError` accepts every NTSTATUS value.
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(Win32Error::from_code("RtlGetVersion", code));
    }
    Ok(WindowsVersion {
        major: info.dwMajorVersion,
        minor: info.dwMinorVersion,
        build: info.dwBuildNumber,
    })
}

const fn is_supported_build(build: u32) -> bool {
    build >= MIN_SUPPORTED_BUILD
}

/// Returns the Windows version when its build is supported.
///
/// # Errors
///
/// Returns [`Win32Error::UnsupportedBuild`] when the build is too old, or the underlying
/// version-query error.
pub fn require_supported_windows() -> Result<WindowsVersion, Win32Error> {
    let version = windows_version()?;
    if !is_supported_build(version.build) {
        return Err(Win32Error::UnsupportedBuild {
            found: version.build,
            required: MIN_SUPPORTED_BUILD,
        });
    }
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::is_supported_build;

    #[test]
    fn build_requirement_is_inclusive() {
        assert!(!is_supported_build(26_099));
        assert!(is_supported_build(26_100));
        assert!(is_supported_build(30_000));
    }
}
