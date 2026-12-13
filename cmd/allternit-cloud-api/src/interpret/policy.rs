use super::types::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Grant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub input_ms: i64,
    pub output_ms: i64,
    pub turns: i64,
    pub spend_microusd: i64,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub version: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub addis_voice: String,
    #[serde(default)]
    pub azure_endpoint: String,
    #[serde(default)]
    pub openrouter_base: String,
    pub accounts: BTreeMap<String, Grant>,
    pub plans: BTreeMap<String, Grant>,
    /// Operator-approved price ceilings, not a subscription price. Integer micro-USD.
    pub text_input_per_million: i64,
    pub text_output_per_million: i64,
    pub image_per_frame: i64,
    pub azure_stt_per_minute: i64,
    pub azure_tts_per_million_chars: i64,
    pub addis_asr_per_char: i64,
    pub addis_tts_per_minute: i64,
    pub max_asr_chars_per_utterance: i64,
    /// Evidence key is language.operation (text, vision, stt, tts, liveStt).
    pub validation: BTreeMap<String, String>,
    pub azure_voices: BTreeMap<String, String>,
    pub browser_origins: Vec<String>,
    pub addis_download_hosts: Vec<String>,
}
impl Policy {
    pub fn load() -> Result<Self> {
        if std::env::var("ALLTERNIT_INTERPRET_ENABLED").ok().as_deref() != Some("true") {
            return Err(unavailable());
        }
        let path = std::env::var("ALLTERNIT_INTERPRET_POLICY_PATH").map_err(|_| {
            Error::new(
                503,
                "policy-unconfigured",
                "Interpret policy is not configured.",
            )
        })?;
        let bytes = std::fs::read(path).map_err(|_| {
            Error::new(
                503,
                "policy-unconfigured",
                "Interpret policy is unreadable.",
            )
        })?;
        if bytes.len() > 65536 {
            return Err(bad("Policy exceeds 64 KiB."));
        }
        let mut p: Self = serde_json::from_slice(&bytes)
            .map_err(|_| Error::new(503, "policy-unconfigured", "Interpret policy is invalid."))?;
        let rates = [
            p.text_input_per_million,
            p.text_output_per_million,
            p.image_per_frame,
            p.azure_stt_per_minute,
            p.azure_tts_per_million_chars,
            p.addis_asr_per_char,
            p.addis_tts_per_minute,
            p.max_asr_chars_per_utterance,
        ];
        if p.plans.values().any(|g| g.label.is_some())
            || p.accounts
                .values()
                .any(|g| g.label.as_deref().is_some_and(|v| v != DEMO_GRANT_LABEL))
            || p.version.is_empty()
            || p.version.len() > 128
            || rates.iter().any(|n| *n <= 0 || *n > 1_000_000_000)
            || p.accounts.values().chain(p.plans.values()).any(|g| {
                [g.input_ms, g.output_ms, g.turns, g.spend_microusd]
                    .iter()
                    .any(|n| *n < 0 || *n > 1_000_000_000_000_000)
            })
        {
            return Err(Error::new(
                503,
                "policy-unconfigured",
                "Interpret policy has invalid bounds.",
            ));
        }
        p.model = env("ALLTERNIT_INTERPRET_MODEL").unwrap_or_default();
        p.addis_voice =
            env("ALLTERNIT_INTERPRET_ADDIS_OM_VOICE").unwrap_or_else(|| "om-bikila".into());
        p.azure_endpoint = env("ALLTERNIT_INTERPRET_AZURE_ENDPOINT").unwrap_or_default();
        p.openrouter_base =
            env("OPENROUTER_BASE_URL").unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
        if !p.model.is_empty() && p.model != "openai/gpt-4o-2024-11-20" {
            return Err(Error::new(
                503,
                "policy-unconfigured",
                "Configured model lacks an approved token-accounting profile.",
            ));
        }
        Ok(p)
    }
    // A test evidence id is never sufficient to unlock another account.
    pub fn scoped(mut self, payer: &str) -> Self {
        if !self.is_demo(payer) {
            self.validation.retain(|_, id| id != DEMO_GRANT_LABEL);
        }
        self
    }
    pub fn is_demo(&self, user: &str) -> bool {
        self.accounts.get(user).and_then(|g| g.label.as_deref()) == Some(DEMO_GRANT_LABEL)
    }
    pub async fn grant(&self, db: &sqlx::PgPool, user: &str) -> Result<Grant> {
        let plan = crate::services::voice_usage::plan_for_user(db, user)
            .await
            .map_err(|_| {
                Error::new(
                    503,
                    "storage-unavailable",
                    "Account entitlement is unavailable.",
                )
            })?;
        self.accounts
            .get(user)
            .or_else(|| self.plans.get(&plan))
            .cloned()
            .ok_or_else(|| {
                Error::new(
                    402,
                    "usage-cap-reached",
                    "Interpret is not enabled for this account.",
                )
            })
    }
    pub fn capability(&self, language: &str, op: &str) -> Value {
        if op == "text" || op == "vision" {
            return self.text_capability(language, op);
        }
        let Some(sop) = SpeechOp::parse(op) else {
            return json!({"state":"unsupported","reason":"language-unsupported"});
        };
        let Some(route) = speech_route(language, sop) else {
            return json!({"state":"unsupported","reason":"language-unsupported","tts":"unsupported"});
        };
        let provider = route.provider.as_str();
        let evidence = self
            .validation
            .get(&format!("{language}.{op}"))
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .map(|s| s.as_str());
        let out = |state: &str, reason: Option<&str>, tts: std::result::Result<(), &str>| {
            let mut v = json!({
                "state": state,
                "provider": provider,
                "sttMode": route.stt_mode().as_str(),
                "tts": if tts.is_ok() { "ready" } else { "unsupported" },
            });
            if let Some(r) = reason {
                v["reason"] = json!(r);
            }
            if let Err(r) = tts {
                v["ttsReason"] = json!(r);
            }
            if let Some(id) = evidence {
                v["evidence"] = json!(evidence_kind(id));
                v["evidenceId"] = json!(id);
                if state == "ready" {
                    v["validationId"] = json!(id);
                }
            }
            v
        };
        if op == "liveStt" && route.provider != SpeechProvider::Addis {
            return out(
                "unsupported",
                Some("language-unsupported"),
                Err("provider-unconfigured"),
            );
        }
        let mut configured = match route.provider {
            SpeechProvider::Addis => {
                env("ADDIS_API_KEY").is_some()
                    && env("ALLTERNIT_INTERPRET_ADDIS_ENABLED").as_deref() == Some("true")
            }
            SpeechProvider::Azure => {
                env("ALLTERNIT_INTERPRET_AZURE_KEY").is_some()
                    && env("ALLTERNIT_INTERPRET_AZURE_ENDPOINT").is_some()
            }
            SpeechProvider::OpenaiCompat => openai_compat_configured(),
        };
        let voice_ok = match route.provider {
            SpeechProvider::Addis => {
                language == "om"
                    && self.addis_voice.starts_with("om-")
                    && self.addis_voice.len() <= 128
            }
            SpeechProvider::Azure => self
                .azure_voices
                .get(language)
                .map(|voice| voice.starts_with(locale(language).unwrap_or("invalid")))
                .unwrap_or(false),
            SpeechProvider::OpenaiCompat => {
                env("ALLTERNIT_INTERPRET_OPENAI_COMPAT_TTS_MODEL").is_some()
            }
        };
        configured &= env("ALLTERNIT_INTERPRET_TICKET_SECRET")
            .map(|s| s.len() >= 32)
            .unwrap_or(false);
        let tts: std::result::Result<(), &str> = if !configured {
            Err("provider-unconfigured")
        } else if !voice_ok {
            Err("no-licensed-voice")
        } else {
            Ok(())
        };
        if op == "tts" {
            configured &= voice_ok && super::media::storage().is_ok();
        }
        if !configured {
            out("unconfigured", Some("provider-unconfigured"), tts)
        } else if evidence.is_some() {
            out("ready", None, tts)
        } else {
            out("unverified", Some("capability-unverified"), tts)
        }
    }
    fn text_capability(&self, language: &str, op: &str) -> Value {
        let provider = "openrouter";
        let configured =
            env("OPENROUTER_API_KEY").is_some() && env("ALLTERNIT_INTERPRET_MODEL").is_some();
        let evidence = self
            .validation
            .get(&format!("{language}.{op}"))
            .filter(|s| !s.is_empty() && s.len() <= 128);
        if !configured {
            json!({"state":"unconfigured","reason":"provider-unconfigured","provider":provider})
        } else if let Some(e) = evidence {
            json!({"state":"ready","provider":provider,"validationId":e})
        } else {
            json!({"state":"unverified","reason":"capability-unverified","provider":provider})
        }
    }
    pub fn require(&self, language: &str, op: &str) -> Result<()> {
        lang(language)?;
        let c = self.capability(language, op);
        match c["state"].as_str() {
            Some("ready") => Ok(()),
            Some("unconfigured") => Err(unavailable()),
            Some("unsupported") => Err(Error::new(
                422,
                "language-unsupported",
                "This speech transport does not support the selected language.",
            )),
            _ => Err(Error::new(
                503,
                "capability-unverified",
                "This language capability needs deployment validation.",
            )),
        }
    }
    fn routes_to_addis(&self, language: &str, op: SpeechOp) -> bool {
        speech_route(language, op).map(|r| r.provider) == Some(SpeechProvider::Addis)
    }
    pub fn ceiling(&self, kind: &str, language: &str) -> Result<i64> {
        let n = match kind {
            "text" => self
                .text_input_per_million
                .checked_mul(24000)
                .and_then(|n| n.checked_add(self.text_output_per_million.checked_mul(2000)?))
                .map(|n| n / 1_000_000 + 1),
            "stt" => {
                if self.routes_to_addis(language, SpeechOp::Stt) {
                    self.addis_asr_per_char
                        .checked_mul(self.max_asr_chars_per_utterance)
                } else {
                    Some(self.azure_stt_per_minute / 2 + 1)
                }
            }
            "tts" => {
                if self.routes_to_addis(language, SpeechOp::Tts) {
                    Some(self.addis_tts_per_minute)
                } else {
                    self.azure_tts_per_million_chars
                        .checked_mul(16000)
                        .map(|n| n / 1_000_000 + 1)
                }
            }
            _ => None,
        };
        n.filter(|n| *n > 0 && *n <= 100_000_000_000)
            .ok_or_else(|| {
                Error::new(
                    503,
                    "policy-unconfigured",
                    "Provider cost bound is invalid.",
                )
            })
    }
}
pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.trim().is_empty())
}
pub fn locale(language: &str) -> Result<&'static str> {
    match language {
        "so" => Ok("so-SO"),
        "en" => Ok("en-US"),
        "am" => Ok("am-ET"),
        "ar" => Ok("ar-SA"),
        "es" => Ok("es-ES"),
        _ => Err(Error::new(
            422,
            "language-unsupported",
            "No Azure locale for this language.",
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpeechOp {
    Stt,
    Tts,
    LiveStt,
}
impl SpeechOp {
    pub(crate) fn parse(op: &str) -> Option<Self> {
        match op {
            "stt" => Some(Self::Stt),
            "tts" => Some(Self::Tts),
            "liveStt" => Some(Self::LiveStt),
            _ => None,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Tts => "tts",
            Self::LiveStt => "liveStt",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpeechProvider {
    Addis,
    Azure,
    OpenaiCompat,
}
impl SpeechProvider {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Addis => "addis",
            Self::Azure => "azure",
            Self::OpenaiCompat => "openai_compat",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "addis" => Some(Self::Addis),
            "azure" => Some(Self::Azure),
            "openai_compat" => Some(Self::OpenaiCompat),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SttMode {
    Live,
    Segmented,
}
impl SttMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Segmented => "segmented",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpeechRoute {
    pub(crate) provider: SpeechProvider,
}
impl SpeechRoute {
    pub(crate) fn stt_mode(self) -> SttMode {
        match self.provider {
            SpeechProvider::OpenaiCompat => SttMode::Segmented,
            _ => SttMode::Live,
        }
    }
}
const SPEECH_LANGS: [&str; 6] = ["om", "so", "am", "en", "es", "ar"];
/// Parse `lang=provider` / `lang.op=provider` entries over the built-in defaults.
/// Unknown languages, ops or providers are ignored with a warning.
fn parse_routes(raw: &str) -> BTreeMap<String, SpeechProvider> {
    let mut m: BTreeMap<String, SpeechProvider> = BTreeMap::new();
    for l in SPEECH_LANGS {
        m.insert(
            l.into(),
            if l == "om" {
                SpeechProvider::Addis
            } else {
                SpeechProvider::Azure
            },
        );
    }
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((k, v)) = item.split_once('=') else {
            tracing::warn!("Interpret speech route entry ignored: missing '='");
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        let (l, op) = match k.split_once('.') {
            Some((l, op)) => (l, Some(op)),
            None => (k, None),
        };
        if !SPEECH_LANGS.contains(&l) || op.map(|o| SpeechOp::parse(o).is_none()).unwrap_or(false) {
            tracing::warn!(route = k, "Interpret speech route key ignored");
            continue;
        }
        match SpeechProvider::parse(v) {
            Some(p) => {
                m.insert(k.into(), p);
            }
            None => tracing::warn!(route = k, "Interpret speech route provider ignored"),
        }
    }
    m
}
fn lookup_route(
    table: &BTreeMap<String, SpeechProvider>,
    lang: &str,
    op: SpeechOp,
) -> Option<SpeechRoute> {
    table
        .get(&format!("{lang}.{}", op.key()))
        .or_else(|| table.get(lang))
        .map(|&provider| SpeechRoute { provider })
}
/// The single place that picks the speech provider for a language and operation.
pub(crate) fn speech_route(lang: &str, op: SpeechOp) -> Option<SpeechRoute> {
    static TABLE: std::sync::OnceLock<BTreeMap<String, SpeechProvider>> =
        std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        parse_routes(&env("ALLTERNIT_INTERPRET_SPEECH_ROUTES").unwrap_or_default())
    });
    lookup_route(t, lang, op)
}
/// Matches `DEMO_GRANT_LABEL` in the contract; an evidence id equal to it is demo-only.
pub(crate) const DEMO_GRANT_LABEL: &str = "internal-demo-unreviewed-2026-12";
fn evidence_kind(id: &str) -> &'static str {
    if id == DEMO_GRANT_LABEL {
        "demo-unreviewed"
    } else {
        "validated"
    }
}
/// Configured only when the base URL is https, an STT model is set and a key
/// resolves (the compat key, or OPENROUTER_API_KEY for the openrouter.ai host only),
/// so capabilities never advertise a route that fails at call time.
fn openai_compat_configured() -> bool {
    let Some(base) = env("ALLTERNIT_INTERPRET_OPENAI_COMPAT_BASE_URL") else {
        return false;
    };
    let Ok(url) = url::Url::parse(&base) else {
        return false;
    };
    if url.scheme() != "https" || env("ALLTERNIT_INTERPRET_OPENAI_COMPAT_STT_MODEL").is_none() {
        return false;
    }
    env("ALLTERNIT_INTERPRET_OPENAI_COMPAT_KEY").is_some()
        || (url.host_str() == Some("openrouter.ai") && env("OPENROUTER_API_KEY").is_some())
}

#[cfg(test)]
mod speech_route_tests {
    use super::*;
    fn p(t: &BTreeMap<String, SpeechProvider>, l: &str, op: SpeechOp) -> Option<SpeechProvider> {
        lookup_route(t, l, op).map(|r| r.provider)
    }
    #[test]
    fn default_routes() {
        let t = parse_routes("");
        assert_eq!(p(&t, "om", SpeechOp::Stt), Some(SpeechProvider::Addis));
        for l in ["so", "am", "en", "es", "ar"] {
            assert_eq!(p(&t, l, SpeechOp::Tts), Some(SpeechProvider::Azure));
        }
        assert_eq!(p(&t, "xx", SpeechOp::Stt), None);
    }
    #[test]
    fn env_override() {
        let t = parse_routes("so=openai_compat, om=azure");
        assert_eq!(
            p(&t, "so", SpeechOp::Stt),
            Some(SpeechProvider::OpenaiCompat)
        );
        assert_eq!(p(&t, "om", SpeechOp::Tts), Some(SpeechProvider::Azure));
        assert_eq!(p(&t, "en", SpeechOp::Stt), Some(SpeechProvider::Azure));
    }
    #[test]
    fn per_op_override() {
        let t = parse_routes("so.stt=openai_compat");
        assert_eq!(
            p(&t, "so", SpeechOp::Stt),
            Some(SpeechProvider::OpenaiCompat)
        );
        assert_eq!(p(&t, "so", SpeechOp::Tts), Some(SpeechProvider::Azure));
        assert_eq!(
            lookup_route(&t, "so", SpeechOp::Stt).unwrap().stt_mode(),
            SttMode::Segmented
        );
        assert_eq!(
            lookup_route(&t, "so", SpeechOp::Tts).unwrap().stt_mode(),
            SttMode::Live
        );
    }
    #[test]
    fn unknown_provider_ignored() {
        let t = parse_routes("so=bogus,zz=azure,en.nope=addis,junk");
        assert_eq!(p(&t, "so", SpeechOp::Stt), Some(SpeechProvider::Azure));
        assert_eq!(p(&t, "zz", SpeechOp::Stt), None);
        assert_eq!(p(&t, "en", SpeechOp::Stt), Some(SpeechProvider::Azure));
    }
    #[test]
    fn demo_evidence_is_labelled() {
        assert_eq!(evidence_kind(DEMO_GRANT_LABEL), "demo-unreviewed");
        assert_eq!(evidence_kind("val-2026-12-so-stt"), "validated");
    }
}
