use crate::cli::Command;
use crate::commands::RootBranchContext;
use crate::home::Home;
use fwin_config::{Config, ConfigError, app::AppConfig};

/// Arguments of `fwin init`, which takes none.
#[derive(Debug, clap::Args)]
pub struct InitCommandArgs;

/// Why `fwin init` failed.
#[derive(Debug, thiserror::Error)]
pub enum InitCommandError {
    #[error(transparent)]
    Config(#[from] ConfigError),
}

/// Creates `fwin.toml` in the home directory if it is not there yet, creating
/// the directory too. Returns whether anything was created. Shared by
/// `fwin init` and `fwin new`.
pub fn ensure_initialized(home: &Home) -> Result<bool, ConfigError> {
    let layout = home.layout();
    let path = layout.config.path();
    if path.is_file() {
        return Ok(false);
    }
    AppConfig::default().write(path)?;
    Ok(true)
}

/// Initializes the home directory.
impl Command for InitCommandArgs {
    type Context<'a> = RootBranchContext<'a>;
    type Error = InitCommandError;

    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error> {
        if !ctx.root_args.quiet {
            eprintln!("Using home {}", ctx.home);
        }

        let created = ensure_initialized(&ctx.home)?;

        if !ctx.root_args.quiet {
            if created {
                eprintln!("Initialized fwin home at {}", ctx.home.path().display());
            } else {
                eprintln!("Already initialized");
            }
        }
        Ok(())
    }
}
