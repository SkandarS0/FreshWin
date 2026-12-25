use crate::cli::Command;
use crate::commands::RootBranchContext;
use fwin_fs::{EntryKind, FsError, entry_kind};

/// Arguments of `fwin where`, which takes none.
#[derive(Debug, clap::Args)]
pub struct WhereCommandArgs;

/// Why `fwin where` failed.
#[derive(Debug, thiserror::Error)]
pub enum WhereCommandError {
    #[error(transparent)]
    Filesystem(#[from] FsError),
}

/// Prints the home directory and how it was chosen. Never creates anything.
impl Command for WhereCommandArgs {
    type Context<'a> = RootBranchContext<'a>;
    type Error = WhereCommandError;

    fn run(&self, ctx: Self::Context<'_>) -> Result<(), Self::Error> {
        let initialized = if !ctx.root_args.quiet {
            Some(entry_kind(ctx.home.layout().config.path())? == Some(EntryKind::File))
        } else {
            None
        };

        println!("{}", ctx.home.path());

        if let Some(initialized) = initialized {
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
