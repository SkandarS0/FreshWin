use serde::{Serialize, de::DeserializeOwned};

use crate::FormatError;

/// The syntax of a config file. TOML is the default everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum FileFormat {
    #[default]
    Toml,
    Json,
}

impl FileFormat {
    pub(crate) fn deserialize<T: DeserializeOwned>(self, text: &str) -> Result<T, FormatError> {
        // Windows editors may prepend a UTF-8 BOM, which neither parser accepts.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);

        match self {
            Self::Toml => toml::from_str(text).map_err(FormatError::TomlDe),
            Self::Json => serde_json::from_str(text).map_err(FormatError::Json),
        }
    }

    pub(crate) fn serialize<T: Serialize>(self, value: &T) -> Result<String, FormatError> {
        match self {
            Self::Toml => toml::to_string_pretty(value).map_err(FormatError::TomlSer),
            Self::Json => {
                let mut text = serde_json::to_string_pretty(value).map_err(FormatError::Json)?;
                text.push('\n');
                Ok(text)
            }
        }
    }
}
