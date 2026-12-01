//! Reading and atomically writing config files.

use std::{
    fs,
    io::{self, Write},
    path::Path,
    thread,
    time::Duration,
};

use tempfile::NamedTempFile;

use crate::ConfigError;

pub(crate) fn read(path: &Path) -> Result<String, ConfigError> {
    fs::read_to_string(path).map_err(|e| ConfigError::Read(e).at(path))
}

pub(crate) fn write(path: &Path, text: &str) -> Result<(), ConfigError> {
    write_atomic(path, text.as_bytes()).map_err(|e| ConfigError::Write(e).at(path))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path has no file name",
        ));
    }
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };

    // A uniquely named temp file in the destination directory (so the rename
    // stays on one filesystem). It is deleted on drop if never persisted, so
    // failures leave nothing behind and concurrent writers never collide.
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    persist_with_retry(tmp, path)
}

fn persist_with_retry(mut tmp: NamedTempFile, to: &Path) -> io::Result<()> {
    const ATTEMPTS: u32 = 5;
    let mut attempt = 0;
    loop {
        match tmp.persist(to) {
            Ok(_) => return Ok(()),
            Err(e) if attempt + 1 < ATTEMPTS && is_transient(&e.error) => {
                attempt += 1;
                tmp = e.file;
                thread::sleep(Duration::from_millis(20 * u64::from(attempt)));
            }
            Err(e) => return Err(e.error),
        }
    }
}

/// Windows: 5 = ERROR_ACCESS_DENIED, 32 = ERROR_SHARING_VIOLATION,
/// 33 = ERROR_LOCK_VIOLATION. These are typically another process (antivirus,
/// an editor, a file watcher) briefly holding the target open.
fn is_transient(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33))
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

        assert_eq!(
            fs::read_dir(dir.path())?.count(),
            1,
            "temp file left behind"
        );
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
