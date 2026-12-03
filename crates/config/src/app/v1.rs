use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, bon::Builder)]
#[builder(on(String, into))]
pub struct AppConfigV1 {
    #[builder(default)]
    #[serde(default)]
    pub project: String,
}
