//! Account settings. Device routes are descriptive and confer no permissions.
use super::{routes::Body, store, types::*};
use crate::ApiState;
use axum::{extract::State, http::HeaderMap, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::types::Json as DbJson;
use std::sync::Arc;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Device {
    device_class: String,
    input: String,
    output: String,
}
#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Profile {
    languages: Vec<String>,
    consent_version: Option<String>,
    consent_at: Option<DateTime<Utc>>,
    onboarded_at: Option<DateTime<Utc>>,
    device_profile: Option<Device>,
}
impl Profile {
    fn validate(&self) -> Result<()> {
        if self.languages.len() > LANGS.len() {
            return Err(bad("Too many languages."));
        }
        for (i, l) in self.languages.iter().enumerate() {
            lang(l)?;
            if self.languages[..i].contains(l) {
                return Err(bad("Choose each language once."));
            }
        }
        if self.consent_version.is_some() != self.consent_at.is_some()
            || self
                .consent_version
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.len() > 128)
            || self.onboarded_at.is_some_and(|end| {
                self.languages.is_empty() || self.consent_at.map_or(true, |start| start > end)
            })
        {
            return Err(bad("Check the consent version and setup dates."));
        }
        if let Some(d) = &self.device_profile {
            let route = |s: &str| {
                matches!(
                    s,
                    "builtin" | "bluetooth" | "wired" | "usb" | "speakerphone" | "system_audio"
                )
            };
            if !matches!(
                d.device_class.as_str(),
                "phone" | "tablet" | "desktop" | "kiosk" | "web" | "link" | "pack"
            ) || !route(&d.input)
                || !route(&d.output)
            {
                return Err(bad("Check the device and audio routes."));
            }
        }
        Ok(())
    }
}
pub(super) async fn get(State(s): State<Arc<ApiState>>, h: HeaderMap) -> Result<Json<Profile>> {
    let user = store::caller(&s.db, &h).await?;
    let row:Option<DbJson<Profile>>=sqlx::query_scalar("SELECT jsonb_build_object('languages',languages,'consentVersion',consent_version,'consentAt',consent_at,'onboardedAt',onboarded_at,'deviceProfile',device_profile) FROM interpret_profiles WHERE user_id=$1")
        .bind(user).fetch_optional(&s.db).await?;
    Ok(Json(row.map(|v| v.0).unwrap_or_default()))
}
pub(super) async fn put(
    State(s): State<Arc<ApiState>>,
    h: HeaderMap,
    Body(profile): Body<Profile>,
) -> Result<Json<Profile>> {
    let user = store::caller(&s.db, &h).await?;
    profile.validate()?;
    let mut tx = s.db.begin().await?;
    store::lock_owner(&mut tx, &user).await?;
    sqlx::query("INSERT INTO interpret_profiles(user_id,languages,consent_version,consent_at,onboarded_at,device_profile) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(user_id) DO UPDATE SET languages=EXCLUDED.languages, consent_version=EXCLUDED.consent_version, consent_at=EXCLUDED.consent_at, onboarded_at=EXCLUDED.onboarded_at, device_profile=EXCLUDED.device_profile, updated_at=now()")
        .bind(user).bind(DbJson(&profile.languages)).bind(&profile.consent_version).bind(profile.consent_at).bind(profile.onboarded_at).bind(profile.device_profile.as_ref().map(DbJson)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(profile))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consent_and_routes_are_validated() {
        let mut p:Profile=serde_json::from_str(r#"{"languages":["en","so"],"deviceProfile":{"deviceClass":"phone","input":"builtin","output":"wired"}}"#).unwrap();
        assert!(p.validate().is_ok());
        p.consent_at = Some(Utc::now());
        assert!(p.validate().is_err());
        p.consent_version = Some("v1".into());
        assert!(p.validate().is_ok());
        p.languages.push("en".into());
        assert!(p.validate().is_err());
        p.languages.pop();
        p.device_profile.as_mut().unwrap().input = "unknown".into();
        assert!(p.validate().is_err());
    }
}
