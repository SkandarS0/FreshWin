use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FormatError {
    #[error(transparent)]
    Json(serde_json::Error),

    #[error(transparent)]
    TomlDe(toml::de::Error),

    #[error(transparent)]
    TomlSer(toml::ser::Error),
}

impl FormatError {
    /// serde_json reports "valid JSON of the wrong shape" (for example a
    /// top-level array) as a data error, as opposed to a syntax error.
    pub(crate) fn is_data(&self) -> bool {
        matches!(self, Self::Json(e) if e.is_data())
    }
}

/// Every variant's message already includes the underlying error, so none of
/// them expose it through `Error::source()`; that keeps chain-printing
/// reporters (anyhow, eyre, miette) from showing the same text twice.
/// Match on the variant, or use [`ConfigError::root`], to reach the cause.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    #[error("failed to read config: {0}")]
    Read(std::io::Error),

    #[error("failed to write config: {0}")]
    Write(std::io::Error),

    #[error("failed to parse config: {0}")]
    Syntax(FormatError),

    #[error("config must be an object at the top level")]
    NotAnObject,

    #[error("config has no `version` field")]
    MissingVersion,

    #[error("invalid `version` ({0}): expected a version number string such as \"1\"")]
    InvalidVersion(String),

    #[error(
        "config version {found} is newer than the latest supported version {latest}; \
         upgrade this program or use a config written by an older one"
    )]
    UnsupportedVersion { found: u32, latest: u32 },

    #[error("config version {0} is not a known version")]
    UnknownVersion(u32),

    #[error("invalid config (version {version}): {error}")]
    Invalid { version: u32, error: FormatError },

    #[error("failed to serialize config: {0}")]
    Serialize(FormatError),

    #[error("{}: {error}", .path.display())]
    File {
        path: PathBuf,
        error: Box<ConfigError>,
    },
}

impl ConfigError {
    pub(crate) fn at(self, path: &Path) -> Self {
        Self::File {
            path: path.to_owned(),
            error: Box::new(self),
        }
    }

    /// The file this error is about, if it came from a path-based operation.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File { path, .. } => Some(path),
            _ => None,
        }
    }

    /// The error with any file-path wrapper removed, for matching on the
    /// actual failure.
    pub fn root(&self) -> &ConfigError {
        match self {
            Self::File { error, .. } => error.root(),
            other => other,
        }
    }
}
