#[cfg(feature = "test-hooks")]
use std::sync::{Arc, Mutex};

#[cfg(feature = "test-hooks")]
use super::backend::Backend;

#[cfg(feature = "test-hooks")]
const INJECTED_CRASH: i32 = 0x7fff_fffc;

/// A filesystem call intercepted by test fault injection.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultOperation {
    /// Creating or writing a staged file.
    Write,
    /// Copying file contents.
    Copy,
    /// Renaming a filesystem item.
    Rename,
    /// Removing a file or link.
    RemoveFile,
    /// Removing an empty directory.
    RemoveDir,
    /// Removing a directory tree.
    RemoveDirAll,
    /// Creating a directory.
    CreateDir,
    /// Creating a hard link.
    HardLink,
    /// Appending a journal line.
    JournalWrite,
    /// Flushing journal data.
    JournalFlush,
}

/// Whether an injected fault occurs before or after a filesystem call.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultStage {
    /// Inject before the filesystem call takes effect.
    Before,
    /// Inject after the filesystem call takes effect.
    After,
}

/// The action to perform when a configured fault point is reached.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultAction {
    /// Return the supplied operating-system error code.
    Fail {
        /// Raw operating-system error code to return.
        os_error: i32,
    },
    /// Simulate process termination without transaction cleanup.
    Crash,
}

/// A deterministic fault beginning at the selected 1-based call.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    /// The kind of call to intercept.
    pub operation: FaultOperation,
    /// The 1-based call number at which injection starts.
    pub call: u64,
    /// The number of consecutive calls to affect; zero means one call.
    pub repeat: u64,
    /// Whether to inject before or after the underlying call.
    pub stage: FaultStage,
    /// The failure or simulated crash to inject.
    pub action: FaultAction,
}

#[derive(Debug, Default)]
#[cfg(feature = "test-hooks")]
struct FaultState {
    faults: Vec<Fault>,
    calls: Vec<(FaultOperation, u64)>,
    crashed: bool,
}

/// Shared state used by backend and journal fault points.
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Default)]
pub(crate) struct FaultInjector(Arc<Mutex<FaultState>>);

#[cfg(feature = "test-hooks")]
impl FaultInjector {
    pub(crate) fn with_faults(faults: Vec<Fault>) -> Self {
        Self(Arc::new(Mutex::new(FaultState {
            faults,
            ..FaultState::default()
        })))
    }

    pub(crate) fn check(
        &self,
        operation: FaultOperation,
        stage: FaultStage,
    ) -> std::io::Result<()> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let call = match stage {
            FaultStage::Before => {
                let Some((_, count)) = state
                    .calls
                    .iter_mut()
                    .find(|(found, _)| *found == operation)
                else {
                    state.calls.push((operation, 1));
                    return Self::apply(&mut state, operation, stage, 1);
                };
                *count = count.saturating_add(1);
                *count
            }
            FaultStage::After => state
                .calls
                .iter()
                .find_map(|(found, count)| (*found == operation).then_some(*count))
                .unwrap_or(0),
        };
        Self::apply(&mut state, operation, stage, call)
    }

    fn apply(
        state: &mut FaultState,
        operation: FaultOperation,
        stage: FaultStage,
        call: u64,
    ) -> std::io::Result<()> {
        let fault = state.faults.iter().find(|fault| {
            let end = fault.call.saturating_add(fault.repeat.saturating_sub(1));
            fault.operation == operation
                && fault.stage == stage
                && call >= fault.call
                && call <= end
        });
        match fault.map(|fault| fault.action) {
            Some(FaultAction::Fail { os_error }) => {
                Err(std::io::Error::from_raw_os_error(os_error))
            }
            Some(FaultAction::Crash) => {
                state.crashed = true;
                Err(std::io::Error::from_raw_os_error(INJECTED_CRASH))
            }
            None => Ok(()),
        }
    }

    pub(crate) fn crashed(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .crashed
    }
}

#[derive(Debug, Clone, Default)]
#[cfg(feature = "test-hooks")]
pub(crate) struct FaultBackend {
    system: super::backend::SystemBackend,
    pub(crate) faults: FaultInjector,
}

#[cfg(feature = "test-hooks")]
impl FaultBackend {
    pub(crate) fn with_faults(faults: Vec<Fault>) -> Self {
        Self {
            system: super::backend::SystemBackend,
            faults: FaultInjector::with_faults(faults),
        }
    }
}

