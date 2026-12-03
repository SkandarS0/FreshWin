mod v1;

use crate::{Config, ConfigError, versioned};

pub use v1::AppConfigV1 as AppConfig;

impl AppConfig {
    #[must_use]
    pub fn project(mut self, project: impl Into<String>) -> Self {
        self.project = project.into();
        self
    }
}

impl Config for AppConfig {
    const LATEST: u32 = 1;

    fn parse_version(version: u32, text: &str) -> Result<Self, ConfigError> {
        match version {
            1 => versioned::read(text, 1),
            other => Err(ConfigError::UnknownVersion(other)),
        }
    }
}
