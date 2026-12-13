//! Speech catalog shared by local voice and managed translation. Catalogued
//! adapters are not readiness claims; each host still checks packs, credentials,
//! language support, permissions, consent and budgets before running an adapter.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub version: u32,
    pub name: String,
    pub modes: Vec<Mode>,
    pub local_stt_selections: BTreeMap<String, String>,
    pub managed_languages: Vec<String>,
    pub default_managed_routes: BTreeMap<String, String>,
    pub providers: Vec<Provider>,
    pub conversation_routes: BTreeMap<String, Vec<String>>,
    pub local_runtimes: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Mode {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub roles: Vec<String>,
    pub processing: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stt_mode: Option<String>,
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("catalog.json"))
            .expect("checked-in Speech catalog must be valid")
    })
}

pub fn provider(id: &str) -> Option<&'static Provider> {
    catalog().providers.iter().find(|p| p.id == id)
}

/// The profile name remains stable while the configured model can be replaced.
/// Reject unknown selections instead of silently choosing a different model.
pub fn local_stt_model(selection: &str) -> Option<&'static str> {
    catalog()
        .local_stt_selections
        .get(selection)
        .map(String::as_str)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechOp {
    Stt,
    Tts,
    LiveStt,
}
impl SpeechOp {
    pub fn parse(op: &str) -> Option<Self> {
        match op {
            "stt" => Some(Self::Stt),
            "tts" => Some(Self::Tts),
            "liveStt" => Some(Self::LiveStt),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Tts => "tts",
            Self::LiveStt => "liveStt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedProvider {
    Addis,
    Azure,
    OpenaiCompat,
}
impl ManagedProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Addis => "addis",
            Self::Azure => "azure",
            Self::OpenaiCompat => "openai_compat",
        }
    }
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "addis" => Some(Self::Addis),
            "azure" => Some(Self::Azure),
            "openai_compat" => Some(Self::OpenaiCompat),
            _ => None,
        }
    }
    pub fn supports(self, op: SpeechOp) -> bool {
        provider(self.as_str()).is_some_and(|p| p.roles.iter().any(|r| r == op.key()))
    }
}

pub fn default_managed_provider(language: &str) -> Option<ManagedProvider> {
    catalog()
        .default_managed_routes
        .get(language)
        .and_then(|id| ManagedProvider::parse(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_local_selection_does_not_fall_back_to_english() {
        assert_eq!(local_stt_model("light"), Some("moonshine-tiny-en"));
        assert_eq!(local_stt_model("not-installed"), None);
    }

    #[test]
    fn translation_routing_preserves_language_and_live_capabilities() {
        assert_eq!(default_managed_provider("om"), Some(ManagedProvider::Addis));
        assert_eq!(default_managed_provider("xx"), None);
        assert!(ManagedProvider::Addis.supports(SpeechOp::LiveStt));
        assert!(!ManagedProvider::Azure.supports(SpeechOp::LiveStt));
        assert!(!ManagedProvider::OpenaiCompat.supports(SpeechOp::LiveStt));
    }
}
