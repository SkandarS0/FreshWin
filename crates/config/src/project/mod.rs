mod v1;

use std::path::Path;

use crate::{ConfigError, FileFormat, file, versioned};

pub use v1::ProjectConfigV1 as ProjectConfig;

/// The version `render` and `write` produce.
const LATEST: u32 = 1;

impl ProjectConfig {
    /// Parses config text of any known version, upgrading it to the latest.
    pub fn parse(text: &str, format: FileFormat) -> Result<Self, ConfigError> {
        match versioned::peek_version(text, format, LATEST)? {
            1 => versioned::read(text, format, 1),
            other => Err(ConfigError::UnknownVersion(other)),
        }
    }

    /// Renders the config as the latest version.
    pub fn render(&self, format: FileFormat) -> Result<String, ConfigError> {
        versioned::write(self, format, LATEST)
    }

    /// Reads a TOML config file. Use [`read_as`](Self::read_as) for another format.
    pub fn read(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::read_as(path, FileFormat::default())
    }

    /// Reads a config file in the given format.
    pub fn read_as(path: impl AsRef<Path>, format: FileFormat) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = file::read(path)?;
        Self::parse(&text, format).map_err(|e| e.at(path))
    }

    /// Writes a TOML config file. Use [`write_as`](Self::write_as) for another format.
    pub fn write(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        self.write_as(path, FileFormat::default())
    }

    /// Writes a config file in the given format, replacing it atomically.
    pub fn write_as(&self, path: impl AsRef<Path>, format: FileFormat) -> Result<(), ConfigError> {
        let path = path.as_ref();
        let text = self.render(format).map_err(|e| e.at(path))?;
        file::write(path, &text)
    }

    /// Reads the TOML config file, lets `edit` change it, and writes it back
    /// as the latest version. Returns whatever `edit` returns.
    ///
    /// The file must already exist, and nothing is written if reading fails.
    /// Use [`update_as`](Self::update_as) for another format.
    pub fn update<R>(
        path: impl AsRef<Path>,
        edit: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, ConfigError> {
        Self::update_as(path, FileFormat::default(), edit)
    }

    /// Like [`update`](Self::update), in the given format.
    pub fn update_as<R>(
        path: impl AsRef<Path>,
        format: FileFormat,
        edit: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, ConfigError> {
        let path = path.as_ref();
        let mut config = Self::read_as(path, format)?;
        let result = edit(&mut config);
        config.write_as(path, format)?;
        Ok(result)
    }
}