#[cfg(feature = "test-hooks")]
impl Backend for FaultBackend {
    fn crash_requested(&self) -> bool {
        self.faults.crashed()
    }

    fn file_id(&self, path: &fwin_path::AbsPath) -> std::io::Result<Option<super::FileId>> {
        self.system.file_id(path)
    }

    fn file_id_following(
        &self,
        path: &fwin_path::AbsPath,
    ) -> std::io::Result<Option<super::FileId>> {
        self.system.file_id_following(path)
    }

    fn is_file_following(&self, path: &fwin_path::AbsPath) -> std::io::Result<bool> {
        self.system.is_file_following(path)
    }

    fn entry_kind(&self, path: &fwin_path::AbsPath) -> std::io::Result<Option<crate::EntryKind>> {
        self.system.entry_kind(path)
    }

    fn rename(
        &self,
        from: &fwin_path::AbsPath,
        to: &fwin_path::AbsPath,
        replace: bool,
    ) -> std::io::Result<()> {
        self.mutate(FaultOperation::Rename, || {
            self.system.rename(from, to, replace)
        })
    }

    fn remove_file(&self, path: &fwin_path::AbsPath) -> std::io::Result<()> {
        self.mutate(FaultOperation::RemoveFile, || self.system.remove_file(path))
    }

    fn remove_dir(&self, path: &fwin_path::AbsPath) -> std::io::Result<()> {
        self.mutate(FaultOperation::RemoveDir, || self.system.remove_dir(path))
    }

    fn remove_dir_all(&self, path: &fwin_path::AbsPath) -> std::io::Result<()> {
        self.mutate(FaultOperation::RemoveDirAll, || {
            self.system.remove_dir_all(path)
        })
    }

    fn create_dir(&self, path: &fwin_path::AbsPath) -> std::io::Result<()> {
        self.mutate(FaultOperation::CreateDir, || self.system.create_dir(path))
    }

    fn create_file(
        &self,
        path: &fwin_path::AbsPath,
        contents: &[u8],
        durable: bool,
    ) -> std::io::Result<()> {
        self.mutate(FaultOperation::Write, || {
            self.system.create_file(path, contents, durable)
        })
    }

    fn copy_file(
        &self,
        source: &fwin_path::AbsPath,
        destination: &fwin_path::AbsPath,
        cancel: &crate::CancelToken,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> std::io::Result<()> {
        self.mutate(FaultOperation::Copy, || {
            self.system.copy_file(source, destination, cancel, progress)
        })
    }

    fn hard_link(
        &self,
        source: &fwin_path::AbsPath,
        target: &fwin_path::AbsPath,
    ) -> std::io::Result<()> {
        self.mutate(FaultOperation::HardLink, || {
            self.system.hard_link(source, target)
        })
    }

    fn is_readonly(&self, path: &fwin_path::AbsPath) -> std::io::Result<bool> {
        self.system.is_readonly(path)
    }

    fn is_directory_following(&self, path: &fwin_path::AbsPath) -> std::io::Result<bool> {
        self.system.is_directory_following(path)
    }

    fn is_directory_empty(&self, path: &fwin_path::AbsPath) -> std::io::Result<bool> {
        self.system.is_directory_empty(path)
    }
}

#[cfg(feature = "test-hooks")]
impl FaultBackend {
    fn mutate(
        &self,
        operation: FaultOperation,
        action: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.faults.check(operation, FaultStage::Before)?;
        action()?;
        self.faults.check(operation, FaultStage::After)
    }
}

#[cfg(not(feature = "test-hooks"))]
#[derive(Debug, Clone, Copy)]
pub(crate) enum FaultOperation {
    JournalWrite,
    JournalFlush,
}

#[cfg(not(feature = "test-hooks"))]
#[derive(Debug, Clone, Copy)]
pub(crate) enum FaultStage {
    Before,
    After,
}

#[cfg(not(feature = "test-hooks"))]
#[derive(Debug, Clone, Default)]
pub(crate) struct FaultInjector {}

#[cfg(not(feature = "test-hooks"))]
impl FaultInjector {
    pub(crate) fn check(
        &self,
        operation: FaultOperation,
        stage: FaultStage,
    ) -> std::io::Result<()> {
        let _ = (operation, stage);
        Ok(())
    }

    pub(crate) fn crashed(&self) -> bool {
        false
    }
}
