use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use crate::error::{LayoutError, Result};

/// What the layout does with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seed {
    /// Never written by the layout: it only records where the file lives (the
    /// default). Neither `Dir::create_all` nor `File::create` /
    /// `File::force_create` touch it, so an existing file is never truncated.
    #[default]
    Skip,
    /// Create it empty.
    Empty,
    /// Create it with this content.
    Content(&'static str),
}

/// A file declared in a layout: where it lives and how it is seeded.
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

impl File {
    /// Used by the generated `build(...)` code, not usually called by hand.
    pub fn new(path: impl Into<PathBuf>, seed: Seed) -> Self {
        Self {
            path: path.into(),
            seed,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn seed(&self) -> Seed {
        self.seed
    }

    /// True for `Seed::Skip` files, which the layout never writes.
    pub fn is_skipped(&self) -> bool {
        self.seed == Seed::Skip
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// Creates the file if it is missing. An existing file is left untouched.
    ///
    /// Does nothing for a `Seed::Skip` file.
    pub fn create(&self) -> Result<()> {
        if self.is_skipped() {
            return Ok(());
        }
        self.create_parent()?;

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

    /// Writes the file even if it already exists, replacing its contents.
    ///
    /// Does nothing for a `Seed::Skip` file, so it can never truncate one.
    pub fn force_create(&self) -> Result<()> {
        if self.is_skipped() {
            return Ok(());
        }
        if self.path.is_dir() {
            return Err(LayoutError::NotAFile {
                path: self.path.clone(),
            });
        }
        self.create_parent()?;

        fs::write(&self.path, self.content()).map_err(|source| self.write_error(source))
    }

    /// Used by the generated `create_children`.
    #[doc(hidden)]
    pub fn create_for_bulk(&self, force: bool) -> Result<()> {
        if force {
            self.force_create()
        } else {
            self.create()
        }
    }

    fn content(&self) -> &'static str {
        match self.seed {
            Seed::Content(text) => text,
            Seed::Empty | Seed::Skip => "",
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

        existing.force_create()?;
        existing.create()?;
        missing.force_create()?;
        missing.create()?;

        assert_eq!(fs::read_to_string(existing.path())?, "keep me");
        assert!(!missing.exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn create_keeps_existing_and_force_create_replaces() -> TestResult {
        let dir = temp_dir()?;
        let file = File::new(dir.join("sub").join("a.txt"), Seed::Content("new"));

        file.create()?;
        assert_eq!(fs::read_to_string(file.path())?, "new");

        fs::write(file.path(), "old")?;
        file.create()?;
        assert_eq!(fs::read_to_string(file.path())?, "old");

        file.force_create()?;
        assert_eq!(fs::read_to_string(file.path())?, "new");
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn directory_in_the_way_is_an_error() -> TestResult {
        let dir = temp_dir()?;
        let file = File::new(dir.join("a"), Seed::Empty);
        fs::create_dir(file.path())?;

        assert!(matches!(file.create(), Err(LayoutError::NotAFile { .. })));
        assert!(matches!(
            file.force_create(),
            Err(LayoutError::NotAFile { .. })
        ));
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
