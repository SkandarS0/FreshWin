use std::io;

use fwin_path::AbsPath;

use super::{
    journal::{Journal, JournalRecord},
    undo, validation,
};
use crate::{
    CancelToken, Existing, FsError, Op, RetryPolicy, RollbackFailure, Written,
    read::EntryKind,
    retry::RetryError,
    sys::{FileId, backend::Backend},
};

pub(crate) struct Operations<'a> {
    backend: &'a dyn Backend,
    journal: Journal,
    records: Vec<JournalRecord>,
    transaction_id: String,
    durable: bool,
    staging_folders: Vec<(AbsPath, FileId)>,
    temp_number: u64,
    retry_policy: RetryPolicy,
    cancel_token: CancelToken,
}

impl<'a> Operations<'a> {
    pub(crate) fn new(journal: Journal, backend: &'a dyn Backend) -> Self {
        Self {
            backend,
            transaction_id: journal.id().to_owned(),
            durable: journal.durable(),
            journal,
            records: Vec::new(),
            staging_folders: Vec::new(),
            temp_number: 0,
            retry_policy: RetryPolicy::default(),
            cancel_token: CancelToken::default(),
        }
    }

    pub(crate) fn new_with_policy(
        journal: Journal,
        backend: &'a dyn Backend,
        retry_policy: RetryPolicy,
        cancel_token: CancelToken,
    ) -> Self {
        let mut operations = Self::new(journal, backend);
        operations.retry_policy = retry_policy;
        operations.cancel_token = cancel_token;
        operations
    }

    pub(crate) fn records(&self) -> &[JournalRecord] {
        &self.records
    }

    pub(crate) fn journal_path(&self) -> &AbsPath {
        self.journal.path()
    }

    pub(crate) fn append_control(&mut self, record: JournalRecord) -> Result<(), FsError> {
        self.record(record)
    }

    pub(crate) fn close(self) -> AbsPath {
        let path = self.journal.path().clone();
        drop(self);
        path
    }

    pub(crate) fn undo(&self) -> Vec<RollbackFailure> {
        undo::undo_with_retry(&self.records, self.backend, self.retry_policy)
    }

    pub(crate) fn create_dir(&mut self, path: &AbsPath) -> Result<bool, FsError> {
        self.create_dir_inner(path, false)
    }

    pub(crate) fn create_dir_new(&mut self, path: &AbsPath) -> Result<(), FsError> {
        self.create_dir_inner(path, true).and_then(|created| {
            if created {
                Ok(())
            } else {
                Err(FsError::AlreadyExists(path.clone()))
            }
        })
    }

    pub(crate) fn write(
        &mut self,
        path: &AbsPath,
        contents: &[u8],
        existing: Existing,
    ) -> Result<Written, FsError> {
        validation::validate_target(path)?;
        self.reject_staging_path(path, false)?;
        self.ensure_parents(path)?;
        let target_kind = self.entry_kind(path)?;
        if target_kind == Some(EntryKind::Dir) {
            return Err(FsError::NotAFile(path.clone()));
        }
        let is_existing = target_kind.is_some();
        let kept_by_link = if is_existing {
            match existing {
                Existing::Fail => return Err(FsError::AlreadyExists(path.clone())),
                Existing::Skip => return Ok(Written::Skipped),
                Existing::Replace => {
                    self.preserve_target(path, target_kind.unwrap_or(EntryKind::File))?
                }
            }
        } else {
            validation::validate_new_name(path)?;
            false
        };

        let parent = validation::parent(path)?;
        let (folder, temp) = self.next_staging_path(&parent, "tmp")?;
        self.backend
            .create_file(&temp, contents, self.durable)
            .map_err(|source| io_error(Op::Create, &temp, source))?;
        let id = self.required_id(&temp, Op::Stat)?;
        self.record(JournalRecord::Create {
            path: path.clone(),
            id,
        })?;
        self.rename_with_retry(&temp, path, kept_by_link)?;
        self.prune_staging_folder(&folder)?;
        Ok(if is_existing {
            Written::Replaced
        } else {
            Written::Created
        })
    }

