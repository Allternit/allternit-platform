//! Host presentation only. Grants, page content, external URLs and execution
//! policy are deliberately absent. Never allow a frame to write these fields.
use super::{
    caller, load_with_access, parse_json, require, Access, ApiState, ArtifactError, Result,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

macro_rules! choices {
    ($name:ident, $($choice:ident),+) => {
        #[derive(Deserialize,Serialize)]
        #[serde(rename_all="lowercase")]
        enum $name { $($choice),+ }
    };
}
choices!(Pane, App, Chat, Browser, Computer);
choices!(Dock, Right, Bottom);
choices!(Accent, System, Clay, Forest, Graphite, Indigo);
choices!(Layout, List, Grid, Deck);
choices!(Spacing, Comfortable, Compact);
choices!(Corners, Rounded, Square);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    chat: bool,
    browser: bool,
    computer: bool,
    dock: Dock,
    accent: Accent,
    layout: Layout,
    spacing: Spacing,
    corners: Corners,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    start: Pane,
    resume: bool,
}

#[derive(Deserialize)]
#[serde(tag = "scope", rename_all = "lowercase", deny_unknown_fields)]
enum Update {
    Defaults {
        revision: u32,
        settings: Defaults,
    },
    Preferences {
        binding: Option<String>,
        revision: u32,
        settings: Preferences,
    },
}

async fn identity(
    state: &ApiState,
    headers: &HeaderMap,
    id: &str,
) -> Result<(String, String, Access, String)> {
    let person = caller(state, headers).await?;
    let (row, access) = load_with_access(&state.db, id, &person).await?;
    let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artifacts WHERE id=$1 AND app_slug IS NOT NULL AND owner_id=$2)")
        .bind(id).bind(&row.owner_id).fetch_one(&state.db).await?;
    if !active {
        return Err(ArtifactError::not_found());
    }
    use sha2::{Digest, Sha256};
    let binding = hex::encode(Sha256::digest(
        json!([person.id, person.org_id, id]).to_string().as_bytes(),
    ));
    Ok((person.id, row.owner_id, access, binding))
}

pub(super) async fn read(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let (viewer, owner, access, binding) = identity(&state, &headers, &id).await?;
    let row:Value=sqlx::query_scalar(
       "SELECT jsonb_build_object(
         'defaults',(SELECT value FROM account_prefs WHERE user_id=$1 AND key=$2),
         'preferences',(SELECT value FROM account_prefs WHERE user_id=$3 AND key=$4),
         'owner',$5::boolean,'binding',$8::text,
         'release',(SELECT jsonb_build_object('name',app_name,'version',app_pinned_version,
            'export_mcp',COALESCE(app_capability_snapshot @> '{\"export_mcp\":true}'::jsonb,false))
            FROM artifacts WHERE id=$6 AND owner_id=$3),
         'installed',EXISTS(SELECT 1 FROM app_installs WHERE user_id=$3 AND app_kind='artifact' AND app_ref=$6),
         'locked',COALESCE((SELECT pinned FROM app_installs WHERE user_id=$3 AND app_kind='artifact' AND app_ref=$6),false),
         'pinned',EXISTS(SELECT 1 FROM account_prefs WHERE user_id=$3 AND key=$7 AND value='true'::jsonb))")
       .bind(owner).bind(format!("app-defaults:{id}")).bind(viewer).bind(format!("app-view:{id}"))
       .bind(access==Access::Owner).bind(&id).bind(format!("app-nav:artifact:{id}")).bind(binding).fetch_one(&state.db).await?;
    Ok(Json(row))
}

pub(super) async fn write(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let (viewer, _, access, binding) = identity(&state, &headers, &id).await?;
    let (key, revision, settings) = match parse_json::<Update>(&body)? {
        Update::Defaults { revision, settings } => {
            require(access, Access::Owner, "customize this app")?;
            (format!("app-defaults:{id}"), revision, json!(settings))
        }
        Update::Preferences {
            revision,
            settings,
            binding: expected,
        } => {
            if expected.is_some_and(|value| value != binding) {
                return Err(ArtifactError::forbidden(
                    "Switch back to the original account and organization.",
                ));
            }
            (format!("app-view:{id}"), revision, json!(settings))
        }
    };
    let next = json!({"revision":i64::from(revision)+1,"settings":settings});
    let result = if revision == 0 {
        sqlx::query("INSERT INTO account_prefs(user_id,key,value) VALUES($1,$2,$3) ON CONFLICT(user_id,key) DO NOTHING")
            .bind(viewer).bind(key).bind(&next).execute(&state.db).await?
    } else {
        sqlx::query("UPDATE account_prefs SET value=$3, updated_at=now() WHERE user_id=$1 AND key=$2 AND (value->>'revision')::bigint=$4")
            .bind(viewer).bind(key).bind(&next).bind(i64::from(revision)).execute(&state.db).await?
    };
    if result.rows_affected() != 1 {
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "stale_workspace",
            "Settings changed. Reload before saving.",
        ));
    }
    Ok(Json(next))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_cannot_smuggle_grants_or_urls() {
        let update =
            json!({"scope":"preferences","revision":0,"settings":{"start":"chat","resume":false}});
        assert!(serde_json::from_value::<Update>(update.clone()).is_ok());
        for key in ["url", "grant", "owner", "script"] {
            let mut bad = update.clone();
            bad["settings"][key] = json!(true);
            assert!(serde_json::from_value::<Update>(bad).is_err());
        }
    }
}

