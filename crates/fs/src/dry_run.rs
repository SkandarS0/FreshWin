use std::{fs, io, path::PathBuf};

use fwin_path::AbsPath;

use crate::{
    CopyOptions, Existing, FsError, Op, Written,
    read::{self, EntryKind},
    scope,
    sys::{FileId, backend::Backend, file_size},
    txn::validation,
};

#[derive(Clone)]
struct OverlayEntry {
    path: AbsPath,
    kind: Option<EntryKind>,
    contents: Option<Vec<u8>>,
    recursive: bool,
}

struct Redirect {
    destination: AbsPath,
    source: AbsPath,
}

#[derive(Default)]
pub(crate) struct DryRun {
    entries: Vec<OverlayEntry>,
    redirects: Vec<Redirect>,
    tree_masks: Vec<AbsPath>,
    scope: Option<AbsPath>,
}

impl DryRun {
    pub(crate) fn new(scope: Option<AbsPath>) -> Self {
        Self {
            scope,
            ..Self::default()
        }
    }

    pub(crate) fn entry_kind(&self, path: &AbsPath) -> Result<Option<EntryKind>, FsError> {
        if let Some(entry) = self.exact(path) {
            return Ok(entry.kind);
        }
        if self.check_parent_overlay(path)? {
            return Ok(None);
        }
        let path = self.redirected(path).unwrap_or_else(|| path.clone());
        self.check_backing_path(&path, false)?;
        read::entry_kind(path.as_path())
    }

    pub(crate) fn read_to_string(&self, path: &AbsPath) -> Result<String, FsError> {
        if let Some(entry) = self.exact(path) {
            if entry.kind.is_none() {
                return Err(io_error(
                    Op::Read,
                    path,
                    io::Error::from(io::ErrorKind::NotFound),
                ));
            }
            if let Some(contents) = &entry.contents {
                return String::from_utf8(contents.clone()).map_err(|error| {
                    io_error(
                        Op::Read,
                        path,
                        io::Error::new(io::ErrorKind::InvalidData, error),
                    )
                });
            }
        }
        if self.check_parent_overlay(path)? {
            return Err(io_error(
                Op::Read,
                path,
                io::Error::from(io::ErrorKind::NotFound),
            ));
        }
        let source = self.redirected(path).unwrap_or_else(|| path.clone());
        self.check_backing_path(&source, true)?;
        fs::read_to_string(source.as_path()).map_err(|source| io_error(Op::Read, path, source))
    }

    pub(crate) fn create_dir(
        &mut self,
        path: &AbsPath,
        must_be_new: bool,
    ) -> Result<bool, FsError> {
        validation::validate_target(path)?;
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
        self.set(path, Some(EntryKind::Dir), None, false);
        Ok(true)
    }

    pub(crate) fn write(
        &mut self,
        path: &AbsPath,
        contents: &[u8],
        existing: Existing,
    ) -> Result<Written, FsError> {
        validation::validate_target(path)?;
        self.ensure_parents(path)?;
        let target_kind = self.entry_kind(path)?;
        if target_kind == Some(EntryKind::Dir) {
            return Err(FsError::NotAFile(path.clone()));
        }
        let is_existing = target_kind.is_some();
        if is_existing {
            match existing {
                Existing::Fail => return Err(FsError::AlreadyExists(path.clone())),
                Existing::Skip => return Ok(Written::Skipped),
                Existing::Replace => {}
            }
        } else {
            validation::validate_new_name(path)?;
        }
        self.set(path, Some(EntryKind::File), Some(contents.to_vec()), false);
        Ok(if is_existing {
            Written::Replaced
        } else {
            Written::Created
        })
    }

