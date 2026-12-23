use fwin_win32::{Interrupt, Win32Error, set_interrupt_handler};

#[test]
fn handler_is_installed_at_most_once() -> Result<(), Box<dyn std::error::Error>> {
    set_interrupt_handler(|interrupt| match interrupt {
        Interrupt::CtrlC | Interrupt::CtrlBreak => {}
        _ => {}
    })?;
    assert!(matches!(
        set_interrupt_handler(|_| {}),
        Err(Win32Error::HandlerInstalled)
    ));
    Ok(())
}
