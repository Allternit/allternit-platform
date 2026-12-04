//! The zero company cost policy: header parsing and the fail-closed check.

use axum::http::HeaderMap;
use chrono::NaiveDate;
use serde::Serialize;

use super::errors::ZeroCostError;
use super::registry::{self, BillingClass, RouteRecord};

pub const COST_POLICY_HEADER: &str = "x-allternit-cost-policy";
const POLICY_VALUE: &str = "zero_company_cost";
const MAX_IDEMPOTENCY_KEY: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZeroCostRequest {
    pub allow_paid_fallback: bool,
    pub idempotency_key: Option<String>,
}

fn unsupported(detail: &str) -> ZeroCostError {
    ZeroCostError::PolicyUnsupported {
        detail: detail.to_string(),
    }
}

/// Absent header -> Ok(None). `zero_company_cost[; allow_paid_fallback=true|false]`
/// -> Ok(Some). Anything else is refused, never ignored.
pub fn from_headers(h: &HeaderMap) -> Result<Option<ZeroCostRequest>, ZeroCostError> {
    let Some(raw) = h.get(COST_POLICY_HEADER) else {
        return Ok(None);
    };
    let raw = raw
        .to_str()
        .map_err(|_| unsupported("The cost policy header is not valid text."))?;
    let mut parts = raw.split(';');
    let head = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    if head != POLICY_VALUE {
        return Err(unsupported(
            "Unknown cost policy. Supported: zero_company_cost.",
        ));
    }
    let mut allow_paid_fallback = false;
    for param in parts {
        let param = param.trim().to_ascii_lowercase();
        match param.as_str() {
            "allow_paid_fallback=true" => allow_paid_fallback = true,
            "allow_paid_fallback=false" => allow_paid_fallback = false,
            _ => return Err(unsupported("Unknown cost policy parameter.")),
        }
    }

    let idempotency_key = match h.get("idempotency-key") {
        None => None,
        Some(v) => {
            let s = v
                .to_str()
                .map_err(|_| unsupported("The Idempotency-Key header is not valid text."))?
                .trim();
            if s.is_empty() || s.chars().count() > MAX_IDEMPOTENCY_KEY {
                return Err(unsupported("Idempotency-Key must be 1 to 255 characters."));
            }
            Some(s.to_string())
        }
    };

    Ok(Some(ZeroCostRequest {
        allow_paid_fallback,
        idempotency_key,
    }))
}