    pub(crate) fn copy_file(
        &mut self,
        from: &AbsPath,
        to: &AbsPath,
        options: &CopyOptions,
        backend: &dyn Backend,
    ) -> Result<(Written, u64), FsError> {
        validation::validate_target(from)?;
        validation::validate_target(to)?;
        if from.eq_ignore_case(to) {
            return Err(invalid(
                to,
                "source and destination identify the same filesystem item",
            ));
        }
        let source_kind = self
            .entry_kind(from)?
            .ok_or_else(|| io_error(Op::Stat, from, io::Error::from(io::ErrorKind::NotFound)))?;
        let source_path = self.redirected(from).unwrap_or_else(|| from.clone());
        let source_contents = self.exact(from).and_then(|entry| entry.contents.clone());
        if source_kind != EntryKind::File
            && !(source_kind == EntryKind::Link
                && backend
                    .is_file_following(&source_path)
                    .map_err(|source| io_error(Op::Stat, &source_path, source))?)
        {
            return Err(FsError::NotAFile(from.clone()));
        }
        let source_id = if source_contents.is_some() {
            None
        } else {
            backend
                .file_id_following(&source_path)
                .map_err(|source| io_error(Op::Stat, &source_path, source))?
        };
        let destination_is_tombstoned = self.exact(to).is_some_and(|entry| entry.kind.is_none());
        if !destination_is_tombstoned
            && source_id.is_some()
            && backend
                .file_id_following(to)
                .map_err(|source| io_error(Op::Stat, to, source))?
                == source_id
        {
            return Err(invalid(
                to,
                "source and destination identify the same filesystem item",
            ));
        }
        let destination_kind = self.entry_kind(to)?;
        if destination_kind == Some(EntryKind::Dir) {
            return Err(FsError::NotAFile(to.clone()));
        }
        let destination_exists = destination_kind.is_some();
        if destination_exists {
            match options.existing {
                Existing::Fail => return Err(FsError::AlreadyExists(to.clone())),
                Existing::Skip => return Ok((Written::Skipped, 0)),
                Existing::Replace => {}
            }
        } else {
            validation::validate_new_name(to)?;
        }
        let bytes = match &source_contents {
            Some(contents) => contents.len() as u64,
            None => file_size(source_path.as_path())
                .map_err(|source| io_error(Op::Stat, &source_path, source))?,
        };
        self.ensure_parents(to)?;
        self.set(to, Some(EntryKind::File), source_contents, false);
        if self.exact(to).is_some_and(|entry| entry.contents.is_none()) {
            self.redirects.push(Redirect {
                destination: to.clone(),
                source: source_path,
            });
        }
        Ok((
            if destination_exists {
                Written::Replaced
            } else {
                Written::Created
            },
            bytes,
        ))
    }

