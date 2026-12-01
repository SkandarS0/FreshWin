//! The version handling shared by every config: read the `version` field,
//! deserialize a specific version, and write the latest one with its tag.

use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};

use crate::{ConfigError, FileFormat};

/// Reads only the `version` field and checks it is one this program can
/// handle (a canonical number that is not newer than `latest`).
pub(crate) fn peek_version(
    text: &str,
    format: FileFormat,
    latest: u32,
) -> Result<u32, ConfigError> {
    #[derive(Deserialize)]
    struct Peek {
        version: Option<RawVersion>,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RawVersion {
        Text(String),
        Other(IgnoredAny),
    }

    if text.trim().is_empty() {
        return Err(ConfigError::MissingVersion);
    }

    let peek: Peek = format.deserialize(text).map_err(|e| {
        if e.is_data() {
            ConfigError::NotAnObject
        } else {
            ConfigError::Syntax(e)
        }
    })?;

    let s = match peek.version {
        None => return Err(ConfigError::MissingVersion),
        Some(RawVersion::Text(s)) => s,
        Some(RawVersion::Other(_)) => {
            return Err(ConfigError::InvalidVersion("not a string".into()));
        }
    };
    // Digits only, no sign and no leading zeros, so each version has exactly
    // one spelling ("+1" and "01" would otherwise parse as 1).
    let canonical =
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    let found: u32 = canonical
        .then(|| s.parse().ok())
        .flatten()
        .ok_or_else(|| ConfigError::InvalidVersion(format!("`{s}`")))?;

    if found > latest {
        return Err(ConfigError::UnsupportedVersion { found, latest });
    }
    Ok(found)
}

/// Deserializes `text` as the struct of one specific version. `version` is
/// only used to label the error.
pub(crate) fn read<T: DeserializeOwned>(
    text: &str,
    format: FileFormat,
    version: u32,
) -> Result<T, ConfigError> {
    format
        .deserialize(text)
        .map_err(|error| ConfigError::Invalid { version, error })
}

/// Serializes `config` with a leading `version` field.
pub(crate) fn write<T: Serialize>(
    config: &T,
    format: FileFormat,
    version: u32,
) -> Result<String, ConfigError> {
    #[derive(Serialize)]
    struct Envelope<'a, C> {
        version: String,
        #[serde(flatten)]
        config: &'a C,
    }

    format
        .serialize(&Envelope {
            version: version.to_string(),
            config,
        })
        .map_err(ConfigError::Serialize)
}
