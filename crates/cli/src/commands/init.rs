use crate::cli::Command;
use crate::commands::{RootBranchContext, print_report};
use crate::home::Home;
use fwin_config::{Config, ConfigError, app::AppConfig};
use fwin_fs::{FsError, Transaction, TransactionError};

/// Arguments of `fwin init`, which takes none.
#[derive(Debug, clap::Args)]
pub struct InitCommandArgs;

/// Why `fwin init` failed.
#[derive(Debug, thiserror::Error)]
pub enum InitCommandError {
    #[error(transparent)]
    Filesystem(#[from] FsError),
    #[error(transparent)]
    Transaction(#[from] TransactionError<ConfigError>),
}

/// Creates `fwin.toml` in the home directory if it is not there yet, creating
/// the directory too. Returns whether anything was created. Shared by
/// `fwin init` and `fwin new`.
pub fn ensure_initialized(
    transaction: &mut Transaction<'_>,
    home: &Home,
) -> Result<bool, ConfigError> {
    let layout = home.layout();
    let path = layout.config.path();
    AppConfig::default().create(transaction, path)
}

/// Initializes the home directory.
impl Command for InitCommandArgs {
    type Context<'a> = RootBranchContext<'a>;
    type Error = InitCommandError;

    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error> {
        if !ctx.root_args.quiet {
            eprintln!("Using home {}", ctx.home);
        }

        let mut transaction = ctx.fs.begin()?;
        let created = match ensure_initialized(&mut transaction, &ctx.home) {
            Ok(created) => created,
            Err(error) => {
                let rollback = transaction.rollback().err();
                return Err(InitCommandError::Transaction(TransactionError {
                    error,
                    rollback: rollback.filter(|error| !matches!(error, FsError::Aborted)),
                }));
            }
        };
        let report = transaction.commit()?;
        let dry_run = report.dry_run;
        print_report(report, ctx.root_args.quiet);

        if !dry_run && !ctx.root_args.quiet {
            if created {
                eprintln!("Initialized fwin home at {}", ctx.home.path());
            } else {
                eprintln!("Already initialized");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use fwin_fs::{EntryKind, Existing, Fs, entry_kind};
    use std::error::Error;

    #[test]
    fn initialization_creates_the_home_and_config_transactionally() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home_path = temp.path().join("home");
        let home = Home::resolve(Some(&home_path))?;
        let journal_dir = home.path().join(".fwin")?.join("journal")?;
        let fs = Fs::new(journal_dir)?.scoped(home.path())?;
        let mut transaction = fs.begin()?;

        assert!(ensure_initialized(&mut transaction, &home)?);
        let report = transaction.commit()?;

        assert!(!report.dry_run);
        assert_eq!(entry_kind(home.path())?, Some(EntryKind::Dir));
        assert_eq!(
            entry_kind(home.layout().config.path())?,
            Some(EntryKind::File)
        );
        Ok(())
    }

    #[test]
    fn initialization_leaves_an_existing_config_unchanged() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = Home::resolve(Some(temp.path()))?;
        let journal_dir = home.path().join(".fwin")?.join("journal")?;
        let fs = Fs::new(journal_dir)?.scoped(home.path())?;
        let mut transaction = fs.begin()?;

        assert!(ensure_initialized(&mut transaction, &home)?);
        transaction.commit()?;

        let mut transaction = fs.begin()?;
        assert!(!ensure_initialized(&mut transaction, &home)?);
        transaction.commit()?;

        assert_eq!(
            AppConfig::read(home.layout().config.path())?,
            AppConfig::default()
        );
        Ok(())
    }

    #[test]
    fn initialization_obeys_dry_run_without_creating_the_home() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home_path = temp.path().join("home");
        let home = Home::resolve(Some(&home_path))?;
        let journal_dir = home.path().join(".fwin")?.join("journal")?;
        let fs = Fs::new(journal_dir)?.scoped(home.path())?.dry_run(true);
        let mut transaction = fs.begin()?;

        assert!(ensure_initialized(&mut transaction, &home)?);
        let report = transaction.commit()?;

        assert!(report.dry_run);
        assert!(!home.path().as_path().exists());
        assert!(!home.layout().config.path().exists());
        Ok(())
    }

    #[test]
    fn failed_write_does_not_report_already_completed_rollback_as_failure()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = Home::resolve(Some(temp.path()))?;
        let layout = home.layout();
        std::fs::create_dir(layout.config.path())?;
        let journal_dir = home.path().join(".fwin")?.join("journal")?;
        let fs = Fs::new(journal_dir)?.scoped(home.path())?;
        let mut transaction = fs.begin()?;

        let error = ensure_initialized(&mut transaction, &home)
            .expect_err("a directory cannot be initialized as a config file");
        let rollback = transaction.rollback().err();

        assert!(matches!(error.root(), ConfigError::Write(_)));
        assert!(matches!(rollback, Some(FsError::Aborted)));
        Ok(())
    }

    #[test]
    fn create_policy_is_skip_for_existing_config() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = Home::resolve(Some(temp.path()))?;
        let journal_dir = home.path().join(".fwin")?.join("journal")?;
        let fs = Fs::new(journal_dir)?.scoped(home.path())?;
        let layout = home.layout();
        let path = layout.config.path();
        let mut transaction = fs.begin()?;
        transaction.write(path, b"existing", Existing::Fail)?;
        transaction.commit()?;

        let mut transaction = fs.begin()?;
        assert!(!ensure_initialized(&mut transaction, &home)?);
        transaction.commit()?;

        assert_eq!(fwin_fs::read(path)?, b"existing");
        Ok(())
    }
}
