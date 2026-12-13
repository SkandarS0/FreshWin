use crate::commands::{RootBranch, RootBranchArgs};
use clap::Parser;
use clap::builder::Styles;
use clap::builder::styling::{AnsiColor, Effects};

const STYLES: Styles = Styles::styled()
    .header(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .usage(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .literal(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .placeholder(AnsiColor::Cyan.on_default());

const AFTER_LONG_HELP: &str = r#"Quick start:
  fwin new win11 --description "Windows 11 24H2, debloated"
  fwin where
"#;

/// Customize Windows installation images
///
/// fwin keeps everything for one image in a project folder: the source ISO,
/// an unattended-install answer file (autounattend.xml), drivers, updates and
/// registry changes, plus folders for mounting and logs.
///
/// Projects are created under `<HOME>/Projects`. HOME is the first of:
/// `--home`, the FWIN_HOME environment variable, the nearest directory
/// containing `fwin.toml`, or `%USERPROFILE%\fwin`. Run `fwin where` to see
/// which one is in use.
///
/// Run `fwin <COMMAND> --help` for the details of one command.
#[derive(Debug, Parser)]
#[command(arg_required_else_help = true)]
#[command(styles = STYLES)]
#[command(version)]
#[command(after_long_help = AFTER_LONG_HELP)]
pub struct Cli {
    /// Options that apply to every command.
    #[command(flatten)]
    pub root_args: RootBranchArgs,

    /// The command to run.
    #[command(subcommand)]
    pub root_branch: RootBranch,
}

/// Something that can be run: a command, or a group of commands that
/// dispatches to one of them.
///
/// Every parsed clap type that does work implements this trait.
/// Leaf commands such as `new` do the work.
/// A group of commands would pick the subcommand and call its `run`.
pub trait Command {
    /// What the parent hands down to this command, for example the global
    /// options, or the global options plus the options of the group.
    type Context<'a>;

    /// The command's own error type. `main` prints it, followed by its chain
    /// of causes.
    type Error: std::error::Error + 'static;

    /// Runs the command.
    ///
    /// # Errors
    ///
    /// Returns the command's error when it fails.
    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error>;
}
