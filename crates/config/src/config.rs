use std::path::Path;

use fwin_fs::{Existing, FsError, Transaction, Written, read_to_string};
use serde::Serialize;

use crate::{ConfigError, versioned};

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

    /// Reads a config file with an unscoped, path-based filesystem read.
    fn read(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = read_to_string(path).map_err(|error| ConfigError::Read(error).at(path))?;
        Self::parse(&text).map_err(|e| e.at(path))
    }

    /// Writes a config file as the latest version, replacing it transactionally.
    fn write(&self, tx: &mut Transaction<'_>, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        let path = path.as_ref();
        let text = self.render().map_err(|e| e.at(path))?;
        tx.write(path, text.as_bytes(), Existing::Replace)
            .map(|_| ())
            .map_err(|error| ConfigError::Write(error).at(path))
    }

    /// Creates a config file only when the target does not already exist.
    ///
    /// Returns `true` if the file was created, or `false` if it was left alone.
    /// The transaction creates any missing parent directories.
    fn create(
        &self,
        tx: &mut Transaction<'_>,
        path: impl AsRef<Path>,
    ) -> Result<bool, ConfigError> {
        let path = path.as_ref();
        let text = self.render().map_err(|e| e.at(path))?;
        tx.write(path, text.as_bytes(), Existing::Skip)
            .map(|written| written == Written::Created)
            .map_err(|error| ConfigError::Write(error).at(path))
    }

    /// Reads the config file, passes it to `edit`, writes the result back as
    /// the latest version, and returns it.
    ///
    /// The file must already exist, and nothing is written if reading fails.
    ///
    /// The read and write use the same transaction and lock.
    fn update(
        tx: &mut Transaction<'_>,
        path: impl AsRef<Path>,
        edit: impl FnOnce(Self) -> Self,
    ) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = read_transaction(tx, path)?;
        let config = edit(Self::parse(&text).map_err(|error| error.at(path))?);
        config.write(tx, path)?;
        Ok(config)
    }

    /// Reads the config file, or returns the default if the file does not
    /// exist. Any other failure (permissions, bad TOML, newer version) is
    /// still an error. This is an unscoped, path-based read.
    fn read_or_default(path: impl AsRef<Path>) -> Result<Self, ConfigError>
    where
        Self: Default,
    {
        match Self::read(path) {
            Err(error)
                if matches!(
                    error.root(),
                    ConfigError::Read(error) if error.is_not_found()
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
        tx: &mut Transaction<'_>,
        path: impl AsRef<Path>,
        edit: impl FnOnce(Self) -> Self,
    ) -> Result<Self, ConfigError>
    where
        Self: Default,
    {
        let path = path.as_ref();
        let text = match read_transaction(tx, path) {
            Ok(text) => text,
            Err(error)
                if matches!(
                    error.root(),
                    ConfigError::Read(fs_error) if fs_error.is_not_found()
                ) =>
            {
                let config = edit(Self::default());
                config.write(tx, path)?;
                return Ok(config);
            }
            Err(error) => return Err(error),
        };
        let config = edit(Self::parse(&text).map_err(|error| error.at(path))?);
        config.write(tx, path)?;
        Ok(config)
    }
}

fn read_transaction(tx: &Transaction<'_>, path: &Path) -> Result<String, ConfigError> {
    tx.read_to_string(path)
        .map_err(|error: FsError| ConfigError::Read(error).at(path))
}
