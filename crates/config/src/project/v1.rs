use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, bon::Builder)]
#[builder(on(String, into))]
pub struct ProjectConfigV1 {
    #[serde(default)]
    #[builder(default)]
    pub description: String,
}
