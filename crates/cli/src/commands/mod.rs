use crate::cli::Command;
use crate::commands::init::{InitCommandArgs, InitCommandError};
use crate::commands::new::{NewCommandArgs, NewCommandError};
use crate::commands::r#where::{WhereCommandArgs, WhereCommandError};
use crate::home::Home;
use fwin_config::ConfigError;
use fwin_fs::{Fs, FsError, Report};
use std::path::PathBuf;

mod init;
mod new;
mod r#where;

/// The commands of `fwin`.
#[derive(Debug, clap::Subcommand)]
pub enum RootBranch {
    /// Create a new project
    ///
    /// Creates the project folder `<HOME>/Projects/<PROJECT_NAME>` with its
    /// standard sub-folders. See `fwin --help` for how HOME is chosen.
    /// The layout is shown below.
    #[command(after_long_help = new::AFTER_LONG_HELP)]
    New(NewCommandArgs),

    /// Initialize the fwin home directory
    ///
    /// Creates `fwin.toml` in the home directory, and the directory itself
    /// if needed. Safe to run again. `fwin new` does this automatically the
    /// first time, so you only need `init` to set up a home without creating
    /// a project. To initialize the current directory, use
    /// `fwin --home . init`.
    Init(InitCommandArgs),

    /// Show the home directory
    ///
    /// Prints the directory fwin is using and, on stderr, how it was chosen
    /// (--home, FWIN_HOME, a fwin.toml found above the current directory, or
    /// the default location). Creates nothing.
    Where(WhereCommandArgs),
}

/// Why a top-level command failed.
#[allow(clippy::enum_variant_names)]
#[derive(Debug, thiserror::Error)]
pub enum RootBranchError {
    /// `fwin new` failed.
    #[error(transparent)]
    NewCommand(#[from] NewCommandError),
    /// `fwin init` failed.
    #[error(transparent)]
    InitCommand(#[from] InitCommandError),
    /// `fwin where` failed.
    #[error(transparent)]
    WhereCommand(#[from] WhereCommandError),
}

impl RootBranchError {
    pub(crate) fn visit_fs_errors(&self, mut visit: impl FnMut(&FsError)) {
        fn visit_config_error(error: &ConfigError, visit: &mut impl FnMut(&FsError)) {
            match error.root() {
                ConfigError::Read(error)
                | ConfigError::Write(error)
                | ConfigError::Transaction(error) => visit(error),
                _ => {}
            }
        }

        match self {
            Self::NewCommand(NewCommandError::Filesystem(error))
            | Self::InitCommand(InitCommandError::Filesystem(error)) => visit(error),
            Self::NewCommand(NewCommandError::Transaction(error)) => {
                visit_config_error(&error.error, &mut visit);
                if let Some(rollback) = &error.rollback {
                    visit(rollback);
                }
            }
            Self::InitCommand(InitCommandError::Transaction(error)) => {
                visit_config_error(&error.error, &mut visit);
                if let Some(rollback) = &error.rollback {
                    visit(rollback);
                }
            }
            Self::NewCommand(NewCommandError::Path(_)) | Self::WhereCommand(_) => {}
        }
    }
}

/// Options that apply to every command.
#[derive(Debug, clap::Args)]
pub struct RootBranchArgs {
    /// Root directory for fwin data
    ///
    /// fwin keeps its settings (`fwin.toml`) and all of its projects
    /// (`Projects/`) here. The directory is the first of: this flag, the
    /// FWIN_HOME environment variable, the nearest directory (from the
    /// current one upwards) that contains `fwin.toml`, or
    /// `%USERPROFILE%\fwin`. Run `fwin where` to see which one is in use.
    #[arg(
        long,
        value_name = "DIR",
        global = true,
        help_heading = "Global Options"
    )]
    pub home: Option<PathBuf>,

    /// Preview changes without writing to disk
    #[arg(
        long,
        default_value_t = false,
        global = true,
        help_heading = "Global Options"
    )]
    pub dry_run: bool,

    /// Suppress informational messages and previews
    ///
    /// Errors, warnings, and the result of a command (the project folder for
    /// `new`, the home directory for `where`) are still printed.
    #[arg(
        short,
        long,
        default_value_t = false,
        global = true,
        help_heading = "Global Options"
    )]
    pub quiet: bool,
}

pub fn print_report(report: Report, quiet: bool) {
    if !quiet {
        for change in report.changes {
            if report.dry_run {
                eprintln!("Would {change}");
            } else {
                eprintln!("{change}");
            }
        }
    }
    for path in report.leftovers {
        eprintln!("warning: could not clean up {path}");
    }
}

pub struct RootBranchContext<'a> {
    pub root_args: &'a RootBranchArgs,
    pub home: Home,
    pub fs: Fs,
}

/// Dispatches to the chosen command, passing the global options down.
impl Command for RootBranch {
    type Context<'a> = RootBranchContext<'a>;
    type Error = RootBranchError;

    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error> {
        match self {
            RootBranch::New(new_args) => Ok(new_args.run(ctx)?),
            RootBranch::Init(init_args) => Ok(init_args.run(ctx)?),
            RootBranch::Where(where_args) => Ok(where_args.run(ctx)?),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use fwin_config::ConfigError;
    use fwin_fs::{FsError, RollbackFailure, TransactionError};
    use fwin_path::AbsPath;

    use super::{InitCommandError, NewCommandError, RootBranchError};

    #[test]
    fn wrapped_command_errors_keep_rollback_and_recovery_details() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let failure_path = AbsPath::new(temp.path().join("blocked-item"))?;
        let journal = AbsPath::new(temp.path().join("retained.journal"))?;
        let rollback_error = anyhow::Error::new(RootBranchError::InitCommand(
            InitCommandError::Transaction(TransactionError {
                error: ConfigError::Transaction(FsError::Cancelled),
                rollback: Some(FsError::RollbackFailed {
                    cause: Box::new(FsError::Cancelled),
                    failures: vec![RollbackFailure {
                        path: failure_path.clone(),
                        reason: "could not restore item".to_owned(),
                    }],
                    journal: journal.clone(),
                }),
            }),
        ));
        let formatted = crate::format_cli_error(&rollback_error);
        assert!(formatted.contains(&failure_path.to_string()));
        assert!(formatted.contains("could not restore item"));
        assert!(formatted.contains(&journal.to_string()));

        let recovery_error = anyhow::Error::new(RootBranchError::NewCommand(
            NewCommandError::Filesystem(FsError::RecoveryRequired {
                failures: vec![RollbackFailure {
                    path: failure_path.clone(),
                    reason: "journal could not be recovered".to_owned(),
                }],
            }),
        ));
        let formatted = crate::format_cli_error(&recovery_error);
        assert!(formatted.contains(&failure_path.to_string()));
        assert!(formatted.contains("journal could not be recovered"));
        Ok(())
    }
}
