use crate::cli::Command;
use crate::commands::RootBranchContext;
use crate::commands::init::ensure_initialized;
use crate::layout::ProjectLayout;
use fwin_config::Config;
use fwin_config::app::AppConfig;
use fwin_config::project::ProjectConfig;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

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
    #[error("`{}` already exists", .0.display())]
    AlreadyExists(PathBuf),

    #[error("cannot create `{}`", path.display())]
    Create {
        path: PathBuf,
        source: std::io::Error,
    },

    /// The project folders could not be created.
    #[error(transparent)]
    LayoutError(#[from] fwin_project_layout::LayoutError),

    /// AppConfig or ProjectConfig errors.
    #[error(transparent)]
    ConfigError(#[from] fwin_config::ConfigError),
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

        if ensure_initialized(&ctx.home)? && !ctx.root_args.quiet {
            eprintln!("Initialized fwin home at {}", ctx.home.path().display());
        }

        fs::create_dir_all(projects).map_err(|source| NewCommandError::Create {
            path: projects.to_path_buf(),
            source,
        })?;

        fs::create_dir(&dir).map_err(|source| match source.kind() {
            ErrorKind::AlreadyExists => NewCommandError::AlreadyExists(dir.clone()),
            _ => NewCommandError::Create {
                path: dir.clone(),
                source,
            },
        })?;

        let populate = || -> Result<(), NewCommandError> {
            let project = ProjectLayout::at(&dir);
            project.create_all()?;

            ProjectConfig::default()
                .description(&self.description)
                .write(project.config.path())?;

            if self.default {
                AppConfig::update_or_default(layout.config.path(), |c| c.project(&self.name))?;
            }

            Ok(())
        };

        populate().inspect_err(|_| {
            // Best effort: the original error is the one worth reporting.
            let _ = fs::remove_dir_all(&dir);
        })?;

        if !ctx.root_args.quiet {
            eprintln!("Created project `{}`", self.name);
        }
        println!("{}", dir.display());

        Ok(())
    }
}

/// Value parsers for the arguments of `fwin new`.
mod args_parser {
    use fwin_path_name::{NameError, validate_component};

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
    /// A project name is one valid path component (see `fwin-path-name`), and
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
