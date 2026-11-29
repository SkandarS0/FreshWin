use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::{LayoutError, Result};

/// What `create_all` should do with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seed {
    /// Leave it alone: the layout only records where it lives (the default).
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

    /// True if bulk creation (`Dir::create_all`) should not touch this file.
    pub fn is_skipped(&self) -> bool {
        self.seed == Seed::Skip
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// Creates the file if it is missing. An existing file is left untouched.
    pub fn create(&self) -> Result<()> {
        self.ensure_not_dir()?;
        if self.path.exists() {
            return Ok(());
        }
        self.write()
    }

    /// Writes the file even if it already exists, replacing its contents.
    pub fn force_create(&self) -> Result<()> {
        self.ensure_not_dir()?;
        self.write()
    }

    /// Used by the generated `create_children`: honors `Seed::Skip`.
    #[doc(hidden)]
    pub fn create_for_bulk(&self, force: bool) -> Result<()> {
        match (self.seed, force) {
            (Seed::Skip, _) => Ok(()),
            (_, true) => self.force_create(),
            (_, false) => self.create(),
        }
    }

    fn ensure_not_dir(&self) -> Result<()> {
        if self.path.is_dir() {
            return Err(LayoutError::NotAFile {
                path: self.path.clone(),
            });
        }
        Ok(())
    }

    fn write(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|source| LayoutError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let content = match self.seed {
            Seed::Content(text) => text,
            Seed::Empty | Seed::Skip => "",
        };

        fs::write(&self.path, content).map_err(|source| LayoutError::WriteFile {
            path: self.path.clone(),
            source,
        })
    }
}
