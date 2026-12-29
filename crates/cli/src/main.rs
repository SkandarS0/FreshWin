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

use crate::commands::{RootBranch, RootBranchArgs, RootBranchContext, RootBranchError};
use crate::home::Home;
use fwin_config::ConfigError;
use fwin_fs::{EntryKind, FsError, RecoveryReport, RollbackFailure, TransactionError};
use std::{io, process::ExitCode};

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
    let message = format!("error: {error}");
    let mut details = Vec::new();
    for cause in error.chain() {
        if let Some(filesystem) = cause.downcast_ref::<FsError>() {
            append_fs_details(filesystem, &message, &mut details);
        }
        if let Some(config) = cause.downcast_ref::<ConfigError>() {
            match config.root() {
                ConfigError::Read(error)
                | ConfigError::Write(error)
                | ConfigError::Transaction(error) => {
                    append_fs_details(error, &message, &mut details);
                }
                _ => {}
            }
        }
        if let Some(transaction) = cause.downcast_ref::<TransactionError<ConfigError>>()
            && let Some(rollback) = &transaction.rollback
        {
            append_fs_details(rollback, &message, &mut details);
        }
        if let Some(root_error) = cause.downcast_ref::<RootBranchError>() {
            root_error.visit_fs_errors(|error| append_fs_details(error, &message, &mut details));
        }
        if let Some(source) = cause.downcast_ref::<io::Error>() {
            push_detail(format!("  caused by: {source}"), &message, &mut details);
        }
    }
    if details.is_empty() {
        message
    } else {
        format!("{message}\n{}", details.join("\n"))
    }
}

fn append_fs_details(error: &FsError, message: &str, details: &mut Vec<String>) {
    match error {
        FsError::Io { source, .. } | FsError::Transfer { source, .. } => {
            push_detail(format!("  caused by: {source}"), message, details);
        }
        FsError::RecoveryRequired { failures } => append_failures(failures, message, details),
        FsError::RollbackFailed {
            cause,
            failures,
            journal,
        } => {
            push_detail(format!("  journal retained at {journal}"), message, details);
            append_failures(failures, message, details);
            append_fs_details(cause, message, details);
        }
        FsError::CommitUncertain { cause, journal } => {
            push_detail(format!("  journal retained at {journal}"), message, details);
            append_fs_details(cause, message, details);
        }
        _ => {}
    }
}

fn append_failures(failures: &[RollbackFailure], message: &str, details: &mut Vec<String>) {
    for failure in failures {
        push_detail(
            format!("  {}: {}", failure.path, failure.reason),
            message,
            details,
        );
    }
}

fn push_detail(detail: String, message: &str, details: &mut Vec<String>) {
    let detail_text = detail.trim();
    let visible_text = detail_text
        .strip_prefix("caused by: ")
        .unwrap_or(detail_text);
    if !message.contains(detail_text)
        && !message.contains(visible_text)
        && !details.contains(&detail)
    {
        details.push(detail);
    }
}

fn report_recovery(report: RecoveryReport, quiet: bool) -> Result<(), FsError> {
    if !quiet {
        eprintln!(
            "Recovered journals: rolled back {}, rolled forward {}",
            report.rolled_back, report.rolled_forward
        );
    }
    for path in report.leftovers {
        eprintln!("warning: recovery left {path} for later cleanup");
    }
    if report.failed.is_empty() {
        Ok(())
    } else {
        Err(FsError::RecoveryRequired {
            failures: report.failed,
        })
    }
}

fn recover_before_command(
    root_args: &RootBranchArgs,
    root_branch: &RootBranch,
    home: &Home,
    fs: &fwin_fs::Fs,
) -> anyhow::Result<()> {
    if root_args.dry_run || !matches!(root_branch, RootBranch::Init(_) | RootBranch::New(_)) {
        return Ok(());
    }
    let journal_dir = home.path().join(".fwin")?.join("journal")?;
    if fwin_fs::entry_kind(journal_dir.as_path())? != Some(EntryKind::Dir) {
        return Ok(());
    }
    report_recovery(fs.recover()?, root_args.quiet)?;
    Ok(())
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
        .dry_run(root_args.dry_run)
        .cancel_token(cancel_token.clone());
    fwin_win32::set_interrupt_handler(move |_| cancel_token.cancel())?;

    recover_before_command(root_args, &root_branch, &home, &fs)?;

    root_branch.run(RootBranchContext {
        root_args,
        home,
        fs,
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{error::Error, io};

    use super::format_cli_error;
    use fwin_config::ConfigError;
    use fwin_fs::{FsError, Op, RollbackFailure, TransactionError};
    use fwin_path::AbsPath;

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

    #[test]
    fn os_cause_already_in_the_top_message_is_not_repeated() {
        let error = anyhow::Error::new(io::Error::other("cause already visible"));

        assert_eq!(format_cli_error(&error), "error: cause already visible");
    }

    #[test]
    fn config_error_includes_the_filesystem_os_cause() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let path = AbsPath::new(temp.path())?;
        let error = anyhow::Error::new(TransactionError {
            error: ConfigError::Write(FsError::Io {
                op: Op::Read,
                path,
                source: io::Error::new(io::ErrorKind::PermissionDenied, "system denied access"),
            }),
            rollback: None,
        });

        let formatted = format_cli_error(&error);
        assert!(formatted.contains("caused by: system denied access"));
        assert_eq!(formatted.matches("failed to write config").count(), 1);
        Ok(())
    }

    #[test]
    fn rollback_and_recovery_failures_include_paths_reasons_and_journal()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let failure_path = AbsPath::new(temp.path().join("blocked-item"))?;
        let second_failure_path = AbsPath::new(temp.path().join("blocked-second-item"))?;
        let journal = AbsPath::new(temp.path().join("retained.journal"))?;
        let rollback_error = FsError::RollbackFailed {
            cause: Box::new(FsError::Cancelled),
            failures: vec![
                RollbackFailure {
                    path: failure_path.clone(),
                    reason: "item could not be restored".to_owned(),
                },
                RollbackFailure {
                    path: second_failure_path.clone(),
                    reason: "second item could not be restored".to_owned(),
                },
            ],
            journal: journal.clone(),
        };
        let transaction_error = anyhow::Error::new(TransactionError {
            error: ConfigError::Transaction(FsError::Cancelled),
            rollback: Some(rollback_error),
        });

        let formatted = format_cli_error(&transaction_error);
        assert!(formatted.contains(&failure_path.to_string()));
        assert!(formatted.contains("item could not be restored"));
        assert!(formatted.contains(&second_failure_path.to_string()));
        assert!(formatted.contains("second item could not be restored"));
        assert!(formatted.contains(&journal.to_string()));
        assert_eq!(formatted.matches("journal retained at").count(), 1);

        let recovery_error = anyhow::Error::new(FsError::RecoveryRequired {
            failures: vec![
                RollbackFailure {
                    path: failure_path.clone(),
                    reason: "journal could not be recovered".to_owned(),
                },
                RollbackFailure {
                    path: second_failure_path.clone(),
                    reason: "second journal could not be recovered".to_owned(),
                },
            ],
        });
        let formatted = format_cli_error(&recovery_error);
        assert!(formatted.contains(&failure_path.to_string()));
        assert!(formatted.contains("journal could not be recovered"));
        assert!(formatted.contains(&second_failure_path.to_string()));
        assert!(formatted.contains("second journal could not be recovered"));
        Ok(())
    }
}