    pub(crate) fn rename(
        &mut self,
        from: &AbsPath,
        to: &AbsPath,
        existing: Existing,
        backend: &dyn Backend,
    ) -> Result<(Written, u64), FsError> {
        validation::validate_target(from)?;
        validation::validate_target(to)?;
        let source_kind = self
            .entry_kind(from)?
            .ok_or_else(|| io_error(Op::Stat, from, io::Error::from(io::ErrorKind::NotFound)))?;
        if from.eq_ignore_case(to)
            || to.starts_with_ignore_case(from) && source_kind == EntryKind::Dir
        {
            return Err(invalid(to, "source and destination overlap"));
        }
        let source_path = self.redirected(from).unwrap_or_else(|| from.clone());
        let source_contents = self.exact(from).and_then(|entry| entry.contents.clone());
        let source_id = if source_contents.is_some() {
            None
        } else {
            backend
                .file_id(&source_path)
                .map_err(|source| io_error(Op::Stat, &source_path, source))?
        };
        let destination_is_tombstoned = self.exact(to).is_some_and(|entry| entry.kind.is_none());
        if !destination_is_tombstoned
            && source_id.is_some()
            && backend
                .file_id(to)
                .map_err(|source| io_error(Op::Stat, to, source))?
                == source_id
        {
            return Err(invalid(
                to,
                "source and destination identify the same filesystem item",
            ));
        }
        let destination_kind = self.entry_kind(to)?;
        if destination_kind == Some(EntryKind::Dir) {
            return Err(FsError::NotAFile(to.clone()));
        }
        if source_kind == EntryKind::Dir && destination_kind == Some(EntryKind::File) {
            return Err(FsError::NotADirectory(to.clone()));
        }
        let source_parent = validation::parent(&source_path)?;
        let target_parent = validation::parent(to)?;
        let cross_volume = !same_volume(source_id, &source_parent, &target_parent, backend)?;
        if cross_volume && source_kind != EntryKind::File {
            return Err(invalid(
                to,
                "cross-volume directory or link rename is not supported",
            ));
        }
        let destination_exists = destination_kind.is_some();
        if destination_exists {
            match existing {
                Existing::Fail => return Err(FsError::AlreadyExists(to.clone())),
                Existing::Skip => return Ok((Written::Skipped, 0)),
                Existing::Replace => {}
            }
        } else {
            validation::validate_new_name(to)?;
        }
        let bytes = if cross_volume {
            match &source_contents {
                Some(contents) => contents.len() as u64,
                None => file_size(source_path.as_path())
                    .map_err(|source| io_error(Op::Stat, &source_path, source))?,
            }
        } else {
            0
        };
        self.ensure_parents(to)?;

        let moved_entries: Vec<OverlayEntry> = self
            .entries
            .iter()
            .filter(|entry| entry.path.starts_with_ignore_case(from))
            .filter_map(|entry| {
                replace_prefix(&entry.path, from, to).map(|path| OverlayEntry {
                    path,
                    kind: entry.kind,
                    contents: entry.contents.clone(),
                    recursive: entry.recursive,
                })
            })
            .collect();
        let source_base = self.redirected(from).unwrap_or_else(|| from.clone());
        self.redirects.push(Redirect {
            destination: to.clone(),
            source: source_base,
        });
        self.set(to, Some(source_kind), source_contents, false);
        for entry in moved_entries {
            self.set(&entry.path, entry.kind, entry.contents, entry.recursive);
        }
        self.set(
            from,
            None,
            None,
            matches!(source_kind, EntryKind::Dir | EntryKind::Link),
        );
        Ok((
            if destination_exists {
                Written::Replaced
            } else {
                Written::Created
            },
            bytes,
        ))
    }

    pub(crate) fn remove(&mut self, path: &AbsPath, tree: bool) -> Result<bool, FsError> {
        validation::validate_target(path)?;
        let Some(kind) = self.entry_kind(path)? else {
            return Ok(false);
        };
        if kind == EntryKind::Dir && !tree {
            return Err(FsError::NotAFile(path.clone()));
        }
        if kind == EntryKind::File && tree {
            return Err(FsError::NotADirectory(path.clone()));
        }
        self.set(
            path,
            None,
            None,
            kind == EntryKind::Link || tree && kind == EntryKind::Dir,
        );
        Ok(true)
    }

    fn ensure_parents(&mut self, path: &AbsPath) -> Result<(), FsError> {
        let missing = validation::missing_parents(
            path,
            |current| self.entry_kind_for_parent(current),
            |current| Ok(fs::metadata(current.as_path()).is_ok_and(|metadata| metadata.is_dir())),
        )?;
        for directory in missing {
            validation::validate_new_name(&directory)?;
            self.set(&directory, Some(EntryKind::Dir), None, false);
        }
        Ok(())
    }

    fn entry_kind_for_parent(&self, path: &AbsPath) -> Result<Option<EntryKind>, FsError> {
        if let Some(scope_root) = &self.scope {
            let resolved = scope::resolve(path, true)?;
            if scope_root.starts_with_ignore_case(&resolved)
                && !scope_root.eq_ignore_case(&resolved)
            {
                if let Some(entry) = self.exact(path) {
                    return Ok(entry.kind);
                }
                return read::entry_kind(path.as_path());
            }
        }
        self.entry_kind(path)
    }

    fn check_parent_overlay(&self, path: &AbsPath) -> Result<bool, FsError> {
        if self.tree_masks.iter().any(|mask| {
            path.starts_with_ignore_case(mask)
                && !path.eq_ignore_case(mask)
                && !self.redirects.iter().any(|redirect| {
                    redirect.destination.starts_with_ignore_case(mask)
                        && path.starts_with_ignore_case(&redirect.destination)
                })
        }) {
            return Ok(true);
        }
        for ancestor in path.ancestors().skip(1) {
            if let Some(entry) = self.exact(&ancestor) {
                if entry.kind.is_none() && entry.recursive {
                    return Ok(true);
                }
                if let Some(kind) = entry.kind
                    && kind != EntryKind::Dir
                    && !(kind == EntryKind::Link
                        && self
                            .redirected(&ancestor)
                            .unwrap_or_else(|| ancestor.clone())
                            .as_path()
                            .metadata()
                            .is_ok_and(|metadata| metadata.is_dir()))
                {
                    return Err(FsError::NotADirectory(ancestor));
                }
            }
        }
        Ok(false)
    }

