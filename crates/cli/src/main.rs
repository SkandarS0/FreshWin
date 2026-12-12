//! The `fwin` command-line tool.
//!
//! - `cli` defines the top-level parser and the `Command` trait.
//! - `commands` holds one module per command or command group.
//! - `layout` declares the folder structures fwin creates.

#[cfg(not(windows))]
compile_error!("fwin only supports Windows");

use crate::cli::{Cli, Command};
use clap::Parser;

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
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Parses the command line and runs the chosen command.
fn try_main() -> anyhow::Result<()> {
    let Cli {
        ref root_args,
        root_branch,
    } = Cli::parse();

    let home = Home::resolve(root_args.home.as_deref())?;

    root_branch.run(RootBranchContext { root_args, home })?;
    Ok(())
}