    pub(crate) fn rename(
        &mut self,
        from: &AbsPath,
        to: &AbsPath,
        existing: Existing,
    ) -> Result<Written, FsError> {
        validation::validate_target(from)?;
        validation::validate_target(to)?;
        self.reject_staging_path(from, true)?;
        self.reject_staging_path(to, true)?;
        let source_kind = self
            .entry_kind(from)?
            .ok_or_else(|| io_error(Op::Stat, from, io::Error::from(io::ErrorKind::NotFound)))?;
        let source_id = self.required_id(from, Op::Stat)?;
        if source_kind == EntryKind::Dir && self.directory_contains_staging_folder(from)? {
            return Err(invalid(
                from,
                "a directory containing this transaction's staging folder cannot be renamed",
            ));
        }
        if source_kind == EntryKind::Dir && is_descendant(from, to) {
            return Err(invalid(to, "a directory cannot be moved into itself"));
        }
        if self
            .backend
            .file_id(to)
            .map_err(|source| io_error(Op::Stat, to, source))?
            == Some(source_id)
        {
            return Err(invalid(
                to,
                "source and destination identify the same filesystem item",
            ));
        }

        self.ensure_parents(to)?;
        let destination_kind = self.entry_kind(to)?;
        if destination_kind == Some(EntryKind::Dir) {
            return Err(FsError::NotAFile(to.clone()));
        }
        if source_kind == EntryKind::Dir && destination_kind == Some(EntryKind::File) {
            return Err(FsError::NotADirectory(to.clone()));
        }
        let target_parent = validation::parent(to)?;
        let parent_id = self
            .backend
            .file_id_following(&target_parent)
            .map_err(|source| io_error(Op::Stat, &target_parent, source))?
            .ok_or_else(|| {
                io_error(
                    Op::Stat,
                    &target_parent,
                    io::Error::from(io::ErrorKind::NotFound),
                )
            })?;
        if source_id.volume_serial != parent_id.volume_serial {
            return Err(invalid(to, "cross-volume rename is not supported"));
        }
        let destination_exists = destination_kind.is_some();
        let kept_by_link = if destination_exists {
            match existing {
                Existing::Fail => return Err(FsError::AlreadyExists(to.clone())),
                Existing::Skip => return Ok(Written::Skipped),
                Existing::Replace => {
                    self.preserve_target(to, destination_kind.unwrap_or(EntryKind::File))?
                }
            }
        } else {
            validation::validate_new_name(to)?;
            false
        };

        self.record(JournalRecord::Move {
            from: from.clone(),
            to: to.clone(),
            id: source_id,
        })?;
        self.rename_with_retry(from, to, kept_by_link)?;
        if destination_exists {
            Ok(Written::Replaced)
        } else {
            Ok(Written::Created)
        }
    }

    pub(crate) fn remove_file(&mut self, path: &AbsPath) -> Result<bool, FsError> {
        self.remove(path, false)
    }

    pub(crate) fn remove_tree(&mut self, path: &AbsPath) -> Result<bool, FsError> {
        self.remove(path, true)
    }

    fn create_dir_inner(&mut self, path: &AbsPath, must_be_new: bool) -> Result<bool, FsError> {
        validation::validate_target(path)?;
        self.reject_staging_path(path, false)?;
        match self.entry_kind(path)? {
            Some(EntryKind::Dir) if !must_be_new => return Ok(false),
            Some(_) => {
                return Err(if must_be_new {
                    FsError::AlreadyExists(path.clone())
                } else {
                    FsError::NotADirectory(path.clone())
                });
            }
            None => validation::validate_new_name(path)?,
        }
        self.ensure_parents(path)?;
        let parent = validation::parent(path)?;
        let (folder, staged) = self.next_staging_path(&parent, "dir")?;
        self.backend
            .create_dir(&staged)
            .map_err(|source| io_error(Op::Create, &staged, source))?;
        let id = self.required_id(&staged, Op::Stat)?;
        self.record(JournalRecord::Mkdir {
            path: path.clone(),
            id,
        })?;
        self.rename_with_retry(&staged, path, false)?;
        self.prune_staging_folder(&folder)?;
        Ok(true)
    }

    fn remove(&mut self, path: &AbsPath, tree: bool) -> Result<bool, FsError> {
        validation::validate_target(path)?;
        self.reject_staging_path(path, true)?;
        let Some(kind) = self.entry_kind(path)? else {
            return Ok(false);
        };
        if kind == EntryKind::Dir && !tree {
            return Err(FsError::NotAFile(path.clone()));
        }
        if kind == EntryKind::File && tree {
            return Err(FsError::NotADirectory(path.clone()));
        }
        if kind == EntryKind::Dir && self.directory_contains_staging_folder(path)? {
            return Err(invalid(
                path,
                "a directory containing this transaction's staging folder cannot be removed",
            ));
        }
        let parent = validation::parent(path)?;
        let (folder, staged) = self.next_staging_path(&parent, "stage")?;
        let id = self.required_id(path, Op::Stat)?;
        self.record(JournalRecord::Stage {
            path: path.clone(),
            staged: staged.clone(),
            id,
        })?;
        self.rename_with_retry(path, &staged, false)?;
        self.prune_staging_folder(&folder)?;
        Ok(true)
    }