// Bookmarks never become artifacts, installations or grants. Store HTTPS
// origins only, so query strings, bearer links and page paths cannot leak.
fn site_origin(raw: &str) -> Result<String> {
    let invalid = || {
        ArtifactError::bad_request(
            "Use a public HTTPS origin without a path, login, port, query or fragment.",
        )
    };
    let url = url::Url::parse(raw).map_err(|_| invalid())?;
    let host = url.domain().ok_or_else(invalid)?;
    if raw.len() > 280
        || url.scheme() != "https"
        || !host.contains('.')
        || host.ends_with(".local")
        || host.ends_with(".localhost")
        || host.ends_with('.')
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url.origin().ascii_serialization())
}

pub(super) async fn sites(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let origins:Vec<String>=sqlx::query_scalar("SELECT value->>'origin' FROM account_prefs WHERE user_id=$1 AND key LIKE 'site-origin:%' ORDER BY updated_at DESC")
      .bind(user.id).fetch_all(&state.db).await?;
    Ok(Json(json!({"origins":origins})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bookmark {
    origin: String,
    saved: bool,
}

pub(super) async fn bookmark(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let request: Bookmark = parse_json(&body)?;
    let origin = site_origin(&request.origin)?;
    let key = format!("site-origin:{origin}");
    if request.saved {
        sqlx::query("INSERT INTO account_prefs(user_id,key,value) VALUES ($1,$2,$3) ON CONFLICT(user_id,key) DO UPDATE SET updated_at=now()")
          .bind(user.id).bind(key).bind(json!({"origin":origin})).execute(&state.db).await?;
    } else {
        sqlx::query("DELETE FROM account_prefs WHERE user_id=$1 AND key=$2")
            .bind(user.id)
            .bind(key)
            .execute(&state.db)
            .await?;
    }
    Ok(Json(json!({"origin":origin,"saved":request.saved})))
}

#[cfg(test)]
#[test]
fn bookmark_is_an_origin_not_a_login_link() {
    assert_eq!(
        site_origin("https://EXAMPLE.org/").unwrap(),
        "https://example.org"
    );
    for bad in [
        "http://example.org",
        "https://name:secret@example.org",
        "https://example.org/reset",
        "https://example.org/?code=x",
        "https://localhost",
        "https://127.0.0.1",
    ] {
        assert!(site_origin(bad).is_err());
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    expected_version: i32,
    expected_name: String,
    expected_export: bool,
    name: Option<String>,
    export_mcp: Option<bool>,
}

// Do not republish the latest draft or replace capability or auto-update
// settings when the owner edits a display name or the MCP export switch.
pub(super) async fn edit(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let (viewer, _, access, _) = identity(&state, &headers, &id).await?;
    require(access, Access::Owner, "edit published app settings")?;
    let edit: Edit = parse_json(&body)?;
    if edit.name.is_some() == edit.export_mcp.is_some() {
        return Err(ArtifactError::bad_request(
            "Change either the name or MCP export.",
        ));
    }
    let name = edit
        .name
        .as_deref()
        .map(super::check_app_name)
        .transpose()?;
    let updated:Option<Value>=sqlx::query_scalar(
        "UPDATE artifacts SET app_name=COALESCE($6,app_name),
            app_capability_snapshot=CASE WHEN $7::boolean IS NULL THEN app_capability_snapshot
            ELSE COALESCE(app_capability_snapshot,'{}'::jsonb) || jsonb_build_object('export_mcp',$7::boolean) END,
            updated_at=now()
         WHERE id=$1 AND owner_id=$2 AND app_pinned_version=$3 AND app_name=$4 AND app_slug IS NOT NULL
            AND COALESCE(app_capability_snapshot @> '{\"export_mcp\":true}'::jsonb,false)=$5
         RETURNING jsonb_build_object('name',app_name,'version',app_pinned_version,
            'export_mcp',COALESCE(app_capability_snapshot @> '{\"export_mcp\":true}'::jsonb,false))")
        .bind(id).bind(viewer).bind(edit.expected_version).bind(edit.expected_name).bind(edit.expected_export)
        .bind(name).bind(edit.export_mcp).fetch_optional(&state.db).await?;
    updated.map(Json).ok_or_else(|| {
        ArtifactError::coded(
            StatusCode::CONFLICT,
            "stale_workspace",
            "The app changed. Reload settings.",
        )
    })
}
