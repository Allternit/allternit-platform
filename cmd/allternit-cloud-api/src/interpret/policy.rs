use super::types::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Grant {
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
        if p.version.is_empty()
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
        let provider = if op == "text" || op == "vision" {
            "openrouter"
        } else if language == "om" {
            "addis"
        } else {
            "azure"
        };
        if op == "liveStt" && provider == "azure" {
            return json!({"state":"unsupported","reason":"language-unsupported","provider":provider});
        }
        let mut configured = match provider {
            "openrouter" => {
                env("OPENROUTER_API_KEY").is_some() && env("ALLTERNIT_INTERPRET_MODEL").is_some()
            }
            "addis" => {
                env("ADDIS_API_KEY").is_some()
                    && env("ALLTERNIT_INTERPRET_ADDIS_ENABLED").as_deref() == Some("true")
            }
            _ => {
                env("ALLTERNIT_INTERPRET_AZURE_KEY").is_some()
                    && env("ALLTERNIT_INTERPRET_AZURE_ENDPOINT").is_some()
                    && (op != "tts"
                        || self
                            .azure_voices
                            .get(language)
                            .map(|voice| voice.starts_with(locale(language).unwrap_or("invalid")))
                            .unwrap_or(false))
            }
        };
        if matches!(op, "stt" | "tts" | "liveStt") {
            configured &= env("ALLTERNIT_INTERPRET_TICKET_SECRET")
                .map(|s| s.len() >= 32)
                .unwrap_or(false);
        }
        if op == "tts" {
            configured &= super::media::storage().is_ok();
            if provider == "addis" {
                configured &= self.addis_voice.starts_with("om-") && self.addis_voice.len() <= 128;
            }
        }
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
    pub fn ceiling(&self, kind: &str, language: &str) -> Result<i64> {
        let n = match kind {
            "text" => self
                .text_input_per_million
                .checked_mul(24000)
                .and_then(|n| n.checked_add(self.text_output_per_million.checked_mul(2000)?))
                .map(|n| n / 1_000_000 + 1),
            "stt" => {
                if language == "om" {
                    self.addis_asr_per_char
                        .checked_mul(self.max_asr_chars_per_utterance)
                } else {
                    Some(self.azure_stt_per_minute / 2 + 1)
                }
            }
            "tts" => {
                if language == "om" {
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
