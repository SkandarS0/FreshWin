mod disk;
mod report;
mod scope;

use std::path::Path;

pub use report::Report;

use crate::{FsError, Operation, Plan};
use scope::Scope;

/// Runs operations and plans. The one place that changes the disk.
///
/// Build one in `main`, pass it down in the command context.
#[derive(Debug, Clone, Default)]
pub struct Fs {
    dry_run: bool,
    scope: Option<Scope>,
}

impl Fs {
    /// A real executor with no restriction.
    pub fn new() -> Self {
        Self::default()
    }

    /// An executor that refuses to change anything outside `root`.
    ///
    /// Reading is not restricted: only the paths a step *changes* must be
    /// inside. The check follows symlinks and junctions, so a link inside
    /// `root` that leads out of it does not help. `root` need not exist yet.
    /// It is checked when planning and again before executing, not while
    /// steps run, so a link swapped in between is not caught.
    ///
    /// # Errors
    ///
    /// Fails if `root` cannot be resolved or is a drive root.
    pub fn scoped(root: impl AsRef<Path>) -> Result<Self, FsError> {
        Ok(Self {
            dry_run: false,
            scope: Some(Scope::new(root.as_ref())?),
        })
    }

    /// An executor that plans and reports but changes nothing. Keeps its
    /// scope.
    #[must_use]
    pub fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    /// [`dry_run`](Self::dry_run) if `enabled`, for wiring up a CLI flag.
    #[must_use]
    pub fn dry_run_if(self, enabled: bool) -> Self {
        if enabled { self.dry_run() } else { self }
    }

    /// Whether this executor changes nothing.
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// The resolved folder this executor is limited to, if any.
    pub fn scope(&self) -> Option<&Path> {
        self.scope.as_ref().map(Scope::root)
    }

    fn check_scope(&self, plan: &Plan) -> Result<(), FsError> {
        match &self.scope {
            Some(scope) => scope.check(plan),
            None => Ok(()),
        }
    }

    /// Plans an operation without running it.
    ///
    /// # Errors
    ///
    /// Returns the operation's planning error, or [`FsError::OutsideScope`].
    pub fn plan<O: Operation>(&self, op: &O) -> Result<Plan, FsError> {
        let plan = op.plan(self)?;
        self.check_scope(&plan)?;
        Ok(plan)
    }

    /// Runs a plan, stopping at the first failing step. There is no rollback:
    /// the error says how many steps had completed.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::OutsideScope`] before running anything if a step
    /// changes a path outside the scope, or [`FsError::Step`] wrapping the
    /// failure of the first step that could not be done.
    pub fn execute(&self, plan: &Plan) -> Result<Report, FsError> {
        self.check_scope(plan)?;

        let mut report = Report {
            dry_run: self.dry_run,
            ..Report::default()
        };
        for (index, step) in plan.steps().iter().enumerate() {
            if !self.dry_run {
                let removed = disk::run_step(step).map_err(|source| FsError::Step {
                    number: index + 1,
                    total: plan.len(),
                    step: step.to_string(),
                    done: report.steps_done,
                    source: Box::new(source),
                })?;
                report.add_removed(removed.files, removed.dirs);
            }
            report.record(step);
        }
        Ok(report)
    }

    /// Plans and runs an operation, and returns its typed result.
    ///
    /// # Errors
    ///
    /// Returns the planning error, [`FsError::OutsideScope`], or the failure
    /// of the first step that could not be done.
    pub fn run<O: Operation>(&self, op: O) -> Result<O::Output, FsError> {
        let plan = self.plan(&op)?;
        let report = self.execute(&plan)?;
        Ok(op.finish(&plan, report))
    }
}
