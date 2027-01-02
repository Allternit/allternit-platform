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
    pub local_stt: LocalStt,
    pub managed_languages: Vec<String>,
    pub default_managed_routes: BTreeMap<String, String>,
    pub providers: Vec<Provider>,
    pub conversation_routes: BTreeMap<String, Vec<String>>,
    pub local_runtimes: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct LocalStt {
    pub tinyasr: TinyAsr,
    pub omnilingual: Omnilingual,
    pub errors: LocalSttErrors,
}

/// Wire values of the `code` field when a language cannot be recognized here.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSttErrors {
    pub language_unavailable: String,
    pub language_unknown: String,
}

/// Every TinyASR file is one gzip stream. Sizes and hashes are of the
/// compressed bytes; `file` is the name once unpacked.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TinyAsr {
    pub library_revision: String,
    pub model_revision: String,
    pub encoding: String,
    pub asset_base: String,
    pub upstream_base: String,
    /// Files every pack needs (pack `tinyasr-base`).
    pub base: Vec<ModelFile>,
    pub tinylid: LanguageDetector,
    pub packs: Vec<TinyAsrPack>,
    /// Base language code (or full variant, for Kurdish) to pack id.
    pub language_pack: BTreeMap<String, String>,
    /// Tags whose base code would pick the wrong language or script.
    pub language_aliases: BTreeMap<String, String>,
}

/// Meta's Omnilingual ASR, for languages TinyASR has no pack for. Only the
/// `languages` listed are tested and offered; the model itself has far more.
#[derive(Debug, Deserialize, Serialize)]
pub struct Omnilingual {
    /// Pack name in the voice service.
    pub pack: String,
    /// A `.tar.bz2`; size and hash are of the archive.
    #[serde(flatten)]
    pub model: ModelFile,
    /// Pinned upstream URL, used when the mirror does not answer.
    pub upstream: String,
    pub languages: Vec<String>,
    /// Shown to people with an "Early" label.
    pub early: bool,
    /// Where it runs. Every other surface answers `languageUnavailable`.
    pub surfaces: Vec<String>,
}

impl Omnilingual {
    /// The catalog's code for a language tag, by its base code.
    pub fn resolve(&self, tag: &str) -> Option<&str> {
        let tag = base_code(tag.trim());
        let mut listed = self.languages.iter();
        listed
            .find(|code| code.eq_ignore_ascii_case(tag))
            .map(String::as_str)
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ModelFile {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageDetector {
    #[serde(flatten)]
    pub model: ModelFile,
    /// A detection below this probability is `language_unknown`.
    pub min_probability: f32,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct TinyAsrPack {
    pub id: String,
    #[serde(flatten)]
    pub model: ModelFile,
    /// The codes the model file itself names, in its order.
    pub languages: Vec<String>,
    /// Whether the model has an end-of-turn head.
    pub eou: bool,
}

impl TinyAsr {
    /// Path under a mirror base; also the manifest `asset`.
    pub fn asset(&self, file: &ModelFile) -> String {
        format!("{}/{}.gz", self.asset_base, file.file)
    }

    /// Pinned upstream URL, used when the mirror does not answer.
    pub fn upstream(&self, file: &ModelFile) -> String {
        format!("{}/{}.gz", self.upstream_base, file.file)
    }

    /// The pack and the recognizer's own code for a language tag: an exact
    /// recognizer code, else an alias, else the base code. `None` means no
    /// pack covers it; callers must not substitute another language.
    pub fn resolve(&self, tag: &str) -> Option<(&TinyAsrPack, &str)> {
        let tag = tag.trim().replace('_', "-");
        let same = |code: &str| code.replace('_', "-").eq_ignore_ascii_case(&tag);
        let mut codes = self.packs.iter().flat_map(|p| &p.languages);
        let code = match codes.find(|code| same(code)) {
            Some(code) => code.as_str(),
            None => self.alias(&tag).unwrap_or_else(|| base_code(&tag)),
        };
        let id = self
            .pack_id(code)
            .or_else(|| self.pack_id(base_code(code)))?;
        let pack = self.packs.iter().find(|p| p.id == id)?;
        let mut listed = pack.languages.iter();
        let code = match listed.clone().find(|l| l.eq_ignore_ascii_case(code)) {
            Some(listed) => listed,
            None => listed.find(|l| base_code(l).eq_ignore_ascii_case(code))?,
        };
        Some((pack, code.as_str()))
    }

    /// Longest alias that is the tag or a prefix of it at a subtag boundary.
    fn alias(&self, tag: &str) -> Option<&str> {
        let mut prefix = tag;
        loop {
            let hit = self
                .language_aliases
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(prefix));
            if let Some((_, code)) = hit {
                return Some(code.as_str());
            }
            prefix = prefix.rsplit_once('-')?.0;
        }
    }

    fn pack_id(&self, code: &str) -> Option<&str> {
        self.language_pack
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(code))
            .map(|(_, id)| id.as_str())
    }
}

fn base_code(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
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
    fn tinyasr_resolves_app_locales_to_one_recognizer_code() {
        let asr = &catalog().local_stt.tinyasr;
        let got = |tag| {
            asr.resolve(tag)
                .map(|(pack, code)| (pack.id.as_str(), code))
        };
        for (tag, want) in [
            ("en-US", ("en-es-it-pt", "en")),
            ("fa_IR", ("fa", "fa")),
            ("km", ("en-km", "km")),
            ("uz", ("uz", "uz-Latn")),
            ("uz-Cyrl-UZ", ("uz", "uz-Cyrl")),
            ("zh-CN", ("zh", "zh-Hans")),
            ("zh-Hant-TW", ("zh", "zh-Hant")),
            ("zh-HK", ("zh", "zh-Hant")),
            ("sr-Latn-RS", ("bg-sr-hr-bs-sl-mk", "sr_latn")),
            ("nn-NO", ("nl-sv-no-da-is-af", "no-Nynorsk")),
            ("ckb-IQ", ("ku", "ku-Sorani")),
            ("ku-Kurmanji", ("ku", "ku-Kurmanji")),
        ] {
            assert_eq!(got(tag), Some(want), "{tag}");
        }
        // Never another language: no pack, an ambiguous tag, or nothing given.
        for tag in ["so", "om-ET", "ku", "auto", ""] {
            assert_eq!(got(tag), None, "{tag}");
        }
    }

    #[test]
    fn omnilingual_offers_only_tested_languages_tinyasr_lacks() {
        let local = &catalog().local_stt;
        let omni = &local.omnilingual;
        for tag in ["so", "so-SO", "SO_et"] {
            assert_eq!(omni.resolve(tag), Some("so"), "{tag}");
        }
        // In the model, but untested; or not Somali at all.
        for tag in ["om", "am", "en", "auto", "som", ""] {
            assert_eq!(omni.resolve(tag), None, "{tag}");
        }
        assert!(local.tinyasr.resolve("so").is_none());
        assert!(omni.early);
        assert_eq!(omni.surfaces, ["desktop"]);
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
