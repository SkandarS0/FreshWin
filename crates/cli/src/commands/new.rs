use crate::cli::Command;
use crate::commands::init::ensure_initialized;
use crate::commands::{RootBranchContext, print_report};
use crate::layout::ProjectLayout;
use fwin_config::Config;
use fwin_config::ConfigError;
use fwin_config::app::AppConfig;
use fwin_config::project::ProjectConfig;
use fwin_fs::{Existing, FsError, TransactionError};
use fwin_project_layout::Entry;

/// Help text shown after the options of `fwin new --help`.
pub const AFTER_LONG_HELP: &str = r#"Examples:
  Create a project in the current home (see `fwin where`):
    fwin new win11

  Create it and make it the active project:
    fwin new win11 --default

  Create it somewhere else and give it a description:
    fwin --home D:\fwin new win11 --description "Windows 11 24H2, debloated"

  Set the home directory once for the whole session (PowerShell):
    $env:FWIN_HOME = "D:\fwin"
    fwin new win11

Project layout:
  <HOME>\Projects\<PROJECT_NAME>\
    fwin-project.toml
    Custom\
      Registry\  Drivers\  Updates\
      Answer\
        autounattend.xml
    Iso\
      In\  Out\
    Logs\  Mount\  Source\  Temp\"#;

