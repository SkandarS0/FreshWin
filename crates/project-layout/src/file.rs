use std::{
    ffi::OsStr,
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::{
    error::{LayoutError, Result},
    layout::Overwrite,
};

/// What the layout does with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seed {
    /// Never written by the layout: it only records where the file lives (the
    /// default). Neither `Dir::create_all` nor `File::create` /
    /// `File::create_overwriting` touch it, so an existing file is never truncated.
    #[default]
    Skip,
    /// Create it with this content. An empty string creates an empty file.
    Content(&'static str),
}

/// A file in a layout: its path, and optionally the content it is created with.
///
/// What the layout does with the file is chosen with a `#[layout(...)]`
/// attribute on the field:
///
/// - `content = "..."` or `content_file = "path"`: the layout creates the file
///   with this content.
/// - `empty`: the layout creates an empty file.
/// - none of these: the layout only records where the file lives and never
///   creates or modifies it. Use this for files that another part of your
///   program writes.
///
/// A `File` is obtained as a field of a layout; it is not constructed
/// directly.
#[derive(Debug, Clone)]
pub struct File {
    path: PathBuf,
    seed: Seed,
}

impl AsRef<Path> for File {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<OsStr> for File {
    fn as_ref(&self) -> &OsStr {
        self.path.as_os_str()
    }
}

impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.path.display(), f)
    }
}

impl File {
    /// Used by `__private::new_file`; not part of the public API.
    pub(crate) fn new(path: impl Into<PathBuf>, seed: Seed) -> Self {
        Self {
            path: path.into(),
            seed,
        }
    }

    /// The file's path, which is the root joined with the names of every
    /// directory above it and the file's own name.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True for `Seed::Skip` files, which the layout never writes.
    pub(crate) fn is_skipped(&self) -> bool {
        self.seed == Seed::Skip
    }

    /// Returns `true` if the path exists and is a file.
    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// Creates the file with its seed content, and any missing parent
    /// directories, if the file does not exist yet. An existing file is left
    /// untouched.
    ///
    /// Does nothing for a file that has no seed content (see [`File`]).
    ///
    /// # Errors
    ///
    /// - [`LayoutError::NotAFile`] if a directory is at this path.
    /// - [`LayoutError::CreateDir`] if a parent directory cannot be created.
    /// - [`LayoutError::WriteFile`] if the file cannot be written. The file
    ///   was created by this call, so a partly written one is removed again.
    pub fn create(&self) -> Result<()> {
        if self.is_skipped() {
            return Ok(());
        }
        self.create_parent()?;
        self.write_new()
    }

    /// Writes the file with its seed content, and creates any missing parent
    /// directories, replacing the content of an existing file.
    ///
    /// Does nothing for a file that has no seed content, so it can never
    /// truncate a file the layout only tracks.
    ///
    /// The write is not atomic. An existing file is truncated before the new
    /// content is written, so a failed write can leave it empty or partly
    /// written, and the previous content is not restored.
    ///
    /// # Errors
    ///
    /// - [`LayoutError::NotAFile`] if a directory is at this path.
    /// - [`LayoutError::CreateDir`] if a parent directory cannot be created.
    /// - [`LayoutError::WriteFile`] if the file cannot be written. Unlike
    ///   [`create`](File::create), nothing is cleaned up afterwards.
    pub fn create_overwriting(&self) -> Result<()> {
        if self.is_skipped() {
            return Ok(());
        }
        self.create_parent()?;
        self.write_over()
    }

    /// Used by the generated `create_children`, through `__private`.
    pub(crate) fn create_for_bulk(&self, overwrite: Overwrite) -> Result<()> {
        if self.is_skipped() {
            return Ok(());
        }
        // The parent `Dir` was created just before its children, so it is not
        // created again for every file.
        match overwrite {
            Overwrite::Replace => self.write_over(),
            Overwrite::Keep => self.write_new(),
        }
    }

    fn write_new(&self) -> Result<()> {
        // `create_new` makes "does it exist?" and "create it" one atomic step.
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.path)
        {
            Ok(mut file) => {
                if let Err(source) = file.write_all(self.content().as_bytes()) {
                    let _ = fs::remove_file(&self.path);
                    return Err(self.write_error(source));
                }
                Ok(())
            }
            Err(source) => {
                if self.path.is_dir() {
                    return Err(LayoutError::NotAFile {
                        path: self.path.clone(),
                    });
                }
                if source.kind() == io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(self.write_error(source))
                }
            }
        }
    }

    fn write_over(&self) -> Result<()> {
        // Only look at the path after a failure: the common case is a plain write.
        fs::write(&self.path, self.content()).map_err(|source| {
            if self.path.is_dir() {
                LayoutError::NotAFile {
                    path: self.path.clone(),
                }
            } else {
                self.write_error(source)
            }
        })
    }

    fn content(&self) -> &'static str {
        match self.seed {
            Seed::Content(text) => text,
            Seed::Skip => "",
        }
    }

    fn create_parent(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|source| LayoutError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        Ok(())
    }

    fn write_error(&self, source: io::Error) -> LayoutError {
        LayoutError::WriteFile {
            path: self.path.clone(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    fn temp_dir() -> std::result::Result<PathBuf, io::Error> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fwin-layout-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn skip_is_never_written() -> TestResult {
        let dir = temp_dir()?;
        let existing = File::new(dir.join("keep.txt"), Seed::Skip);
        fs::write(existing.path(), "keep me")?;
        let missing = File::new(dir.join("missing.txt"), Seed::Skip);

        existing.create_overwriting()?;
        existing.create()?;
        missing.create_overwriting()?;
        missing.create()?;

        assert_eq!(fs::read_to_string(existing.path())?, "keep me");
        assert!(!missing.exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn create_keeps_existing_and_create_overwriting_replaces() -> TestResult {
        let dir = temp_dir()?;
        let file = File::new(dir.join("sub").join("a.txt"), Seed::Content("new"));

        file.create()?;
        assert_eq!(fs::read_to_string(file.path())?, "new");

        fs::write(file.path(), "old")?;
        file.create()?;
        assert_eq!(fs::read_to_string(file.path())?, "old");

        file.create_overwriting()?;
        assert_eq!(fs::read_to_string(file.path())?, "new");
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn directory_in_the_way_is_an_error() -> TestResult {
        let dir = temp_dir()?;
        let file = File::new(dir.join("a"), Seed::Content(""));
        fs::create_dir(file.path())?;

        assert!(matches!(file.create(), Err(LayoutError::NotAFile { .. })));
        assert!(matches!(
            file.create_overwriting(),
            Err(LayoutError::NotAFile { .. })
        ));
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