    fn preserve_target(&mut self, path: &AbsPath, kind: EntryKind) -> Result<bool, FsError> {
        let parent = validation::parent(path)?;
        let (folder, staged) = self.next_staging_path(&parent, "keep")?;
        let id = self.required_id(path, Op::Stat)?;
        if kind == EntryKind::File
            && !self
                .backend
                .is_readonly(path)
                .map_err(|source| io_error(Op::Stat, path, source))?
        {
            self.record(JournalRecord::Keep {
                path: path.clone(),
                staged: staged.clone(),
                id,
            })?;
            match self.backend.hard_link(path, &staged) {
                Ok(()) => {
                    if self
                        .backend
                        .file_id(&staged)
                        .map_err(|source| io_error(Op::Stat, &staged, source))?
                        != Some(id)
                    {
                        return Err(invalid(
                            &staged,
                            "retained hard link has an unexpected identity",
                        ));
                    }
                    return Ok(true);
                }
                Err(_)
                    if self
                        .backend
                        .file_id(&staged)
                        .map_err(|source| io_error(Op::Stat, &staged, source))?
                        .is_none() => {}
                Err(source) => return Err(transfer_error(Op::Create, path, &staged, source)),
            }
        }
        self.stage_existing(path, &staged, id)?;
        self.prune_staging_folder(&folder)?;
        Ok(false)
    }

    fn stage_existing(
        &mut self,
        path: &AbsPath,
        staged: &AbsPath,
        id: FileId,
    ) -> Result<(), FsError> {
        self.record(JournalRecord::Stage {
            path: path.clone(),
            staged: staged.clone(),
            id,
        })?;
        self.rename_with_retry(path, staged, false)
    }

    fn ensure_parents(&mut self, path: &AbsPath) -> Result<(), FsError> {
        let missing = validation::missing_parents(
            path,
            |current| self.entry_kind(current),
            |current| {
                self.backend
                    .is_directory_following(current)
                    .map_err(|source| io_error(Op::Stat, current, source))
            },
        )?;
        if missing.is_empty() {
            return Ok(());
        }
        for directory in &missing {
            validation::validate_new_name(directory)?;
        }
        let base = validation::parent(&missing[0])?;
        let (folder, staged_root) = self.next_staging_path(&base, "parents")?;
        self.backend
            .create_dir(&staged_root)
            .map_err(|source| io_error(Op::Create, &staged_root, source))?;
        let mut staged_dir = staged_root.clone();
        for (index, destination) in missing.iter().enumerate() {
            if index > 0 {
                let name = destination
                    .file_name()
                    .ok_or_else(|| invalid(destination, "directory path has no final component"))?;
                staged_dir = staged_dir.join(name).map_err(FsError::Path)?;
                self.backend
                    .create_dir(&staged_dir)
                    .map_err(|source| io_error(Op::Create, &staged_dir, source))?;
            }
            let id = self.required_id(&staged_dir, Op::Stat)?;
            self.record(JournalRecord::Mkdir {
                path: destination.clone(),
                id,
            })?;
        }
        self.rename_with_retry(&staged_root, &missing[0], false)?;
        self.prune_staging_folder(&folder)
    }

    fn ensure_staging_folder(&mut self, parent: &AbsPath) -> Result<(AbsPath, FileId), FsError> {
        let folder = self.staging_folder_path(parent)?;
        if let Some((_, expected)) = self
            .staging_folders
            .iter()
            .rev()
            .find(|(path, _)| path.eq_ignore_case(&folder))
        {
            match self
                .backend
                .file_id(&folder)
                .map_err(|source| io_error(Op::Stat, &folder, source))?
            {
                Some(found) if found == *expected => return Ok((folder, *expected)),
                Some(_) => return Err(invalid(&folder, "staging folder identity changed")),
                None => {
                    self.staging_folders
                        .retain(|(path, _)| !path.eq_ignore_case(&folder));
                }
            }
        } else if self.entry_kind(&folder)?.is_some() {
            return Err(FsError::AlreadyExists(folder));
        }
        self.backend
            .create_dir(&folder)
            .map_err(|source| io_error(Op::Create, &folder, source))?;
        let id = self.required_id(&folder, Op::Stat)?;
        self.record(JournalRecord::Folder {
            path: folder.clone(),
            id,
        })?;
        self.staging_folders.push((folder.clone(), id));
        Ok((folder, id))
    }

