use std::io;

/// An error returned by a Win32 wrapper.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Win32Error {
    /// A Windows API call failed.
    #[error("{call} failed")]
    Os {
        /// The API call that failed.
        call: &'static str,
        /// The operating system error.
        #[source]
        source: io::Error,
    },
    /// An interrupt handler was already installed or installation was attempted before.
    #[error("an interrupt handler is already installed")]
    HandlerInstalled,
    /// The current Windows build is below the supported minimum.
    #[error("Windows build {found} is not supported; build {required} or newer is required")]
    UnsupportedBuild {
        /// The detected build number.
        found: u32,
        /// The required build number.
        required: u32,
    },
}

impl Win32Error {
    pub(crate) fn from_code(call: &'static str, code: u32) -> Self {
        Self::Os {
            call,
            source: io::Error::from_raw_os_error(code as i32),
        }
    }

    pub(crate) fn last_error(call: &'static str) -> Self {
        // SAFETY: `GetLastError` reads the calling thread's last-error value.
        Self::from_code(call, unsafe {
            windows_sys::Win32::Foundation::GetLastError()
        })
    }
}