/// Fail closed. `allow_paid_fallback` never admits a non-user route: the
/// company budget for this policy is zero.
pub fn evaluate(
    record: Option<&RouteRecord>,
    _req: &ZeroCostRequest,
    today: NaiveDate,
) -> Result<(), ZeroCostError> {
    let Some(r) = record else {
        return Err(ZeroCostError::NoEligibleRoute {
            reasons: vec!["no route matches this model".to_string()],
        });
    };
    let denied = |reason: &'static str| ZeroCostError::PermissionUnverified {
        route_id: r.id.clone(),
        reason,
    };
    if !matches!(
        r.billing_class,
        BillingClass::UserByok | BillingClass::UserDevice
    ) {
        return Err(denied("route is not funded by the user"));
    }
    if !r.enabled {
        return Err(denied(r.blocked_reason.unwrap_or("route is disabled")));
    }
    match r.company_cost_micro_usd {
        None => {
            return Err(ZeroCostError::PriceUnverified {
                route_id: r.id.clone(),
            })
        }
        Some(0) => {}
        Some(_) => return Err(denied("route has a company cost")),
    }
    if r.commercial_permission.is_none() {
        return Err(denied("commercial permission not verified"));
    }
    if today > r.review_expires_at {
        return Err(denied("review expired"));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteEligibility {
    pub route_id: String,
    pub provider_id: String,
    pub billing_class: &'static str,
    pub eligible: bool,
    pub reason: Option<String>,
    pub review_expires_at: NaiveDate,
}

pub fn eligibility(today: NaiveDate) -> Vec<RouteEligibility> {
    let req = ZeroCostRequest {
        allow_paid_fallback: false,
        idempotency_key: None,
    };
    registry::routes()
        .iter()
        .map(|r| {
            let res = evaluate(Some(r), &req, today);
            let reason = match &res {
                Ok(()) => None,
                Err(ZeroCostError::PermissionUnverified { reason, .. }) => {
                    Some((*reason).to_string())
                }
                Err(ZeroCostError::PriceUnverified { .. }) => Some("cost unverified".to_string()),
                Err(e) => Some(e.to_string()),
            };
            RouteEligibility {
                route_id: r.id.clone(),
                provider_id: r.provider_id.to_string(),
                billing_class: r.billing_class.as_str(),
                eligible: res.is_ok(),
                reason,
                review_expires_at: r.review_expires_at,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn good() -> RouteRecord {
        RouteRecord {
            id: "user_byok:test".into(),
            provider_id: "test",
            model: "*",
            billing_class: BillingClass::UserByok,
            auth_ref: "user_inference_key",
            company_cost_micro_usd: Some(0),
            commercial_permission: Some("user holds own provider account"),
            data_policy: "own account",
            verified_at: day(2026, 12, 3),
            review_expires_at: day(2027, 3, 3),
            enabled: true,
            blocked_reason: None,
        }
    }

    fn req(fallback: bool) -> ZeroCostRequest {
        ZeroCostRequest {
            allow_paid_fallback: fallback,
            idempotency_key: None,
        }
    }

    fn headers(policy: Option<&str>, idem: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(p) = policy {
            h.insert(COST_POLICY_HEADER, HeaderValue::from_str(p).unwrap());
        }
        if let Some(i) = idem {
            h.insert("idempotency-key", HeaderValue::from_str(i).unwrap());
        }
        h
    }

    #[test]
    fn good_route_passes() {
        assert!(evaluate(Some(&good()), &req(false), day(2026, 12, 4)).is_ok());
    }

    #[test]
    fn unknown_cost_denied() {
        let mut r = good();
        r.company_cost_micro_usd = None;
        assert!(matches!(
            evaluate(Some(&r), &req(false), day(2026, 12, 4)),
            Err(ZeroCostError::PriceUnverified { .. })
        ));
    }

    #[test]
    fn expired_review_denied() {
        assert!(matches!(
            evaluate(Some(&good()), &req(false), day(2027, 3, 4)),
            Err(ZeroCostError::PermissionUnverified {
                reason: "review expired",
                ..
            })
        ));
    }

    #[test]
    fn missing_permission_denied() {
        let mut r = good();
        r.commercial_permission = None;
        assert!(matches!(
            evaluate(Some(&r), &req(false), day(2026, 12, 4)),
            Err(ZeroCostError::PermissionUnverified { .. })
        ));
    }

    #[test]
    fn paid_fallback_never_admits_company_route() {
        let mut r = good();
        r.billing_class = BillingClass::CompanyFunded;
        assert!(matches!(
            evaluate(Some(&r), &req(true), day(2026, 12, 4)),
            Err(ZeroCostError::PermissionUnverified { .. })
        ));
        assert!(matches!(
            evaluate(None, &req(true), day(2026, 12, 4)),
            Err(ZeroCostError::NoEligibleRoute { .. })
        ));
    }

    #[test]
    fn every_key_provider_has_a_byok_record() {
        for id in crate::services::inference_keys::key_provider_ids() {
            assert!(
                registry::find(BillingClass::UserByok, id).is_some(),
                "missing UserByok record for {id}"
            );
        }
    }

    #[test]
    fn from_headers_cases() {
        assert_eq!(from_headers(&headers(None, None)).unwrap(), None);
        let exact = from_headers(&headers(Some(" Zero_Company_Cost "), None))
            .unwrap()
            .unwrap();
        assert!(!exact.allow_paid_fallback);
        let fb = from_headers(&headers(
            Some("zero_company_cost; allow_paid_fallback=true"),
            Some("abc"),
        ))
        .unwrap()
        .unwrap();
        assert!(fb.allow_paid_fallback);
        assert_eq!(fb.idempotency_key.as_deref(), Some("abc"));
        assert!(matches!(
            from_headers(&headers(Some("cheapest"), None)),
            Err(ZeroCostError::PolicyUnsupported { .. })
        ));
        let long = "k".repeat(256);
        assert!(matches!(
            from_headers(&headers(Some("zero_company_cost"), Some(&long))),
            Err(ZeroCostError::PolicyUnsupported { .. })
        ));
    }
}
