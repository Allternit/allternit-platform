//! Words to a definition, for `POST /flows/draft` (contract section 10.1). Step B10 fills this in.
//! It never saves. One repair attempt when the validator refuses the model's answer, then
//! `draft_failed`. A plan brain may be used only because a person tapped Create, so the route
//! proves the person first. No brain at all is `no_brain`.

use super::errors::FlowError;
use super::store::Result;
use crate::AppState;
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Words {
    pub words: String,
    /// The definition being changed, if there is one.
    pub current: Option<Value>,
    pub brain: Option<String>,
}

/// Returns `{definition, changes, problems}`.
pub async fn draft(state: &Arc<AppState>, owner: &str, words: &Words) -> Result<Value> {
    let _ = (state, owner, words);
    Err(FlowError::new("not_available"))
}