    fn next_staging_path(
        &mut self,
        parent: &AbsPath,
        suffix: &str,
    ) -> Result<(AbsPath, AbsPath), FsError> {
        let (folder, _) = self.ensure_staging_folder(parent)?;
        loop {
            let number = self.temp_number;
            self.temp_number = self
                .temp_number
                .checked_add(1)
                .ok_or_else(|| invalid(&folder, "staging item counter overflowed"))?;
            let temp = folder
                .join(format!("{number}.{suffix}"))
                .map_err(FsError::Path)?;
            if self
                .backend
                .file_id(&temp)
                .map_err(|source| io_error(Op::Stat, &temp, source))?
                .is_none()
            {
                return Ok((folder, temp));
            }
        }
    }

    fn prune_staging_folder(&mut self, folder: &AbsPath) -> Result<(), FsError> {
        let owned_id = self
            .staging_folders
            .iter()
            .rev()
            .find(|(path, _)| path.eq_ignore_case(folder))
            .map(|(_, id)| *id);
        let Some(id) = owned_id else {
            return Ok(());
        };
        match self
            .backend
            .file_id(folder)
            .map_err(|source| io_error(Op::Stat, folder, source))?
        {
            None => {
                self.staging_folders
                    .retain(|(path, _)| !path.eq_ignore_case(folder));
                Ok(())
            }
            Some(found) if found == id => {
                if self
                    .backend
                    .is_directory_empty(folder)
                    .map_err(|source| io_error(Op::Stat, folder, source))?
                {
                    self.remove_empty_dir(folder)?;
                    self.staging_folders
                        .retain(|(path, _)| !path.eq_ignore_case(folder));
                }
                Ok(())
            }
            Some(_) => Err(invalid(folder, "staging folder identity changed")),
        }
    }

    fn staging_folder_path(&self, parent: &AbsPath) -> Result<AbsPath, FsError> {
        parent
            .join(format!(".fwin-txn-{}", self.transaction_id))
            .map_err(FsError::Path)
    }

