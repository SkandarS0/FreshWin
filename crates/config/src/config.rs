use std::io;
use std::path::Path;

use serde::Serialize;

use crate::{ConfigError, file, versioned};

/// A versioned config file.
///
/// A config type only says what its latest version is and how to read an
/// older one; parsing, rendering, reading, writing and updating come with the
/// trait. Bring it into scope to call them: `use fwin_config::Config;`.
pub trait Config: Serialize + Sized {
    /// The version `render` and `write` produce.
    const LATEST: u32;

    /// Deserializes `text`, which is known to be `version` (never newer than
    /// [`LATEST`](Self::LATEST)), and upgrades it to `Self`.
    fn parse_version(version: u32, text: &str) -> Result<Self, ConfigError>;

    /// Parses config text of any known version, upgrading it to the latest.
    fn parse(text: &str) -> Result<Self, ConfigError> {
        let version = versioned::peek_version(text, Self::LATEST)?;
        Self::parse_version(version, text)
    }

    /// Renders the config as the latest version.
    fn render(&self) -> Result<String, ConfigError> {
        versioned::write(self, Self::LATEST)
    }

    /// Reads a config file.
    fn read(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = file::read(path)?;
        Self::parse(&text).map_err(|e| e.at(path))
    }

    /// Writes a config file as the latest version, replacing it atomically.
    fn write(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        let path = path.as_ref();
        let text = self.render().map_err(|e| e.at(path))?;
        file::write(path, &text)
    }

    /// Reads the config file, passes it to `edit`, writes the result back as
    /// the latest version, and returns it.
    ///
    /// The file must already exist, and nothing is written if reading fails.
    ///
    /// ```ignore
    /// let config = AppConfig::update(path, |c| c.project("other"))?;
    /// ```
    fn update(
        path: impl AsRef<Path>,
        edit: impl FnOnce(Self) -> Self,
    ) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let config = edit(Self::read(path)?);
        config.write(path)?;
        Ok(config)
    }

    /// Reads the config file, or returns the default if the file does not
    /// exist. Any other failure (permissions, bad TOML, newer version) is
    /// still an error.
    fn read_or_default(path: impl AsRef<Path>) -> Result<Self, ConfigError>
    where
        Self: Default,
    {
        match Self::read(path) {
            Err(error)
                if matches!(
                    error.root(),
                    ConfigError::Read(io) if io.kind() == io::ErrorKind::NotFound
                ) =>
            {
                Ok(Self::default())
            }
            other => other,
        }
    }

    /// Like [`update`](Self::update), but starts from the default when the
    /// file does not exist yet. The write creates the file and any missing
    /// parent directories.
    fn update_or_default(
        path: impl AsRef<Path>,
        edit: impl FnOnce(Self) -> Self,
    ) -> Result<Self, ConfigError>
    where
        Self: Default,
    {
        let path = path.as_ref();
        let config = edit(Self::read_or_default(path)?);
        config.write(path)?;
        Ok(config)
    }
}
