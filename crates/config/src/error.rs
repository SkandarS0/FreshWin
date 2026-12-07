use std::path::{Path, PathBuf};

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

    /// Invalid TOML, or a `version` that is not a non-negative number.
    #[error("failed to parse config: {0}")]
    Syntax(toml::de::Error),

    #[error("config has no `version` field")]
    MissingVersion,

    #[error(
        "config version {found} is newer than the latest supported version {latest}; \
         upgrade this program or use a config written by an older one"
    )]
    UnsupportedVersion { found: u32, latest: u32 },

    #[error("config version {0} is not a known version")]
    UnknownVersion(u32),

    /// The version is known, but the fields don't match its struct.
    #[error("invalid config (version {version}): {error}")]
    Invalid {
        version: u32,
        error: toml::de::Error,
    },

    #[error("failed to serialize config: {0}")]
    Serialize(toml::ser::Error),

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