/// Why `fwin new` failed.
#[derive(Debug, thiserror::Error)]
pub enum NewCommandError {
    #[error(transparent)]
    Filesystem(#[from] FsError),

    #[error(transparent)]
    Path(#[from] fwin_path::PathError),

    /// A filesystem transaction failed.
    #[error(transparent)]
    Transaction(Box<TransactionError<ConfigError>>),
}

impl From<TransactionError<ConfigError>> for NewCommandError {
    fn from(error: TransactionError<ConfigError>) -> Self {
        let TransactionError { error, rollback } = error;
        if rollback.is_none()
            && let ConfigError::Transaction(FsError::AlreadyExists(path)) = error.root()
        {
            return Self::Filesystem(FsError::AlreadyExists(path.clone()));
        }
        Self::Transaction(Box::new(TransactionError { error, rollback }))
    }
}

/// Arguments of `fwin new`.
#[derive(Debug, clap::Args)]
pub struct NewCommandArgs {
    /// The name of the project
    ///
    /// Becomes the project's folder name under `<HOME>/Projects`. It must be a
    /// valid Windows folder name without dots: at most 255 characters, none
    /// of < > : " / \ | ? *, no control characters, no trailing space, and not
    /// a reserved device name such as CON, NUL, COM1 or LPT1.
    #[arg(value_name = "PROJECT_NAME", value_parser = args_parser::project_name)]
    pub name: String,

    /// A short description of the project
    ///
    /// Stored in the project's `fwin-project.toml`.
    #[arg(long, default_value = "")]
    pub description: String,

    /// Make this the active project
    ///
    /// Records the project in `fwin.toml` as the active one.
    #[arg(long)]
    pub default: bool,
}

/// Creates the project's folders under `<HOME>/Projects/<PROJECT_NAME>`.
impl Command for NewCommandArgs {
    type Context<'a> = RootBranchContext<'a>;
    type Error = NewCommandError;

    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error> {
        let layout = ctx.home.layout();
        let projects = layout.projects.path();
        let dir = projects.join(&self.name);

        if !ctx.root_args.quiet {
            eprintln!("Using home {}", ctx.home);
        }

        let project = ProjectLayout::at(&dir);
        let mut transaction = ctx.fs.begin()?;
        let initialized = match (|| -> Result<bool, ConfigError> {
            let initialized = ensure_initialized(&mut transaction, &ctx.home)?;
            transaction.create_dir_new(&dir)?;

            for entry in project.entries().into_iter().skip(1) {
                match entry {
                    Entry::Dir(path) => {
                        transaction.create_dir(path)?;
                    }
                    Entry::File { path, content } => {
                        transaction.write(path, content.as_bytes(), Existing::Fail)?;
                    }
                }
            }

            ProjectConfig::default()
                .description(&self.description)
                .write(&mut transaction, project.config.path())?;

            if self.default {
                AppConfig::update_or_default(&mut transaction, layout.config.path(), |c| {
                    c.project(&self.name)
                })?;
            }
            Ok(initialized)
        })() {
            Ok(initialized) => initialized,
            Err(error) => {
                let rollback = transaction.rollback().err();
                return Err(NewCommandError::from(TransactionError {
                    error,
                    rollback: rollback.filter(|error| !matches!(error, FsError::Aborted)),
                }));
            }
        };
        let report = transaction.commit()?;
        let dry_run = report.dry_run;
        print_report(report, ctx.root_args.quiet);

        if !dry_run && initialized && !ctx.root_args.quiet {
            eprintln!("Initialized fwin home at {}", ctx.home.path());
        }

        if !dry_run && !ctx.root_args.quiet {
            eprintln!("Created project `{}`", self.name);
        }
        println!("{}", fwin_path::AbsPath::new(&dir)?.simplified().display());

        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::{error::Error, path::Path};

    use crate::{commands::RootBranchArgs, home::Home};
    use fwin_fs::Fs;

    use super::*;

    fn run_new(
        home_path: &Path,
        name: &str,
        description: &str,
        default: bool,
    ) -> Result<(), Box<dyn Error>> {
        let home = Home::resolve(Some(home_path))?;
        let journal_dir = home.path().join(".fwin")?.join("journal")?;
        let fs = Fs::new(journal_dir)?.scoped(home.path())?;
        let root_args = RootBranchArgs {
            home: Some(home_path.to_path_buf()),
            dry_run: false,
            quiet: true,
        };
        NewCommandArgs {
            name: name.to_owned(),
            description: description.to_owned(),
            default,
        }
        .run(RootBranchContext {
            root_args: &root_args,
            home,
            fs,
        })?;
        Ok(())
    }

    #[test]
    fn creates_project_layout_and_updates_default_in_one_transaction() -> Result<(), Box<dyn Error>>
    {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        run_new(&home, "demo", "sample project", true)?;

        let project = ProjectLayout::at(home.join("Projects").join("demo"));
        assert!(project.custom.registry.exists());
        assert!(project.custom.drivers.exists());
        assert!(project.iso.r#in.exists());
        assert!(!project.custom.answer.autounattend.exists());
        assert_eq!(
            ProjectConfig::read(project.config.path())?,
            ProjectConfig::default().description("sample project")
        );
        assert_eq!(AppConfig::read(home.join("fwin.toml"))?.project, "demo");
        Ok(())
    }

    #[test]
    fn existing_project_is_reported_without_replacing_it() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        run_new(&home, "demo", "first", false)?;

        let error = run_new(&home, "demo", "second", false).unwrap_err();
        let error = error
            .downcast_ref::<NewCommandError>()
            .expect("a duplicate project should have a command error");
        assert!(matches!(
            error,
            NewCommandError::Filesystem(FsError::AlreadyExists(_))
        ));
        assert!(!error.to_string().contains(r"\\?\"));
        assert!(!error.to_string().contains("filesystem transaction failed"));
        assert!(
            error
                .to_string()
                .ends_with(r"\Projects\demo already exists")
        );
        let project = ProjectLayout::at(home.join("Projects").join("demo"));
        assert_eq!(
            ProjectConfig::read(project.config.path())?.description,
            "first"
        );
        Ok(())
    }

    #[test]
    fn config_failure_rolls_back_the_new_project() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().join("home");
        std::fs::create_dir_all(&home)?;
        std::fs::write(home.join("fwin.toml"), "not valid TOML =")?;

        let error = run_new(&home, "demo", "", true).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<NewCommandError>(),
            Some(NewCommandError::Transaction(_))
        ));
        assert!(!home.join("Projects").join("demo").exists());
        assert_eq!(
            std::fs::read_to_string(home.join("fwin.toml"))?,
            "not valid TOML ="
        );
        Ok(())
    }
}

/// Value parsers for the arguments of `fwin new`.
mod args_parser {
    use fwin_path::{NameError, validate_component};

    /// Why a project name was rejected.
    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    pub enum ProjectNameError {
        /// The name is not a valid Windows folder name.
        #[error(transparent)]
        Component(#[from] NameError),
        /// The name contains a dot, which fwin does not allow in project names.
        #[error("project name cannot contain `.`")]
        Dot,
    }

    /// Checks a project name and returns it unchanged.
    ///
    /// A project name is one valid path component (see `fwin-path`), and
    /// on top of that fwin does not allow dots in project names.
    ///
    /// # Errors
    ///
    /// Returns a [`ProjectNameError`] describing the first rule the name
    /// breaks.
    pub fn project_name(name: &str) -> Result<String, ProjectNameError> {
        validate_component(name)?;
        if name.contains('.') {
            return Err(ProjectNameError::Dot);
        }
        Ok(name.to_owned())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn accepts_valid() {
            for n in ["foo", "my project", "console", "COM10", "-x_y", "ünïcode"] {
                assert!(project_name(n).is_ok(), "{n}");
            }
        }

        #[test]
        fn rejects_invalid() {
            for n in [
                "",
                "CON",
                "nul",
                "Com1",
                "lpt9",
                "COM¹",
                "a|b",
                "a/b",
                "a\tb",
                "foo.",
                "my.project",
                "con.txt",
                "foo ",
                "..",
            ] {
                assert!(project_name(n).is_err(), "{n:?}");
            }
        }

        #[test]
        fn reserved_carries_the_name() {
            assert_eq!(
                project_name("Con"),
                Err(ProjectNameError::Component(NameError::Reserved(
                    "Con".into()
                )))
            );
        }
    }
}
