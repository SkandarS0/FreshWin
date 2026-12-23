use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

use windows_sys::Win32::{
    Foundation::TRUE,
    System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
};

use crate::Win32Error;

/// A console interrupt delivered to the installed callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Interrupt {
    /// Ctrl-C was pressed.
    CtrlC,
    /// Ctrl-Break was pressed.
    CtrlBreak,
}

static HANDLER: OnceLock<Box<dyn Fn(Interrupt) + Send + Sync>> = OnceLock::new();
static INSTALL_LOCK: Mutex<()> = Mutex::new(());
static PRESSES: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Invoke(Interrupt),
    PassThrough,
}

pub(crate) const fn decide(event: u32, earlier_presses: u32) -> Decision {
    match event {
        CTRL_C_EVENT if earlier_presses == 0 => Decision::Invoke(Interrupt::CtrlC),
        CTRL_BREAK_EVENT if earlier_presses == 0 => Decision::Invoke(Interrupt::CtrlBreak),
        CTRL_C_EVENT | CTRL_BREAK_EVENT => Decision::PassThrough,
        _ => Decision::PassThrough,
    }
}

/// Installs the process-wide console interrupt callback exactly once.
///
/// The callback runs on a Windows-created thread and should return quickly. The second
/// interrupt is passed to the next handler; other handlers or a console attachment change
/// can prevent the default termination behavior.
///
/// # Errors
///
/// Returns [`Win32Error::HandlerInstalled`] after any previous installation attempt, or the
/// Windows error if registration fails. A failed registration is not retried.
pub fn set_interrupt_handler<F>(handler: F) -> Result<(), Win32Error>
where
    F: Fn(Interrupt) + Send + Sync + 'static,
{
    let _guard = INSTALL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if HANDLER.get().is_some() {
        return Err(Win32Error::HandlerInstalled);
    }
    if HANDLER.set(Box::new(handler)).is_err() {
        return Err(Win32Error::HandlerInstalled);
    }
    // SAFETY: `console_handler` has the required system ABI and remains installed for process life.
    let result = unsafe { SetConsoleCtrlHandler(Some(console_handler), 1) };
    if result == 0 {
        return Err(Win32Error::last_error("SetConsoleCtrlHandler"));
    }
    Ok(())
}

// SAFETY: Windows supplies an event code and panics are contained before returning to Windows.
unsafe extern "system" fn console_handler(event: u32) -> i32 {
    match catch_unwind(AssertUnwindSafe(|| {
        if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
            return 0;
        }
        let earlier_presses = PRESSES.fetch_add(1, Ordering::SeqCst);
        match decide(event, earlier_presses) {
            Decision::Invoke(interrupt) => {
                if let Some(handler) = HANDLER.get() {
                    handler(interrupt);
                }
                TRUE
            }
            Decision::PassThrough => 0,
        }
    })) {
        Ok(result) => result,
        Err(payload) => {
            std::mem::forget(payload);
            TRUE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Decision, decide};
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    };

    #[test]
    fn every_console_event_obeys_first_and_later_press_rules() {
        for earlier in 0..=2 {
            assert_eq!(
                decide(CTRL_C_EVENT, earlier),
                if earlier == 0 {
                    Decision::Invoke(super::Interrupt::CtrlC)
                } else {
                    Decision::PassThrough
                }
            );
            assert_eq!(
                decide(CTRL_BREAK_EVENT, earlier),
                if earlier == 0 {
                    Decision::Invoke(super::Interrupt::CtrlBreak)
                } else {
                    Decision::PassThrough
                }
            );
            for event in [
                CTRL_CLOSE_EVENT,
                CTRL_LOGOFF_EVENT,
                CTRL_SHUTDOWN_EVENT,
                u32::MAX,
            ] {
                assert_eq!(decide(event, earlier), Decision::PassThrough);
            }
        }
    }

    #[test]
    fn callback_panics_are_contained_and_non_interrupts_do_not_count() {
        assert!(super::HANDLER.set(Box::new(|_| panic!("callback"))).is_ok());
        // SAFETY: The callback accepts every event code and never unwinds.
        unsafe {
            assert_eq!(super::console_handler(CTRL_CLOSE_EVENT), 0);
            assert_eq!(super::console_handler(CTRL_C_EVENT), 1);
            assert_eq!(super::console_handler(CTRL_BREAK_EVENT), 0);
        }
    }
}
