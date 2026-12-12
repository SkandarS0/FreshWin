use crate::cli::Command;
use crate::commands::RootBranchContext;

/// Arguments of `fwin where`, which takes none.
#[derive(Debug, clap::Args)]
pub struct WhereCommandArgs;

/// Why `fwin where` failed. It has no failure cases.
#[derive(Debug, thiserror::Error)]
pub enum WhereCommandError {}

/// Prints the home directory and how it was chosen. Never creates anything.
impl Command for WhereCommandArgs {
    type Context<'a> = RootBranchContext<'a>;
    type Error = WhereCommandError;

    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error> {
        println!("{}", ctx.home.path().display());

        if !ctx.root_args.quiet {
            let initialized = ctx.home.layout().config.path().is_file();
            let note = if initialized {
                ""
            } else {
                ", not initialized: run `fwin init`"
            };
            eprintln!("({}{note})", ctx.home.source());
        }
        Ok(())
    }
}
