use crate::Step;

/// What an executed plan did. In a dry run it holds what *would* have been
/// done, and [`dry_run`](Report::dry_run) is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Report {
    /// Nothing was changed on disk; the numbers are planned, not done.
    pub dry_run: bool,
    /// Steps completed.
    pub steps_done: usize,
    /// Files written.
    pub files: u64,
    /// Directories ensured.
    pub dirs: u64,
    /// Bytes of content written by write steps. Copies are not counted yet.
    pub bytes: u64,
    /// Files and links removed. Counted only when the plan really ran: a dry
    /// run does not know how big a removed tree is, so it reports 0.
    pub removed_files: u64,
    /// Directories removed. Same rule as `removed_files`.
    pub removed_dirs: u64,
}

impl Report {
    pub(crate) fn record(&mut self, step: &Step) {
        self.steps_done += 1;
        match step {
            Step::CreateDir { .. } => self.dirs += 1,
            Step::WriteFile { content, .. } => {
                self.files += 1;
                self.bytes += u64::try_from(content.len()).unwrap_or(u64::MAX);
            }
            Step::CopyFile { .. } => self.files += 1,
            Step::RemoveFile { .. } | Step::RemoveTree { .. } => {}
            Step::Rename { .. } => {}
        }
    }
    pub(crate) fn add_removed(&mut self, files: u64, dirs: u64) {
        self.removed_files += files;
        self.removed_dirs += dirs;
    }
}