    fn exact(&self, path: &AbsPath) -> Option<&OverlayEntry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.path.eq_ignore_case(path))
    }

    fn redirected(&self, path: &AbsPath) -> Option<AbsPath> {
        let redirect = self
            .redirects
            .iter()
            .rev()
            .find(|redirect| path.starts_with_ignore_case(&redirect.destination))?;
        replace_prefix(path, &redirect.destination, &redirect.source)
    }

    fn set(
        &mut self,
        path: &AbsPath,
        kind: Option<EntryKind>,
        contents: Option<Vec<u8>>,
        recursive: bool,
    ) {
        if recursive {
            self.entries
                .retain(|entry| !entry.path.starts_with_ignore_case(path));
            self.redirects
                .retain(|redirect| !redirect.destination.starts_with_ignore_case(path));
            self.tree_masks.push(path.clone());
        }
        self.entries
            .retain(|entry| !entry.path.eq_ignore_case(path));
        self.entries.push(OverlayEntry {
            path: path.clone(),
            kind,
            contents,
            recursive,
        });
    }

    fn check_backing_path(&self, path: &AbsPath, follow_final: bool) -> Result<(), FsError> {
        if let Some(scope_root) = &self.scope {
            scope::check(scope_root, path, follow_final)?;
        }
        Ok(())
    }
}

fn same_volume(
    source_id: Option<FileId>,
    source_parent: &AbsPath,
    target_parent: &AbsPath,
    backend: &dyn Backend,
) -> Result<bool, FsError> {
    let source_id = match source_id {
        Some(id) => id,
        None => nearest_existing_id(source_parent, backend)?,
    };
    let target_id = nearest_existing_id(target_parent, backend)?;
    Ok(source_id.volume_serial == target_id.volume_serial)
}

fn nearest_existing_id(path: &AbsPath, backend: &dyn Backend) -> Result<FileId, FsError> {
    let mut current = path.clone();
    loop {
        if let Some(id) = backend
            .file_id_following(&current)
            .map_err(|source| io_error(Op::Stat, &current, source))?
        {
            return Ok(id);
        }
        if current.is_root() {
            return Err(io_error(
                Op::Stat,
                &current,
                io::Error::from(io::ErrorKind::NotFound),
            ));
        }
        current = validation::parent(&current)?;
    }
}

