//! Route registry for the zero company cost policy. Only routes that are
//! already $0 to Allternit (a person's own key, a person's own model host)
//! are enabled. Company-funded free tiers stay disabled until legal review;
//! see docs/architecture/ADR-0045-ZERO-COST-INFERENCE-FABRIC.md (2026-12-03 review).

use std::sync::OnceLock;

use chrono::NaiveDate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingClass {
    CompanyFunded,
    Sponsor,
    UserByok,
    UserDevice,
    Donated,
}

impl BillingClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            BillingClass::CompanyFunded => "company_funded",
            BillingClass::Sponsor => "sponsor",
            BillingClass::UserByok => "user_byok",
            BillingClass::UserDevice => "user_device",
            BillingClass::Donated => "donated",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RouteRecord {
    pub id: String,
    pub provider_id: &'static str,
    pub model: &'static str,
    pub billing_class: BillingClass,
    /// Where the credential comes from (never the credential itself).
    pub auth_ref: &'static str,
    /// Cost to Allternit per request; None = unverified.
    pub company_cost_micro_usd: Option<i64>,
    pub commercial_permission: Option<&'static str>,
    pub data_policy: &'static str,
    pub verified_at: NaiveDate,
    pub review_expires_at: NaiveDate,
    pub enabled: bool,
    pub blocked_reason: Option<&'static str>,
}

const BYOK_PERMISSION: &str = "user holds own provider account";
const GOOGLE_BLOCKED: &str = "free tier content is used to improve products with human review, and EEA/UK/CH users must use paid; blocked until the person's own terms are confirmed";

/// (provider_id, blocked_reason from the 2026-12-03 terms review (ADR-0045))
const COMPANY_ROUTES: &[(&str, &str)] = &[
    ("cloudflare_workers_ai", "CONDITIONAL: tiny shared pool (10,000 Neurons/day), must be a Free-plan account (hard stop), legal read of Self-Serve terms pending"),
    ("groq", "BLOCKED until Services Agreement read: free table and resale terms not verified"),
    ("google_gemini", "BLOCKED: free tier content used to improve products with human review; EEA/UK/CH must use paid"),
    ("openrouter_free", "BLOCKED: section 7(4) bans reselling API access; some free models train on inputs"),
    ("ai_horde", "BLOCKED: prompts go in plaintext to volunteer workers, no SLA, terms unreadable"),
    ("pollinations", "BLOCKED: terms and tiers not verified (unknown = blocked)"),
    ("sambanova", "BLOCKED: the free plan needs a card and purchased credits, so it is not free"),
    ("public_ai", "BLOCKED: research and educational use only; inputs used to improve service"),
];

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("valid constant date")
}

fn build() -> Vec<RouteRecord> {
    let verified = d(2026, 12, 3);
    let expires = d(2027, 3, 3);
    let mut out = Vec::new();

    for pid in crate::services::inference_keys::key_provider_ids() {
        let google = pid == "google";
        out.push(RouteRecord {
            id: format!("user_byok:{pid}"),
            provider_id: pid,
            model: "*",
            billing_class: BillingClass::UserByok,
            auth_ref: "user_inference_key",
            company_cost_micro_usd: Some(0),
            commercial_permission: Some(BYOK_PERMISSION),
            data_policy: "person's own provider account and terms",
            verified_at: verified,
            review_expires_at: expires,
            enabled: !google,
            blocked_reason: if google { Some(GOOGLE_BLOCKED) } else { None },
        });
    }

    out.push(RouteRecord {
        id: "user_device:model_host".to_string(),
        provider_id: "model_host",
        model: "*",
        billing_class: BillingClass::UserDevice,
        auth_ref: "owner_model_host",
        company_cost_micro_usd: Some(0),
        commercial_permission: Some("person runs their own model host"),
        data_policy: "runs on the person's own machine; the relay forwards it and stores no prompt",
        verified_at: verified,
        review_expires_at: expires,
        enabled: true,
        blocked_reason: None,
    });

    for (pid, reason) in COMPANY_ROUTES {
        out.push(RouteRecord {
            id: format!("company_funded:{pid}"),
            provider_id: pid,
            model: "*",
            billing_class: BillingClass::CompanyFunded,
            auth_ref: "company_key",
            company_cost_micro_usd: None,
            commercial_permission: None,
            data_policy: "not verified",
            verified_at: verified,
            review_expires_at: expires,
            enabled: false,
            blocked_reason: Some(reason),
        });
    }
    out
}

