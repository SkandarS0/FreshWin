//! The version handling shared by every config: read the `version` field,
//! deserialize a specific version, and write the latest one with its tag.

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::ConfigError;

fn deserialize<T: DeserializeOwned>(text: &str) -> Result<T, toml::de::Error> {
    // Windows editors may prepend a UTF-8 BOM, which the parser does not accept.
    toml::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// Reads only the `version` field and checks it is not newer than `latest`.
pub(crate) fn peek_version(text: &str, latest: u32) -> Result<u32, ConfigError> {
    /// Just the `version` field of a config. Everything else is skipped.
    #[derive(Deserialize)]
    struct Peek {
        version: Option<u32>,
    }

    let peek: Peek = deserialize(text).map_err(ConfigError::Syntax)?;
    let found = peek.version.ok_or(ConfigError::MissingVersion)?;

    if found > latest {
        return Err(ConfigError::UnsupportedVersion { found, latest });
    }
    Ok(found)
}

/// Deserializes `text` as the struct of one specific version. `version` is
/// only used to label the error.
pub(crate) fn read<T: DeserializeOwned>(text: &str, version: u32) -> Result<T, ConfigError> {
    deserialize(text).map_err(|error| ConfigError::Invalid { version, error })
}

/// Serializes `config` with a leading `version` field.
pub(crate) fn write<T: Serialize>(config: &T, version: u32) -> Result<String, ConfigError> {
    #[derive(Serialize)]
    struct Envelope<'a, C> {
        version: u32,
        #[serde(flatten)]
        config: &'a C,
    }

    toml::to_string_pretty(&Envelope { version, config }).map_err(ConfigError::Serialize)
}