fn replace_prefix(path: &AbsPath, prefix: &AbsPath, replacement: &AbsPath) -> Option<AbsPath> {
    if !path.starts_with_ignore_case(prefix) {
        return None;
    }
    let remaining: PathBuf = path
        .as_path()
        .components()
        .skip(prefix.as_path().components().count())
        .collect();
    replacement.join(remaining).ok()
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

#[cfg(test)]
mod tests {
    use std::{error::Error, fs};

    use super::*;
    use crate::{
        CancelToken, Existing,
        sys::{
            FileId,
            backend::{Backend, SystemBackend},
        },
    };

    struct VolumeBackend {
        source: Option<AbsPath>,
        source_parent: AbsPath,
        destination_parent: AbsPath,
        system: SystemBackend,
    }

    impl Backend for VolumeBackend {
        fn file_id(&self, path: &AbsPath) -> io::Result<Option<FileId>> {
            if self
                .source
                .as_ref()
                .is_some_and(|source| source.eq_ignore_case(path))
            {
                return Ok(Some(file_id(1)));
            }
            self.system.file_id(path)
        }

        fn file_id_following(&self, path: &AbsPath) -> io::Result<Option<FileId>> {
            if path.eq_ignore_case(&self.source_parent) {
                return Ok(Some(file_id(1)));
            }
            if path.eq_ignore_case(&self.destination_parent) {
                return Ok(Some(file_id(2)));
            }
            self.system.file_id_following(path)
        }

        fn is_file_following(&self, path: &AbsPath) -> io::Result<bool> {
            self.system.is_file_following(path)
        }

        fn entry_kind(&self, path: &AbsPath) -> io::Result<Option<EntryKind>> {
            self.system.entry_kind(path)
        }

        fn rename(&self, from: &AbsPath, to: &AbsPath, replace: bool) -> io::Result<()> {
            self.system.rename(from, to, replace)
        }

        fn remove_file(&self, path: &AbsPath) -> io::Result<()> {
            self.system.remove_file(path)
        }

        fn remove_dir(&self, path: &AbsPath) -> io::Result<()> {
            self.system.remove_dir(path)
        }

        fn remove_dir_all(&self, path: &AbsPath) -> io::Result<()> {
            self.system.remove_dir_all(path)
        }

        fn create_dir(&self, path: &AbsPath) -> io::Result<()> {
            self.system.create_dir(path)
        }

        fn create_file(&self, path: &AbsPath, contents: &[u8], durable: bool) -> io::Result<()> {
            self.system.create_file(path, contents, durable)
        }

        fn copy_file(
            &self,
            source: &AbsPath,
            destination: &AbsPath,
            cancel: &CancelToken,
            progress: &mut dyn FnMut(u64, u64) -> bool,
        ) -> io::Result<()> {
            self.system.copy_file(source, destination, cancel, progress)
        }

        fn hard_link(&self, source: &AbsPath, target: &AbsPath) -> io::Result<()> {
            self.system.hard_link(source, target)
        }

        fn is_readonly(&self, path: &AbsPath) -> io::Result<bool> {
            self.system.is_readonly(path)
        }

        fn is_directory_following(&self, path: &AbsPath) -> io::Result<bool> {
            self.system.is_directory_following(path)
        }

        fn is_directory_empty(&self, path: &AbsPath) -> io::Result<bool> {
            self.system.is_directory_empty(path)
        }
    }

    fn file_id(volume_serial: u64) -> FileId {
        FileId {
            volume_serial,
            identifier: [0; 16],
        }
    }

    fn assert_cross_volume(result: Result<(Written, u64), FsError>) {
        assert!(matches!(
            result,
            Err(FsError::Invalid { reason, .. })
                if reason == "cross-volume directory or link rename is not supported"
        ));
    }

    #[test]
    fn dry_run_rename_preserves_virtual_file_contents() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source = AbsPath::new(temp.path().join("source.txt"))?;
        let target = AbsPath::new(temp.path().join("target.txt"))?;
        let mut dry_run = DryRun::default();
        dry_run.write(&source, b"planned", Existing::Fail)?;

        dry_run.rename(&source, &target, Existing::Fail, &SystemBackend)?;

        assert_eq!(dry_run.read_to_string(&target)?, "planned");
        Ok(())
    }

    #[test]
    fn dry_run_rename_can_swap_back_existing_file() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source = AbsPath::new(temp.path().join("source.txt"))?;
        let target = AbsPath::new(temp.path().join("target.txt"))?;
        fs::write(source.as_path(), b"source")?;
        let mut dry_run = DryRun::default();

        dry_run.rename(&source, &target, Existing::Fail, &SystemBackend)?;
        dry_run.rename(&target, &source, Existing::Fail, &SystemBackend)?;

        assert_eq!(dry_run.entry_kind(&source)?, Some(EntryKind::File));
        assert_eq!(dry_run.entry_kind(&target)?, None);
        Ok(())
    }

    #[test]
    fn dry_run_rename_can_swap_back_existing_directory() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source = AbsPath::new(temp.path().join("source"))?;
        let target = AbsPath::new(temp.path().join("target"))?;
        fs::create_dir(source.as_path())?;
        let mut dry_run = DryRun::default();

        dry_run.rename(&source, &target, Existing::Fail, &SystemBackend)?;
        dry_run.rename(&target, &source, Existing::Fail, &SystemBackend)?;

        assert_eq!(dry_run.entry_kind(&source)?, Some(EntryKind::Dir));
        assert_eq!(dry_run.entry_kind(&target)?, None);
        Ok(())
    }

    #[test]
    fn dry_run_rename_rejects_directory_over_file() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source = AbsPath::new(temp.path().join("source"))?;
        let target = AbsPath::new(temp.path().join("target"))?;
        fs::create_dir(source.as_path())?;
        fs::write(target.as_path(), b"target")?;
        let mut dry_run = DryRun::default();

        assert!(matches!(
            dry_run.rename(&source, &target, Existing::Replace, &SystemBackend),
            Err(FsError::NotADirectory(path)) if path == target
        ));
        assert!(source.as_path().is_dir());
        assert_eq!(fs::read(target.as_path())?, b"target");
        Ok(())
    }

    #[test]
    fn dry_run_rename_checks_nearest_existing_destination_parent() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source_parent = AbsPath::new(temp.path().join("source"))?;
        let destination_parent = AbsPath::new(temp.path().join("destination"))?;
        fs::create_dir(source_parent.as_path())?;
        fs::create_dir(destination_parent.as_path())?;
        let source = source_parent.join("source.txt")?;
        fs::write(source.as_path(), b"source")?;
        let target = destination_parent.join("new\\target.txt")?;
        let backend = VolumeBackend {
            source: Some(source.clone()),
            source_parent,
            destination_parent: destination_parent.clone(),
            system: SystemBackend,
        };

        let mut dry_run = DryRun::default();
        let result = dry_run.rename(&source, &target, Existing::Fail, &backend)?;

        assert_eq!(result, (Written::Created, b"source".len() as u64));
        assert_eq!(dry_run.read_to_string(&target)?, "source");
        assert_eq!(
            dry_run.entry_kind(&destination_parent.join("new")?)?,
            Some(EntryKind::Dir)
        );
        assert!(!target.as_path().exists());
        Ok(())
    }

    #[test]
    fn rejected_cross_volume_rename_does_not_add_destination_parents() -> Result<(), Box<dyn Error>>
    {
        let temp = tempfile::tempdir()?;
        let source_parent = AbsPath::new(temp.path().join("source"))?;
        let destination_parent = AbsPath::new(temp.path().join("destination"))?;
        fs::create_dir(source_parent.as_path())?;
        fs::create_dir(destination_parent.as_path())?;
        let source = source_parent.join("source-dir")?;
        fs::create_dir(source.as_path())?;
        let new_parent = destination_parent.join("new")?;
        let target = new_parent.join("target.txt")?;
        let backend = VolumeBackend {
            source: Some(source.clone()),
            source_parent,
            destination_parent,
            system: SystemBackend,
        };
        let mut dry_run = DryRun::default();

        let result = dry_run.rename(&source, &target, Existing::Fail, &backend);

        assert_cross_volume(result);
        assert_eq!(dry_run.entry_kind(&new_parent)?, None);
        Ok(())
    }

    #[test]
    fn dry_run_rename_previews_cross_volume_virtual_file() -> Result<(), Box<dyn Error>> {
        let temp = tempfile::tempdir()?;
        let source_parent = AbsPath::new(temp.path().join("source"))?;
        let destination_parent = AbsPath::new(temp.path().join("destination"))?;
        fs::create_dir(source_parent.as_path())?;
        fs::create_dir(destination_parent.as_path())?;
        let source = source_parent.join("planned.txt")?;
        let target = destination_parent.join("new\\target.txt")?;
        let backend = VolumeBackend {
            source: None,
            source_parent,
            destination_parent,
            system: SystemBackend,
        };
        let mut dry_run = DryRun::default();
        dry_run.write(&source, b"planned", Existing::Fail)?;

        let result = dry_run.rename(&source, &target, Existing::Fail, &backend)?;

        assert_eq!(result, (Written::Created, b"planned".len() as u64));
        assert_eq!(dry_run.read_to_string(&target)?, "planned");
        assert_eq!(dry_run.entry_kind(&target)?, Some(EntryKind::File));
        Ok(())
    }
}