pub fn routes() -> &'static [RouteRecord] {
    static ROUTES: OnceLock<Vec<RouteRecord>> = OnceLock::new();
    ROUTES.get_or_init(build)
}

pub fn find(class: BillingClass, provider_id: &str) -> Option<&'static RouteRecord> {
    routes()
        .iter()
        .find(|r| r.billing_class == class && r.provider_id == provider_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn company_routes_are_all_disabled() {
        let company: Vec<_> = routes()
            .iter()
            .filter(|r| r.billing_class == BillingClass::CompanyFunded)
            .collect();
        assert_eq!(company.len(), 8);
        assert!(company
            .iter()
            .all(|r| !r.enabled && r.blocked_reason.is_some()));
    }

    #[test]
    fn find_returns_model_host() {
        assert!(find(BillingClass::UserDevice, "model_host").is_some());
        assert!(find(BillingClass::UserByok, "model_host").is_none());
    }
}

/// Personal free access has a stricter boundary than zero *company* cost.
/// Review entries are deliberately separate from the ordinary BYOK registry.
#[derive(serde::Serialize)]
pub struct FreeProvider {
    pub provider_id: &'static str,
    pub name: &'static str,
    pub key_url: &'static str,
    pub dashboard: &'static str,
    pub disclosure: &'static str,
    pub restriction: &'static str,
}

pub const FREE_PROVIDERS: &[FreeProvider] = &[
    FreeProvider {
        provider_id: "openrouter", name: "OpenRouter",
        key_url: "https://openrouter.ai/settings/keys", dashboard: "https://openrouter.ai/settings/credits",
        disclosure: "18+ in supported regions. OpenRouter passes chats to model providers. Some free models use chats for training. Limits cover your whole account.",
        restriction: "Waiting for review of eligible free models, regions and downstream data use.",
    },
    FreeProvider {
        provider_id: "groq", name: "Groq",
        key_url: "https://console.groq.com/keys", dashboard: "https://console.groq.com/settings/limits",
        disclosure: "Short requests only. No training by default. Age and region eligibility need review.",
        restriction: "We cannot yet verify a free-only spending limit for this key.",
    },
    FreeProvider {
        provider_id: "google", name: "Google AI Studio",
        key_url: "https://aistudio.google.com/apikey", dashboard: "https://aistudio.google.com/rate-limit",
        disclosure: "18+ professional developers only. No free access in the EEA, UK or Switzerland. Google may use free prompts for improvement and human review. Keep sensitive data out.",
        restriction: "Unavailable for consumer use.",
    },
];

#[derive(serde::Deserialize)]
pub struct FreeReview {
    pub provider: String,
    pub reviewer: String,
    pub regions: Vec<String>,
    pub model: String,
    pub endpoint: String,
    pub expires: NaiveDate,
    pub evidence: String,
    pub version: String,
}

// Only reviewed zero-price OpenRouter endpoints can use this adapter.
// Never infer approval from a feed, a paid account balance or an API key.
fn reviewed_endpoint(provider: &str) -> Option<FreeReview> {
    let entries: Vec<FreeReview> = serde_json::from_str(include_str!("free_reviews.json")).ok()?;
    entries.into_iter().find(|entry| entry.provider == provider && !entry.reviewer.is_empty()
        && !entry.regions.is_empty())
}

pub fn free_review(provider: &str) -> Option<FreeReview> {
    let review = reviewed_endpoint(provider)?;
    let today = chrono::Utc::now().date_naive();
    let policy = super::ZeroCostRequest { allow_paid_fallback: false, idempotency_key: None };
    super::evaluate(find(BillingClass::UserByok, provider), &policy, today).ok()?;
    (provider == "openrouter"
        && crate::services::inference_keys::byok_enabled()
        && std::env::var("ALLTERNIT_FREE_KEYS").as_deref() == Ok("1")
        && review.expires > today && review.model.ends_with(":free")
        && !review.endpoint.is_empty() && !review.version.is_empty()
        && review.evidence.starts_with("https://")).then_some(review)
}
