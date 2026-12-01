use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, bon::Builder)]
pub struct ProjectConfigV1 {
    #[serde(default)]
    pub description: String,
}
