use std::path::{Path, PathBuf};

use fwin_path_name::validate_component;

use crate::FsError;

/// How the old file is kept when `Overwrite::Backup` replaces it.
///
/// A backup is a single generation: the previous backup of the same name is
/// replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backup {
    /// Append this text to the file name: with `.bak`, `fwin.toml` is kept as
    /// `fwin.toml.bak` in the same directory.
    Suffix(String),
}

impl Backup {
    /// Keeps the old file next to the target, with `suffix` appended to its
    /// name.
    pub fn suffix(suffix: impl Into<String>) -> Self {
        Self::Suffix(suffix.into())
    }

    /// Where the old copy of `path` goes.
    ///
    /// # Errors
    ///
    /// Fails if the result would not be a valid single Windows file name, or
    /// would be `path` itself.
    pub(crate) fn target_for(&self, path: &Path) -> Result<PathBuf, FsError> {
        let Self::Suffix(suffix) = self;
        let invalid = |reason: String| FsError::Invalid {
            path: path.to_path_buf(),
            reason,
        };

        if suffix.is_empty() {
            return Err(invalid("the backup suffix must not be empty".into()));
        }
        let name = path.file_name().ok_or_else(|| FsError::not_a_file(path))?;
        let mut backup_name = name.to_os_string();
        backup_name.push(suffix);

        validate_component(&backup_name.to_string_lossy())
            .map_err(|why| invalid(format!("backup name {why}")))?;
        Ok(path.with_file_name(backup_name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_the_suffix_to_the_file_name() {
        let target = Backup::suffix(".bak").target_for(Path::new("dir/fwin.toml"));
        assert_eq!(target.ok(), Some(PathBuf::from("dir/fwin.toml.bak")));
    }

    #[test]
    fn rejects_suffixes_that_do_not_make_a_valid_name() {
        for suffix in ["", "/x", "\\x", ":s", ".", " "] {
            let result = Backup::suffix(suffix).target_for(Path::new("dir/f.txt"));
            assert!(matches!(result, Err(FsError::Invalid { .. })), "{suffix:?}");
        }
    }
}
