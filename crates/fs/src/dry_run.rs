use std::{fs, io, path::PathBuf};

use fwin_path::AbsPath;

use crate::{
    Existing, FsError, Op, Written,
    read::{self, EntryKind},
    scope,
    sys::backend::Backend,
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

    pub(crate) fn rename(
        &mut self,
        from: &AbsPath,
        to: &AbsPath,
        existing: Existing,
        backend: &dyn Backend,
    ) -> Result<Written, FsError> {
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
        let source_id = backend
            .file_id(from)
            .map_err(|source| io_error(Op::Stat, from, source))?;
        if source_id.is_some()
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
        self.ensure_parents(to)?;
        let destination_kind = self.entry_kind(to)?;
        if destination_kind == Some(EntryKind::Dir) {
            return Err(FsError::NotAFile(to.clone()));
        }
        let parent = validation::parent(to)?;
        if let (Some(source_id), Some(parent_id)) = (
            source_id,
            backend
                .file_id_following(&parent)
                .map_err(|source| io_error(Op::Stat, &parent, source))?,
        ) && source_id.volume_serial != parent_id.volume_serial
        {
            return Err(invalid(to, "cross-volume rename is not supported"));
        }
        let destination_exists = destination_kind.is_some();
        if destination_exists {
            match existing {
                Existing::Fail => return Err(FsError::AlreadyExists(to.clone())),
                Existing::Skip => return Ok(Written::Skipped),
                Existing::Replace => {}
            }
        } else {
            validation::validate_new_name(to)?;
        }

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
        self.set(to, Some(source_kind), None, false);
        for entry in moved_entries {
            self.set(&entry.path, entry.kind, entry.contents, entry.recursive);
        }
        self.set(
            from,
            None,
            None,
            matches!(source_kind, EntryKind::Dir | EntryKind::Link),
        );
        Ok(if destination_exists {
            Written::Replaced
        } else {
            Written::Created
        })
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
            |current| self.entry_kind(current),
            |current| Ok(fs::metadata(current.as_path()).is_ok_and(|metadata| metadata.is_dir())),
        )?;
        for directory in missing {
            validation::validate_new_name(&directory)?;
            self.set(&directory, Some(EntryKind::Dir), None, false);
        }
        Ok(())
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
