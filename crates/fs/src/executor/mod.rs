mod disk;
mod report;

use crate::{FsError, Operation, Plan};
pub use report::Report;

/// Runs operations and plans. The one place that changes the disk.
///
/// Build one in `main`, pass it down in the command context.
#[derive(Debug, Clone, Default)]
pub struct Fs {
    dry_run: bool,
}

impl Fs {
    /// A real executor.
    pub fn new() -> Self {
        Self::default()
    }

    /// An executor that plans and reports but changes nothing.
    #[must_use]
    pub fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    /// Whether this executor changes nothing.
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// Plans an operation without running it.
    ///
    /// # Errors
    ///
    /// Returns the operation's planning error.
    pub fn plan<O: Operation>(&self, op: &O) -> Result<Plan, FsError> {
        op.plan(self)
    }

    /// Runs a plan, stopping at the first failing step. There is no rollback:
    /// the error says how many steps had completed.
    ///
    /// # Errors
    ///
    /// Returns [`FsError::Step`] wrapping the failure of the first step that
    /// could not be done.
    pub fn execute(&self, plan: &Plan) -> Result<Report, FsError> {
        let mut report = Report {
            dry_run: self.dry_run,
            ..Report::default()
        };
        for (index, step) in plan.steps().iter().enumerate() {
            if !self.dry_run {
                disk::run_step(step).map_err(|source| FsError::Step {
                    number: index + 1,
                    total: plan.len(),
                    step: step.to_string(),
                    done: report.steps_done,
                    source: Box::new(source),
                })?;
            }
            report.record(step);
        }
        Ok(report)
    }

    /// Plans and runs an operation, and returns its typed result.
    ///
    /// # Errors
    ///
    /// Returns the planning error, or the failure of the first step that
    /// could not be done.
    pub fn run<O: Operation>(&self, op: O) -> Result<O::Output, FsError> {
        let plan = self.plan(&op)?;
        let report = self.execute(&plan)?;
        Ok(op.finish(&plan, report))
    }
}
