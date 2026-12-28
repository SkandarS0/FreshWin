use std::{io, thread, time::Duration};

use crate::CancelToken;

/// Retry configuration for transient sharing and access errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Total number of attempts, including the first attempt.
    pub attempts: u32,
    /// Delay before the first retry.
    pub initial_delay: Duration,
    /// Maximum delay between attempts.
    pub max_delay: Duration,
}

impl RetryPolicy {
    /// A policy that makes one attempt and never waits.
    pub const NONE: Self = Self {
        attempts: 1,
        initial_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
    };
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            attempts: 6,
            initial_delay: Duration::from_millis(25),
            max_delay: Duration::from_millis(800),
        }
    }
}

pub(crate) enum RetryError {
    Cancelled,
    Io(io::Error),
}

pub(crate) fn into_io(error: RetryError) -> io::Error {
    match error {
        RetryError::Cancelled => io::Error::new(io::ErrorKind::Interrupted, "retry cancelled"),
        RetryError::Io(error) => error,
    }
}

pub(crate) fn run<T>(
    policy: RetryPolicy,
    cancel: Option<&CancelToken>,
    directory_removal: bool,
    operation: impl FnMut() -> io::Result<T>,
) -> Result<T, RetryError> {
    run_with_callback(policy, cancel, directory_removal, |_| {}, operation)
}

pub(crate) fn run_with_callback<T>(
    policy: RetryPolicy,
    cancel: Option<&CancelToken>,
    directory_removal: bool,
    mut on_retry: impl FnMut(u32),
    mut operation: impl FnMut() -> io::Result<T>,
) -> Result<T, RetryError> {
    let attempts = policy.attempts.max(1);
    let mut delay = policy.initial_delay.min(policy.max_delay);
    for attempt in 0..attempts {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(RetryError::Cancelled);
        }
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if attempt + 1 < attempts && retryable(&error, directory_removal) => {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    return Err(RetryError::Cancelled);
                }
                on_retry(attempt.saturating_add(2));
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    return Err(RetryError::Cancelled);
                }
                delay = delay.saturating_mul(2).min(policy.max_delay);
            }
            Err(error) => return Err(RetryError::Io(error)),
        }
    }
    Err(RetryError::Io(io::Error::other(
        "retry policy made no attempt",
    )))
}

fn retryable(error: &io::Error, directory_removal: bool) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33 | 1224))
        || directory_removal && error.raw_os_error() == Some(145)
}