    fn directory_contains_staging_folder(&self, directory: &AbsPath) -> Result<bool, FsError> {
        for (folder, expected) in &self.staging_folders {
            if folder
                .parent()
                .is_some_and(|parent| parent.eq_ignore_case(directory))
                && self
                    .backend
                    .file_id(folder)
                    .map_err(|source| io_error(Op::Stat, folder, source))?
                    == Some(*expected)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn reject_staging_path(&self, path: &AbsPath, reject_ancestors: bool) -> Result<(), FsError> {
        for (folder, _) in &self.staging_folders {
            if path
                .ancestors()
                .any(|ancestor| ancestor.eq_ignore_case(folder))
                || (reject_ancestors
                    && folder
                        .ancestors()
                        .any(|ancestor| ancestor.eq_ignore_case(path)))
            {
                return Err(invalid(
                    path,
                    "operation overlaps this transaction's staging folder",
                ));
            }
        }
        Ok(())
    }

    fn entry_kind(&self, path: &AbsPath) -> Result<Option<EntryKind>, FsError> {
        self.backend
            .entry_kind(path)
            .map_err(|source| io_error(Op::Stat, path, source))
    }

    fn required_id(&self, path: &AbsPath, op: Op) -> Result<FileId, FsError> {
        self.backend
            .file_id(path)
            .map_err(|source| io_error(op, path, source))?
            .ok_or_else(|| io_error(op, path, io::Error::from(io::ErrorKind::NotFound)))
    }

    fn record(&mut self, record: JournalRecord) -> Result<(), FsError> {
        self.records.push(record.clone());
        self.journal.append(&record)
    }

    fn rename_with_retry(
        &self,
        from: &AbsPath,
        to: &AbsPath,
        replace: bool,
    ) -> Result<(), FsError> {
        match self.backend.rename_with_retry(
            from,
            to,
            replace,
            self.retry_policy,
            Some(&self.cancel_token),
        ) {
            Ok(()) => Ok(()),
            Err(RetryError::Cancelled) => Err(FsError::Cancelled),
            Err(RetryError::Io(source)) => Err(transfer_error(Op::Rename, from, to, source)),
        }
    }

    fn remove_empty_dir(&self, path: &AbsPath) -> Result<(), FsError> {
        match self
            .backend
            .remove_dir_with_retry(path, self.retry_policy, Some(&self.cancel_token))
        {
            Ok(()) => Ok(()),
            Err(RetryError::Cancelled) => Err(FsError::Cancelled),
            Err(RetryError::Io(source)) => Err(io_error(Op::Remove, path, source)),
        }
    }
}

fn is_descendant(parent: &AbsPath, path: &AbsPath) -> bool {
    path.ancestors()
        .skip(1)
        .any(|ancestor| ancestor.eq_ignore_case(parent))
}

fn invalid(path: &AbsPath, reason: impl Into<String>) -> FsError {
    FsError::Invalid {
        path: path.clone(),
        reason: reason.into(),
    }
}

fn io_error(op: Op, path: &AbsPath, source: io::Error) -> FsError {
    FsError::Io {
        op,
        path: path.clone(),
        source,
    }
}

fn transfer_error(op: Op, from: &AbsPath, to: &AbsPath, source: io::Error) -> FsError {
    FsError::Transfer {
        op,
        from: from.clone(),
        to: to.clone(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, fs, path::Path};

    use fwin_path::AbsPath;

    use super::{Existing, Operations, Written};
    use crate::{sys::backend::SystemBackend, txn::journal::Journal};

    fn abs(path: &Path) -> Result<AbsPath, fwin_path::PathError> {
        AbsPath::new(path)
    }

    fn operations<'a>(
        root: &AbsPath,
        backend: &'a SystemBackend,
    ) -> Result<Operations<'a>, Box<dyn Error>> {
        let journal_dir = root.join("journals")?;
        fs::create_dir(journal_dir.as_path())?;
        let journal = Journal::create(
            &journal_dir,
            false,
            crate::sys::fault::FaultInjector::default(),
        )?;
        Ok(Operations::new(journal, backend))
    }

    #[test]
    fn write_replace_and_undo_restore_the_original() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let target = root.join("target.txt")?;
        fs::write(target.as_path(), b"original")?;
        let mut operations = operations(&root, &backend)?;
        assert!(matches!(
            operations.write(&target, b"ignored", Existing::Fail),
            Err(crate::FsError::AlreadyExists(_))
        ));
        assert_eq!(
            operations.write(&target, b"ignored", Existing::Skip)?,
            Written::Skipped
        );
        assert_eq!(fs::read(target.as_path())?, b"original");
        assert_eq!(
            operations.write(&target, b"replacement", Existing::Replace)?,
            Written::Replaced
        );
        assert_eq!(fs::read(target.as_path())?, b"replacement");
        let records = operations.records().to_vec();
        drop(operations);
        let failures = super::undo::undo(&records, &backend);
        assert!(failures.is_empty(), "rollback failures: {failures:?}");
        assert_eq!(fs::read(target.as_path())?, b"original");
        Ok(())
    }

