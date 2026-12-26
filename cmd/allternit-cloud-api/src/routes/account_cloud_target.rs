//! Owner-scoped hosted routing, independent of the default desktop.
//! Only an existing provisioned runtime can become a target. Never create,
//! resume a manually stopped machine, or start billing from a read.
use crate::ApiError;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

// A managed account has its own login and an exact instance pin. It cannot
// borrow access to a different owner's instance, even with a bad operator pin.
static PINS: OnceLock<Result<HashMap<String, String>, String>> = OnceLock::new();
fn parse_pins(raw: &str) -> Result<HashMap<String, String>, String> {
    let entries: Vec<(String, String)> = serde_json::from_str(raw)
        .map_err(|_| "Expected a JSON list of owner and instance pairs".to_string())?;
    let mut seen = HashSet::new();
    let mut pins = HashMap::new();
    for (owner, instance) in entries {
        if owner.trim().is_empty()
            || instance.trim().is_empty()
            || owner.trim() != owner
            || instance.trim() != instance
            || !seen.insert(instance.clone())
            || pins.insert(owner, instance).is_some()
        {
            return Err("Invalid or duplicate managed computer assignment".into());
        }
    }
    Ok(pins)
}
fn pins() -> Result<&'static HashMap<String, String>, String> {
    PINS.get_or_init(|| match std::env::var("ALLTERNIT_MANAGED_CLOUD_TARGETS") {
        Ok(raw) => parse_pins(&raw),
        Err(std::env::VarError::NotPresent) => Ok(HashMap::new()),
        Err(_) => Err("Invalid managed computer configuration".into()),
    })
    .as_ref()
    .map_err(Clone::clone)
}
pub fn validate_configuration() -> Result<(), String> {
    pins().map(|_| ())
}
pub(crate) fn managed(owner: &str) -> Result<Option<&'static str>, ApiError> {
    Ok(pins()
        .map_err(ApiError::ServiceUnavailable)?
        .get(owner)
        .map(String::as_str))
}
/// A managed account with a missing or stopped assignment gets an empty
/// allow-list. None means that ordinary owner checks apply.
pub(crate) async fn allowed_device(db: &PgPool, owner: &str) -> Result<Option<String>, ApiError> {
    let Some(pin) = managed(owner)? else {
        return Ok(None);
    };
    let id:Option<String>=sqlx::query_scalar("SELECT p.device_id FROM provisioned_instances p
        JOIN runtime_devices d ON p.device_id=d.id AND p.user_id=d.user_id
        WHERE p.id=$1 AND p.user_id=$2 AND p.tier='paid' AND p.replaced_by IS NULL
        AND d.revoked_at IS NULL AND d.credential_expires_at>CURRENT_TIMESTAMP
        AND p.status IN ('running','sleeping','waking')
        AND p.id=(SELECT id FROM provisioned_instances WHERE device_id=p.device_id AND status <> 'deleted' ORDER BY created_at DESC,id DESC LIMIT 1)")
        .bind(pin).bind(owner).fetch_optional(db).await?;
    Ok(Some(id.unwrap_or_default()))
}
pub(crate) async fn allow_relay(db: &PgPool, owner: &str, runtime: &str) -> Result<(), ApiError> {
    if allowed_device(db, owner)
        .await?
        .is_some_and(|allowed| allowed.is_empty() || allowed != runtime)
    {
        return Err(ApiError::Forbidden(
            "Managed computer unavailable. Check the account assignment.".into(),
        ));
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(crate) struct CloudTarget {
    instance_id: String,
    tier: String,
    status: String,
    device_id: Option<String>,
    executable: bool,
}

impl CloudTarget {
    fn state(&self, connected: &HashSet<String>) -> &'static str {
        match self.status.as_str() {
            "suspended" => "suspended",
            "stopped" => "stopped",
            "provisioning" => "provisioning",
            "running" | "sleeping" | "waking" => match self.device_id.as_ref() {
                None => "registration_required",
                Some(_) if !self.executable => "registration_required",
                Some(_) if self.status == "sleeping" => "sleeping",
                Some(_) if self.status == "waking" => "waking",
                Some(id) if connected.contains(id) => "ready",
                Some(_) => "disconnected",
            },
            _ => "unavailable",
        }
    }

    pub(crate) fn route(&self, connected: &HashSet<String>) -> Option<&str> {
        matches!(self.state(connected), "ready" | "sleeping" | "waking")
            .then_some(self.device_id.as_deref())
            .flatten()
    }

    pub(crate) fn view(&self, connected: &HashSet<String>) -> Value {
        json!({"instance_id":self.instance_id, "tier":self.tier,
            "state":self.state(connected), "runtime_id":self.route(connected)})
    }
}

pub(crate) async fn select(db: &PgPool, owner: &str) -> Result<Option<CloudTarget>, ApiError> {
    let pin = managed(owner)?;
    Ok(
    sqlx::query_as::<_,CloudTarget>(r#"
        SELECT p.id AS instance_id, p.tier, p.status, d.id AS device_id,
               COALESCE(d.capabilities LIKE '%"runtime:connect"%'
                    AND d.capabilities LIKE '%"runtime:execute"%',false) AS executable
          FROM provisioned_instances p
          LEFT JOIN runtime_devices d ON d.id=p.device_id AND d.user_id=p.user_id AND d.revoked_at IS NULL
            AND d.credential_expires_at > CURRENT_TIMESTAMP
            AND p.id=(SELECT id FROM provisioned_instances WHERE device_id=p.device_id AND status <> 'deleted' ORDER BY created_at DESC,id DESC LIMIT 1)
          LEFT JOIN user_node_preferences pref ON pref.user_id=p.user_id AND pref.surface='*'
         WHERE p.user_id=$1 AND ($2::text IS NULL OR (p.id=$2 AND p.tier='paid')) AND p.tier IN ('paid','credit')
           AND p.replaced_by IS NULL AND p.status <> 'deleted'
         ORDER BY COALESCE(pref.node_id=d.id,false) DESC,
                  (p.tier='paid') DESC,
                  (p.status IN ('running','sleeping','waking','provisioning')) DESC,
                  p.created_at DESC, p.id DESC LIMIT 1
    "#).bind(owner).bind(pin).fetch_optional(db).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_assignments_must_be_one_to_one() {
        assert!(parse_pins(r#"[[ "business","one" ],["personal","one"]]"#).is_err());
        assert!(parse_pins(r#"[["business","one"],["business","two"]]"#).is_err());
        assert!(parse_pins("bad").is_err());
        let pins = parse_pins(r#"[["business","one"]]"#).unwrap();
        assert!(!pins.contains_key("personal"));
    }
}
