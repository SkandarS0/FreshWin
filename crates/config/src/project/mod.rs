mod v1;

use crate::{Config, ConfigError, versioned};

pub use v1::ProjectConfigV1 as ProjectConfig;

impl ProjectConfig {
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

impl Config for ProjectConfig {
    const LATEST: u32 = 1;

    fn parse_version(version: u32, text: &str) -> Result<Self, ConfigError> {
        match version {
            1 => versioned::read(text, 1),
            other => Err(ConfigError::UnknownVersion(other)),
        }
    }
}
