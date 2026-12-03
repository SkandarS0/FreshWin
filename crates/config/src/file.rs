//! Reading and atomically writing config files.

use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use tempfile::NamedTempFile;

use crate::ConfigError;

pub(crate) fn read(path: &Path) -> Result<String, ConfigError> {
    fs::read_to_string(path).map_err(|e| ConfigError::Read(e).at(path))
}

pub(crate) fn write(path: &Path, text: &str) -> Result<(), ConfigError> {
    write_atomic(path, text).map_err(|e| ConfigError::Write(e).at(path))
}

/// Writes to a temp file next to `path` and renames it into place, so a crash
/// can never leave a half-written config, and readers see the old file or the
/// new one, never something in between.
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(dir)?;

    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn write_creates_then_replaces_without_leftovers() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.toml");

        write(&path, "one")?;
        assert_eq!(read(&path)?, "one");
        write(&path, "two")?;
        assert_eq!(read(&path)?, "two");

        // Just the config: no temp file left behind.
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn write_creates_missing_parent_directories() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("a").join("b").join("config.toml");

        write(&path, "x")?;

        assert_eq!(read(&path)?, "x");
        Ok(())
    }

    #[test]
    fn read_error_names_the_file() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("missing.toml");

        let error = read(&path).err().ok_or("expected an error")?;

        assert_eq!(error.path(), Some(path.as_path()));
        assert!(matches!(error.root(), ConfigError::Read(_)));
        Ok(())
    }
}
