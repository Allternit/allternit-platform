//! Signed "yes" for an automation approval, kept for a computer that is off
//! (docs/contracts/CONTRACT-automation-tasks.md section 6.5).
//!
//! Signed with the data-plane key and `kid`, so a computer checks it against
//! the JWKS it already has. It is a different token on purpose: its own header
//! `typ`, a `typ` claim and **no `scope`**, so no data-plane verifier accepts it.

use serde::{Deserialize, Serialize};

use super::dataplane_jwt::{issuer_from_env, DataPlaneKeyPair};

pub const HEADER_TYP: &str = "allternit-decision+jwt";
pub const CLAIM_TYP: &str = "allternit.automation.decision.v1";
/// A yes lasts 24 hours.
pub const TTL_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DecisionClaims {
    pub iss: String,
    /// The person who decided.
    pub sub: String,
    /// The one runtime that may use it.
    pub aud: String,
    pub typ: String,
    /// `dec_…`, used once.
    pub jti: String,
    pub approval_id: String,
    pub run_id: String,
    pub hash: String,
    /// What the person was shown beside the actions (`shown_hash`).
    pub shown: String,
    pub decision: String,
    pub note: Option<String>,
    pub iat: i64,
    pub exp: i64,
}

/// What was decided, before the fixed claims are added.
pub struct Decision<'a> {
    pub user_id: &'a str,
    pub runtime_id: &'a str,
    pub jti: &'a str,
    pub approval_id: &'a str,
    pub run_id: &'a str,
    pub hash: &'a str,
    pub shown: &'a str,
    pub decision: &'a str,
    pub note: Option<&'a str>,
    /// Unix seconds.
    pub at: i64,
}

pub fn sign(key: &DataPlaneKeyPair, d: &Decision<'_>) -> String {
    key.sign_jwt(
        HEADER_TYP,
        &DecisionClaims {
            iss: issuer_from_env(),
            sub: d.user_id.to_string(),
            aud: d.runtime_id.to_string(),
            typ: CLAIM_TYP.to_string(),
            jti: d.jti.to_string(),
            approval_id: d.approval_id.to_string(),
            run_id: d.run_id.to_string(),
            hash: d.hash.to_string(),
            shown: d.shown.to_string(),
            decision: d.decision.to_string(),
            note: d.note.map(str::to_string),
            iat: d.at,
            exp: d.at + TTL_SECS,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::dataplane_jwt;

    /// A decision must never open a data-plane route, even though the key is shared.
    #[test]
    fn a_decision_is_not_a_data_plane_token() {
        let key = DataPlaneKeyPair::from_seed_bytes(&[7u8; 32]);
        let token = sign(
            &key,
            &Decision {
                user_id: "user_1",
                runtime_id: "rt_1",
                jti: "dec_00000001",
                approval_id: "apv_00000001",
                run_id: "run_00000001",
                hash: "sha256:00",
                shown: "sha256:01",
                decision: "approve",
                note: None,
                at: chrono::Utc::now().timestamp(),
            },
        );
        assert!(dataplane_jwt::verify(&token, key.verifying_key()).is_err());
    }
}