    #[test]
    fn write_creates_parents_and_rollback_removes_them() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let target = root.join("missing\\nested\\target.txt")?;
        let mut operations = operations(&root, &backend)?;
        assert_eq!(
            operations.write(&target, b"complete", Existing::Fail)?,
            Written::Created
        );
        assert_eq!(fs::read(target.as_path())?, b"complete");
        for record in operations.records() {
            if let crate::txn::journal::JournalRecord::Folder { path, .. } = record {
                assert!(
                    !path.as_path().exists(),
                    "empty staging folder remains: {path}"
                );
            }
        }
        let records = operations.records().to_vec();
        drop(operations);
        let failures = super::undo::undo(&records, &backend);
        assert!(failures.is_empty(), "rollback failures: {failures:?}");
        assert!(!target.as_path().exists());
        assert!(!root.join("missing")?.as_path().exists());
        Ok(())
    }

    #[test]
    fn rename_replacement_is_reversible_and_skip_preserves_source() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let source = root.join("source.txt")?;
        let target = root.join("target.txt")?;
        fs::write(source.as_path(), b"source")?;
        fs::write(target.as_path(), b"target")?;
        let mut operations = operations(&root, &backend)?;
        assert_eq!(
            operations.rename(&source, &target, Existing::Skip)?,
            Written::Skipped
        );
        assert!(source.as_path().exists());
        assert_eq!(
            operations.rename(&source, &target, Existing::Replace)?,
            Written::Replaced
        );
        assert!(!source.as_path().exists());
        assert_eq!(fs::read(target.as_path())?, b"source");
        let records = operations.records().to_vec();
        drop(operations);
        assert!(super::undo::undo(&records, &backend).is_empty());
        assert_eq!(fs::read(source.as_path())?, b"source");
        assert_eq!(fs::read(target.as_path())?, b"target");
        Ok(())
    }

    #[test]
    fn rename_rejects_directory_over_file() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let source = root.join("source")?;
        let target = root.join("target")?;
        fs::create_dir(source.as_path())?;
        fs::write(target.as_path(), b"target")?;
        let mut operations = operations(&root, &backend)?;

        assert!(matches!(
            operations.rename(&source, &target, Existing::Replace),
            Err(crate::FsError::NotADirectory(path)) if path == target
        ));
        assert!(operations.records().is_empty());
        assert!(source.as_path().is_dir());
        assert_eq!(fs::read(target.as_path())?, b"target");
        Ok(())
    }

    #[test]
    fn removals_are_staged_and_restored_by_undo() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let directory = root.join("tree")?;
        let child = directory.join("child.txt")?;
        fs::create_dir(directory.as_path())?;
        fs::write(child.as_path(), b"kept")?;
        let mut operations = operations(&root, &backend)?;
        assert!(operations.remove_tree(&directory)?);
        assert!(!directory.as_path().exists());
        let records = operations.records().to_vec();
        drop(operations);
        assert!(super::undo::undo(&records, &backend).is_empty());
        assert_eq!(fs::read(child.as_path())?, b"kept");
        Ok(())
    }

    #[test]
    fn create_directories_and_remove_file_are_reversible() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let directory = root.join("created\\nested")?;
        let file = root.join("removed.txt")?;
        fs::write(file.as_path(), b"restore")?;
        let mut operations = operations(&root, &backend)?;
        assert!(operations.create_dir(&directory)?);
        assert!(!operations.create_dir(&directory)?);
        assert!(matches!(
            operations.create_dir_new(&directory),
            Err(crate::FsError::AlreadyExists(_))
        ));
        assert!(operations.remove_file(&file)?);
        assert!(!operations.remove_file(&file)?);
        assert!(!file.as_path().exists());
        let records = operations.records().to_vec();
        drop(operations);
        let failures = super::undo::undo(&records, &backend);
        assert!(failures.is_empty(), "rollback failures: {failures:?}");
        assert!(!directory.as_path().exists());
        assert_eq!(fs::read(file.as_path())?, b"restore");
        Ok(())
    }

    #[test]
    fn file_and_directory_operations_reject_wrong_entry_kinds() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let directory = root.join("directory")?;
        let file = root.join("file.txt")?;
        fs::create_dir(directory.as_path())?;
        fs::write(file.as_path(), b"file")?;
        let mut operations = operations(&root, &backend)?;
        assert!(matches!(
            operations.write(&directory, b"bad", Existing::Replace),
            Err(crate::FsError::NotAFile(_))
        ));
        assert!(matches!(
            operations.remove_file(&directory),
            Err(crate::FsError::NotAFile(_))
        ));
        assert!(matches!(
            operations.remove_tree(&file),
            Err(crate::FsError::NotADirectory(_))
        ));
        Ok(())
    }

    #[test]
    fn rename_rejects_a_hard_link_to_itself_and_a_directory_into_itself()
    -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let root = abs(temp.path())?;
        let backend = SystemBackend;
        let source = root.join("source.txt")?;
        let alias = root.join("alias.txt")?;
        let directory = root.join("directory")?;
        let child = directory.join("child")?;
        fs::write(source.as_path(), b"same item")?;
        fs::hard_link(source.as_path(), alias.as_path())?;
        fs::create_dir(directory.as_path())?;
        let mut operations = operations(&root, &backend)?;
        assert!(matches!(
            operations.rename(&source, &alias, Existing::Replace),
            Err(crate::FsError::Invalid { .. })
        ));
        assert!(matches!(
            operations.rename(&directory, &child, Existing::Replace),
            Err(crate::FsError::Invalid { .. })
        ));
        assert!(source.as_path().exists());
        assert!(alias.as_path().exists());
        assert!(directory.as_path().exists());
        Ok(())
    }
}
