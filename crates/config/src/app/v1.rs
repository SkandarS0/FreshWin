use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, bon::Builder)]
pub struct AppConfigV1 {
    pub project: String,
}
