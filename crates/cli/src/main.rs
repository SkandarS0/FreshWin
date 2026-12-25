//! The `fwin` command-line tool.
//!
//! - `cli` defines the top-level parser and the `Command` trait.
//! - `commands` holds one module per command or command group.
//! - `layout` declares the folder structures fwin creates.

#[cfg(not(windows))]
compile_error!("fwin only supports Windows");

use crate::cli::{Cli, Command};
use clap::Parser;
use fwin_fs::{CancelToken, Fs};

mod cli;
mod commands;
mod home;
mod layout;

use crate::commands::RootBranchContext;
use crate::home::Home;
use std::process::ExitCode;

/// Runs fwin and turns an error into a message on stderr and a failing exit
/// code.
fn main() -> ExitCode {
    match try_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", format_cli_error(&error));
            ExitCode::FAILURE
        }
    }
}

fn format_cli_error(error: &anyhow::Error) -> String {
    format!("error: {error}")
}

/// Parses the command line and runs the chosen command.
fn try_main() -> anyhow::Result<()> {
    let Cli {
        ref root_args,
        root_branch,
    } = Cli::parse();

    let home = Home::resolve(root_args.home.as_deref())?;
    let cancel_token = CancelToken::new();
    let journal_dir = home.path().join(".fwin")?.join("journal")?;
    let fs = Fs::new(journal_dir)?
        .scoped(home.path())?
        .cancel_token(cancel_token.clone());
    fwin_win32::set_interrupt_handler(move |_| cancel_token.cancel())?;

    root_branch.run(RootBranchContext {
        root_args,
        home,
        fs,
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::format_cli_error;
    use fwin_config::ConfigError;
    use fwin_fs::{FsError, TransactionError};

    #[test]
    fn transaction_error_is_not_repeated_in_cli_message() {
        let error = anyhow::Error::new(TransactionError {
            error: ConfigError::from(FsError::Cancelled),
            rollback: None,
        });

        assert_eq!(
            format_cli_error(&error),
            "error: filesystem transaction failed: the operation was cancelled"
        );
    }
}
