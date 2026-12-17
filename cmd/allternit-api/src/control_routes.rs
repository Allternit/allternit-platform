//! Control routes (Control plan section 3, step A2; contract in
//! `openapi/app-v1.yaml`, dev page `surfaces/docs/dev/control-contract.mdx`).
//!
//! - `GET|POST /control/places`, `PATCH|DELETE /control/places/:id`: places
//!   are computer groups (V136) of the caller's org (a solo account: their
//!   own groups). Computers join through `computers.group_id`, every other
//!   kind through `control_place_items`.
//! - `GET|PUT /control/roles/:id/rights` and `GET|PUT
//!   /control/people/:user_id/rights`: per-place levels (view, full,
//!   custom with toggles), device rights and a schedule. Rules live in
//!   `control_rights`.
//! - `GET|POST /control/saved-views`, `DELETE /control/saved-views/:id`.
//! - `GET|PUT /computers/:id/standing-permissions`: the menu-bar switches,
//!   set by the owner (for an org computer: a place admin) only.
//! - `POST /control/pairing-codes`: a pairing code issued from Control for
//!   the Add computer sheet. It reuses cloud-api's account pairing codes
//!   (`POST /api/v1/computers/pairing-codes`, `routes/paired_computers.rs`):
//!   the computer enters the code (`allternit computer pair <code>`, or the
//!   Desktop tray), which redeems it at `POST /api/v1/computers/pair`.
//!
//! Rights failures are 403 `{"error":"forbidden"}`. Every write is audited
//! to `computer_access_logs` (`computer_audit`): one row per computer it
//! touches, and one row with an empty computer id for the change itself.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::control_rights::{self as rights, Action, Item, Kind, Level, Schedule, Verdict};
use crate::team_routes::{resolve_viewer, Viewer};
use crate::AppState;

pub const AUDIT_PLACE: &str = "control_place";
pub const AUDIT_RIGHTS: &str = "control_rights";
pub const AUDIT_STANDING: &str = "control_standing";
pub const AUDIT_SAVED_VIEW: &str = "control_saved_view";
pub const AUDIT_PAIRING_CODE: &str = "control_pairing_code";

const MAX_ITEMS: usize = 1000;
const MAX_FILTER_BYTES: usize = 16 * 1024;
/// cloud-api's account pairing codes (paired_computers.rs).
pub const CLOUD_PAIRING_CODES_PATH: &str = "/api/v1/computers/pairing-codes";

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/control/places", get(list_places_route).post(create_place_route))
        .route("/control/places/:id", patch(update_place_route).delete(delete_place_route))
        .route("/control/roles/:id/rights", get(get_role_rights_route).put(put_role_rights_route))
        .route("/control/people/:user_id/rights", get(get_person_rights_route).put(put_person_rights_route))
        .route("/control/saved-views", get(list_saved_views_route).post(create_saved_view_route))
        .route("/control/saved-views/:id", axum::routing::delete(delete_saved_view_route))
        .route("/control/pairing-codes", post(create_pairing_code_route))
        .route("/computers/:id/standing-permissions", get(get_standing_route).put(put_standing_route))
}

// ------------------------------------------------------------------ plumbing

type Fail = (StatusCode, Value);

fn fail(status: StatusCode, code: &str, message: impl Into<String>) -> Fail {
    (status, json!({ "error": code, "message": message.into() }))
}

fn forbidden(message: &str) -> Fail {
    fail(StatusCode::FORBIDDEN, "forbidden", message)
}

fn bad(code: &str, message: impl Into<String>) -> Fail {
    fail(StatusCode::BAD_REQUEST, code, message)
}

fn dbf(e: rusqlite::Error) -> Fail {
    tracing::warn!(error = %e, "control route database error");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "control_db_error", "Control data could not be read or saved.")
}

/// One audit row: `computer_id` empty for a change that is not about one
/// computer (a place, a role).
struct Audit {
    computer_id: String,
    kind: &'static str,
    detail: String,
}

impl Audit {
    fn new(computer_id: &str, kind: &'static str, detail: Value) -> Self {
        Audit { computer_id: computer_id.to_string(), kind, detail: detail.to_string() }
    }
}

struct Done {
    body: Value,
    audit: Vec<Audit>,
}

fn done(body: Value) -> Result<Done, Fail> {
    Ok(Done { body, audit: Vec::new() })
}

/// Run `f` on a connection as the resolved viewer, then write its audit.
async fn run<F>(state: Arc<AppState>, user: AuthUser, f: F) -> Response
where
    F: FnOnce(&mut Connection, &Viewer) -> Result<Done, Fail> + Send + 'static,
{
    let db = state.db.clone();
    let user_id = user.user_id.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Done, Fail> {
        let mut conn = db.connect().map_err(dbf)?;
        let viewer = resolve_viewer(&conn, &user).map_err(dbf)?;
        f(&mut conn, &viewer)
    })
    .await;
    match result {
        Ok(Ok(out)) => {
            for a in out.audit {
                crate::computer_audit::log_computer_access(&state.db, &a.computer_id, &user_id, a.kind, &a.detail);
            }
            Json(out.body).into_response()
        }
        Ok(Err((status, body))) => (status, Json(body)).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "internal_error" }))).into_response(),
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn is_member(conn: &Connection, org_id: &str, user_id: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM organization_members WHERE organization_id = ?1 AND user_id = ?2",
            params![org_id, user_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Whose places: an org the viewer belongs to, or (a solo account) the
/// viewer's own groups.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    Org(String),
    User(String),
}

impl Owner {
    fn owner_type(&self) -> &'static str {
        match self {
            Owner::Org(_) => "org",
            Owner::User(_) => "user",
        }
    }

    fn owner_id(&self) -> &str {
        match self {
            Owner::Org(id) | Owner::User(id) => id,
        }
    }

    fn org_id(&self) -> Option<&str> {
        match self {
            Owner::Org(id) => Some(id),
            Owner::User(_) => None,
        }
    }
}

fn scope(conn: &Connection, v: &Viewer, asked: Option<&str>) -> Result<Owner, Fail> {
    let Some(org) = asked.map(str::trim).filter(|o| !o.is_empty()) else {
        return Ok(match v.org_id.clone() {
            Some(org) => Owner::Org(org),
            None => Owner::User(v.user_id.clone()),
        });
    };
    if v.org_id.as_deref() == Some(org) || is_member(conn, org, &v.user_id).map_err(dbf)? {
        Ok(Owner::Org(org.to_string()))
    } else {
        Err(forbidden("You are not a member of that organization."))
    }
}

fn org_scope(conn: &Connection, v: &Viewer, asked: Option<&str>) -> Result<String, Fail> {
    match scope(conn, v, asked)? {
        Owner::Org(org) => Ok(org),
        Owner::User(_) => Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "no_org", "Roles and people rights are for an organization.")),
    }
}

/// Whether the viewer may change `kind` at a place (`None` = all places).
/// A solo account manages its own places.
fn may_manage(conn: &Connection, v: &Viewer, owner: &Owner, kind: Kind, place_id: Option<&str>) -> Result<bool, Fail> {
    match owner {
        Owner::User(id) => Ok(*id == v.user_id),
        Owner::Org(org) => Ok(rights::resolve(conn, &v.user_id, Item::Place { org_id: org, place_id }, kind, Action::Manage, now())
            .map_err(dbf)?
            == Verdict::Allow),
    }
}

// ------------------------------------------------------------------ places

#[derive(Debug, Deserialize)]
struct OrgQuery {
    #[serde(default)]
    org: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct PlaceItem {
    item_kind: String,
    item_id: String,
}

#[derive(Debug, Deserialize)]
struct PlaceInput {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    items: Option<Vec<PlaceItem>>,
}

fn place_json(conn: &Connection, id: &str, name: &str) -> rusqlite::Result<Value> {
    let mut counts: BTreeMap<&str, i64> = rights::ITEM_KINDS.iter().map(|k| (*k, 0)).collect();
    let mut items = Vec::new();
    let mut stmt = conn.prepare("SELECT id FROM computers WHERE group_id = ?1 AND status != 'deleted' ORDER BY name, id")?;
    for computer in stmt.query_map(params![id], |r| r.get::<_, String>(0))? {
        items.push(json!({ "item_kind": "computer", "item_id": computer? }));
        *counts.entry("computer").or_insert(0) += 1;
    }
    let mut stmt = conn.prepare("SELECT item_kind, item_id FROM control_place_items WHERE place_id = ?1 ORDER BY item_kind, item_id")?;
    for row in stmt.query_map(params![id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (kind, item) = row?;
        if let Some(k) = rights::ITEM_KINDS.iter().copied().find(|k| *k == kind) {
            *counts.entry(k).or_insert(0) += 1;
        }
        items.push(json!({ "item_kind": kind, "item_id": item }));
    }
    Ok(json!({ "id": id, "name": name, "counts": counts, "items": items }))
}

fn list_places(conn: &Connection, owner: &Owner) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare("SELECT id, name FROM computer_groups WHERE owner_type = ?1 AND owner_id = ?2 ORDER BY name, id")?;
    let rows: Vec<(String, String)> = stmt
        .query_map(params![owner.owner_type(), owner.owner_id()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    rows.iter().map(|(id, name)| place_json(conn, id, name)).collect()
}

/// The place `id` and whose it is, when the viewer can see it.
fn visible_place(conn: &Connection, v: &Viewer, id: &str) -> Result<(Owner, String), Fail> {
    let row: Option<(String, String, String)> = conn
        .query_row("SELECT owner_type, owner_id, name FROM computer_groups WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .map_err(dbf)?;
    let not_found = || fail(StatusCode::NOT_FOUND, "place_not_found", "That place doesn't exist.");
    let (owner_type, owner_id, name) = row.ok_or_else(not_found)?;
    let visible = match owner_type.as_str() {
        "user" => owner_id == v.user_id,
        "org" => is_member(conn, &owner_id, &v.user_id).map_err(dbf)?,
        _ => false,
    };
    match (visible, owner_type.as_str()) {
        (true, "user") => Ok((Owner::User(owner_id), name)),
        (true, _) => Ok((Owner::Org(owner_id), name)),
        _ => Err(not_found()),
    }
}

fn clean_name(raw: Option<&str>) -> Result<String, Fail> {
    let name = raw.map(str::trim).unwrap_or_default();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(bad("invalid_name", "A place needs a name of 1 to 80 characters."));
    }
    Ok(name.to_string())
}

fn unique_violation(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(err, _) if err.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

/// Replace a place's items. Computers must be ones the viewer can see that
/// belong to the place's owner (or are the viewer's own); a bot must belong
/// to the viewer or a member of the org. Returns the computers whose place
/// changed, for the audit.
fn set_items(conn: &Connection, v: &Viewer, owner: &Owner, place_id: &str, items: &[PlaceItem]) -> Result<Vec<String>, Fail> {
    if items.len() > MAX_ITEMS {
        return Err(bad("too_many_items", format!("A place holds at most {MAX_ITEMS} items per change.")));
    }
    let mut computers = Vec::new();
    let mut others = Vec::new();
    for item in items {
        let id = item.item_id.trim();
        if id.is_empty() || id.len() > 200 {
            return Err(bad("invalid_item", "Every item needs an item_id."));
        }
        match item.item_kind.as_str() {
            "computer" => computers.push(id.to_string()),
            kind if rights::ITEM_KINDS.contains(&kind) => others.push((kind.to_string(), id.to_string())),
            other => return Err(bad("invalid_item", format!("unknown item_kind `{other}`"))),
        }
    }
    let visibility = crate::computer_routes::computer_visibility_clause(2, Some(3));
    let check = format!(
        "SELECT c.owner_type, c.owner_id FROM computers c LEFT JOIN agents a ON a.id = c.bot_id
         WHERE c.id = ?1 AND c.status != 'deleted' AND {visibility}"
    );
    for computer in &computers {
        let row: Option<(String, String)> = conn
            .query_row(&check, params![computer, v.user_id, owner.org_id()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(dbf)?;
        let fits = match &row {
            Some((t, id)) => (t == owner.owner_type() && id == owner.owner_id()) || *id == v.user_id || t == "bot",
            None => false,
        };
        if !fits {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "unknown_computer", format!("Computer `{computer}` can't join this place.")));
        }
    }
    for (kind, id) in &others {
        if kind == "bot" {
            let bot_owner: Option<String> = conn
                .query_row("SELECT user_id FROM agents WHERE id = ?1", params![id], |r| r.get::<_, Option<String>>(0))
                .optional()
                .map_err(dbf)?
                .flatten();
            let ok = match (bot_owner.as_deref(), owner.org_id()) {
                (Some(o), _) if o == v.user_id => true,
                (Some(o), Some(org)) => is_member(conn, org, o).map_err(dbf)?,
                _ => false,
            };
            if !ok {
                return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "unknown_bot", format!("Bot `{id}` can't join this place.")));
            }
        }
    }
    let mut moved: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT id FROM computers WHERE group_id = ?1").map_err(dbf)?;
        let before: Vec<String> = stmt
            .query_map(params![place_id], |r| r.get::<_, String>(0))
            .map_err(dbf)?
            .collect::<Result<_, _>>()
            .map_err(dbf)?;
        moved.extend(before.into_iter().filter(|c| !computers.contains(c)));
    }
    conn.execute("UPDATE computers SET group_id = NULL, updated_at = CURRENT_TIMESTAMP WHERE group_id = ?1", params![place_id])
        .map_err(dbf)?;
    for computer in &computers {
        conn.execute("UPDATE computers SET group_id = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2", params![place_id, computer])
            .map_err(dbf)?;
        if !moved.contains(computer) {
            moved.push(computer.clone());
        }
    }
    conn.execute("DELETE FROM control_place_items WHERE place_id = ?1", params![place_id]).map_err(dbf)?;
    for (kind, id) in &others {
        conn.execute(
            "INSERT OR IGNORE INTO control_place_items (place_id, item_kind, item_id, added_by) VALUES (?1, ?2, ?3, ?4)",
            params![place_id, kind, id, v.user_id],
        )
        .map_err(dbf)?;
    }
    Ok(moved)
}

fn place_audit(place_id: &str, action: &str, moved: &[String]) -> Vec<Audit> {
    let mut audit = vec![Audit::new("", AUDIT_PLACE, json!({ "place_id": place_id, "action": action }))];
    for computer in moved {
        audit.push(Audit::new(computer, AUDIT_PLACE, json!({ "place_id": place_id, "action": action })));
    }
    audit
}

async fn list_places_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<OrgQuery>) -> Response {
    run(state, user, move |conn, v| {
        let owner = scope(conn, v, q.org.as_deref())?;
        done(json!({ "places": list_places(conn, &owner).map_err(dbf)? }))
    })
    .await
}

async fn create_place_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<OrgQuery>,
    Json(body): Json<PlaceInput>,
) -> Response {
    run(state, user, move |conn, v| {
        let owner = scope(conn, v, q.org.as_deref())?;
        if !may_manage(conn, v, &owner, Kind::Computers, None)? {
            return Err(forbidden("Making a place needs Full on Computers for all places."));
        }
        let name = clean_name(body.name.as_deref())?;
        let tx = conn.transaction().map_err(dbf)?;
        let id = format!("group-{}", uuid::Uuid::new_v4().simple());
        if let Err(e) = tx.execute(
            "INSERT INTO computer_groups (id, owner_type, owner_id, name) VALUES (?1, ?2, ?3, ?4)",
            params![id, owner.owner_type(), owner.owner_id(), name],
        ) {
            return Err(if unique_violation(&e) { fail(StatusCode::CONFLICT, "place_exists", "A place with that name already exists.") } else { dbf(e) });
        }
        let moved = match &body.items {
            Some(items) => set_items(&tx, v, &owner, &id, items)?,
            None => Vec::new(),
        };
        let place = place_json(&tx, &id, &name).map_err(dbf)?;
        tx.commit().map_err(dbf)?;
        Ok(Done { body: place, audit: place_audit(&id, "created", &moved) })
    })
    .await
}

async fn update_place_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<PlaceInput>,
) -> Response {
    run(state, user, move |conn, v| {
        let (owner, current) = visible_place(conn, v, &id)?;
        if !may_manage(conn, v, &owner, Kind::Computers, Some(&id))? {
            return Err(forbidden("Changing this place needs Full on Computers for it."));
        }
        let tx = conn.transaction().map_err(dbf)?;
        let name = match body.name.as_deref() {
            Some(raw) => {
                let name = clean_name(Some(raw))?;
                if let Err(e) = tx.execute(
                    "UPDATE computer_groups SET name = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                    params![name, id],
                ) {
                    return Err(if unique_violation(&e) { fail(StatusCode::CONFLICT, "place_exists", "A place with that name already exists.") } else { dbf(e) });
                }
                name
            }
            None => current,
        };
        let moved = match &body.items {
            Some(items) => set_items(&tx, v, &owner, &id, items)?,
            None => Vec::new(),
        };
        let place = place_json(&tx, &id, &name).map_err(dbf)?;
        tx.commit().map_err(dbf)?;
        Ok(Done { body: place, audit: place_audit(&id, "updated", &moved) })
    })
    .await
}

async fn delete_place_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    run(state, user, move |conn, v| {
        let (owner, _) = visible_place(conn, v, &id)?;
        if !may_manage(conn, v, &owner, Kind::Computers, None)? {
            return Err(forbidden("Deleting a place needs Full on Computers for all places."));
        }
        let tx = conn.transaction().map_err(dbf)?;
        let moved: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM computers WHERE group_id = ?1").map_err(dbf)?;
            let rows = stmt.query_map(params![id], |r| r.get::<_, String>(0)).map_err(dbf)?;
            rows.collect::<Result<_, _>>().map_err(dbf)?
        };
        // Items return to unplaced; the place's rights and wake targets go
        // with it (explicit, since foreign keys are off on most connections).
        tx.execute("UPDATE computers SET group_id = NULL, updated_at = CURRENT_TIMESTAMP WHERE group_id = ?1", params![id])
            .map_err(dbf)?;
        for sql in [
            "DELETE FROM control_place_items WHERE place_id = ?1",
            "DELETE FROM control_role_rights WHERE place_id = ?1",
            "DELETE FROM control_person_rights WHERE place_id = ?1",
            "DELETE FROM computer_wake_targets WHERE place_id = ?1",
            "DELETE FROM computer_groups WHERE id = ?1",
        ] {
            tx.execute(sql, params![id]).map_err(dbf)?;
        }
        tx.commit().map_err(dbf)?;
        Ok(Done { body: json!({ "ok": true }), audit: place_audit(&id, "deleted", &moved) })
    })
    .await
}

// ------------------------------------------------------------------ rights

#[derive(Debug, Deserialize)]
struct PlaceRightInput {
    #[serde(default)]
    place_id: Option<String>,
    kind: String,
    level: String,
    #[serde(default)]
    custom: BTreeMap<String, bool>,
}

#[derive(Debug, Deserialize)]
struct DeviceRightInput {
    computer_id: String,
    level: String,
}

#[derive(Debug, Deserialize)]
struct RightsInput {
    #[serde(default)]
    places: Vec<PlaceRightInput>,
    #[serde(default)]
    devices: Vec<DeviceRightInput>,
    #[serde(default)]
    schedule: Option<Schedule>,
}

struct PlaceRight {
    place_id: Option<String>,
    kind: Kind,
    level: Level,
    custom: BTreeMap<String, bool>,
}

struct Checked {
    places: Vec<PlaceRight>,
    devices: Vec<(String, Level)>,
    schedule: Option<Schedule>,
}

/// Check a rights body against the org: known kinds and levels, the org's
/// own places and computers, one row per (place, kind) and per computer.
fn check_rights(conn: &Connection, org: &str, body: RightsInput) -> Result<Checked, Fail> {
    let mut seen = HashSet::new();
    let mut places = Vec::new();
    for p in body.places {
        let kind = Kind::parse(&p.kind).ok_or_else(|| bad("invalid_kind", format!("unknown kind `{}`", p.kind)))?;
        let level = Level::parse(&p.level).ok_or_else(|| bad("invalid_level", format!("unknown level `{}`", p.level)))?;
        let place_id = p.place_id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(place) = place_id.as_deref() {
            let owned = rights::place_org(conn, place).map_err(dbf)?;
            if owned.as_ref().map(|(t, o)| (t.as_str(), o.as_str())) != Some(("org", org)) {
                return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "unknown_place", format!("Place `{place}` is not in this organization.")));
            }
        }
        if !seen.insert((place_id.clone(), kind)) {
            return Err(bad("duplicate_right", format!("`{}` is listed twice for one place.", kind.as_str())));
        }
        let custom = if level == Level::Custom { p.custom } else { BTreeMap::new() };
        places.push(PlaceRight { place_id, kind, level, custom });
    }
    let mut devices = Vec::new();
    let mut seen_devices = HashSet::new();
    for d in body.devices {
        let level = Level::parse(&d.level).ok_or_else(|| bad("invalid_level", format!("unknown level `{}`", d.level)))?;
        let computer = d.computer_id.trim().to_string();
        let ok = conn
            .query_row(
                "SELECT 1 FROM computers WHERE id = ?1 AND owner_type = 'org' AND owner_id = ?2 AND status != 'deleted'",
                params![computer, org],
                |_| Ok(()),
            )
            .optional()
            .map_err(dbf)?
            .is_some();
        if !ok {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "unknown_computer", format!("Computer `{computer}` is not this organization's.")));
        }
        if !seen_devices.insert(computer.clone()) {
            return Err(bad("duplicate_right", format!("Computer `{computer}` is listed twice.")));
        }
        devices.push((computer, level));
    }
    if let Some(s) = &body.schedule {
        s.check().map_err(|m| bad("invalid_schedule", m))?;
    }
    Ok(Checked { places, devices, schedule: body.schedule })
}

fn custom_json(custom: &BTreeMap<String, bool>) -> Option<String> {
    if custom.is_empty() {
        None
    } else {
        serde_json::to_string(custom).ok()
    }
}

fn schedule_json(s: &Option<Schedule>) -> Value {
    match s {
        Some(s) => json!({ "days": s.days, "start_min": s.start_min, "end_min": s.end_min, "tz": s.tz }),
        None => Value::Null,
    }
}

fn place_rights_rows(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(args, |r| {
        let custom: Option<String> = r.get(3)?;
        let custom: BTreeMap<String, bool> = custom.and_then(|c| serde_json::from_str(&c).ok()).unwrap_or_default();
        Ok(json!({ "place_id": r.get::<_, Option<String>>(0)?, "kind": r.get::<_, String>(1)?, "level": r.get::<_, String>(2)?, "custom": custom }))
    })?;
    rows.collect()
}

fn device_rows(conn: &Connection, subject_kind: &str, subject_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT computer_id, level FROM control_device_rights WHERE subject_kind = ?1 AND subject_id = ?2 ORDER BY computer_id",
    )?;
    let rows = stmt.query_map(params![subject_kind, subject_id], |r| {
        Ok(json!({ "computer_id": r.get::<_, String>(0)?, "level": r.get::<_, String>(1)? }))
    })?;
    rows.collect()
}

/// Who holds a role: the Allternit groups it is in and their members.
fn who_has_role(conn: &Connection, role_id: &str) -> rusqlite::Result<Value> {
    let mut stmt = conn.prepare(
        "SELECT g.id, g.name FROM rbac_group_roles gr JOIN rbac_groups g ON g.id = gr.group_id WHERE gr.role_id = ?1 ORDER BY g.name",
    )?;
    let groups: Vec<Value> = stmt
        .query_map(params![role_id], |r| Ok(json!({ "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)? })))?
        .collect::<Result<_, _>>()?;
    let mut stmt = conn.prepare(
        "SELECT DISTINCT m.user_id, COALESCE(u.name, u.email) FROM rbac_group_roles gr
         JOIN rbac_group_members m ON m.group_id = gr.group_id
         LEFT JOIN users u ON u.id = m.user_id
         WHERE gr.role_id = ?1 ORDER BY m.user_id",
    )?;
    let people: Vec<Value> = stmt
        .query_map(params![role_id], |r| Ok(json!({ "user_id": r.get::<_, String>(0)?, "name": r.get::<_, Option<String>>(1)? })))?
        .collect::<Result<_, _>>()?;
    Ok(json!({ "groups": groups, "people": people }))
}

fn role_rights_json(conn: &Connection, role_id: &str) -> rusqlite::Result<Value> {
    Ok(json!({
        "places": place_rights_rows(
            conn,
            "SELECT place_id, kind, level, custom_json FROM control_role_rights WHERE role_id = ?1 ORDER BY IFNULL(place_id, ''), kind",
            &[&role_id],
        )?,
        "devices": device_rows(conn, "role", role_id)?,
        "schedule": schedule_json(&rights::role_schedule(conn, role_id)?),
        "who_has_it": who_has_role(conn, role_id)?,
    }))
}

fn person_rights_json(conn: &Connection, org: &str, user_id: &str) -> rusqlite::Result<Value> {
    Ok(json!({
        "places": place_rights_rows(
            conn,
            "SELECT place_id, kind, level, custom_json FROM control_person_rights
             WHERE org_id = ?1 AND user_id = ?2 ORDER BY IFNULL(place_id, ''), kind",
            &[&org, &user_id],
        )?,
        "devices": device_rows(conn, "user", user_id)?,
        "schedule": schedule_json(&rights::person_schedule(conn, org, user_id)?),
    }))
}

/// The role, when it is the org's.
fn org_role(conn: &Connection, org: &str, role_id: &str) -> Result<(), Fail> {
    let found = conn
        .query_row("SELECT 1 FROM rbac_roles WHERE id = ?1 AND organization_id = ?2", params![role_id, org], |_| Ok(()))
        .optional()
        .map_err(dbf)?;
    found.ok_or_else(|| fail(StatusCode::NOT_FOUND, "role_not_found", "No such role in this organization."))
}

/// Rights are changed by the org's owners and admins, or by someone with
/// Full on People for all places, who may not raise their own rights.
fn may_edit_rights(conn: &Connection, v: &Viewer, org: &str, holds_it: bool) -> Result<(), Fail> {
    if rights::is_org_admin(conn, org, &v.user_id).map_err(dbf)? {
        return Ok(());
    }
    if !may_manage(conn, v, &Owner::Org(org.to_string()), Kind::People, None)? {
        return Err(forbidden("Changing rights needs Full on People."));
    }
    if holds_it {
        return Err(forbidden("Only an owner or admin can change rights you hold yourself."));
    }
    Ok(())
}

fn rights_audit(subject: Value, devices: &[String]) -> Vec<Audit> {
    let mut audit = vec![Audit::new("", AUDIT_RIGHTS, subject.clone())];
    for computer in devices {
        audit.push(Audit::new(computer, AUDIT_RIGHTS, subject.clone()));
    }
    audit
}

fn device_ids(conn: &Connection, subject_kind: &str, subject_id: &str) -> Result<Vec<String>, Fail> {
    let mut stmt = conn
        .prepare("SELECT computer_id FROM control_device_rights WHERE subject_kind = ?1 AND subject_id = ?2")
        .map_err(dbf)?;
    let rows = stmt.query_map(params![subject_kind, subject_id], |r| r.get::<_, String>(0)).map_err(dbf)?;
    rows.collect::<Result<_, _>>().map_err(dbf)
}

async fn get_role_rights_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(role_id): Path<String>,
    Query(q): Query<OrgQuery>,
) -> Response {
    run(state, user, move |conn, v| {
        let org = org_scope(conn, v, q.org.as_deref())?;
        org_role(conn, &org, &role_id)?;
        done(role_rights_json(conn, &role_id).map_err(dbf)?)
    })
    .await
}

async fn put_role_rights_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(role_id): Path<String>,
    Query(q): Query<OrgQuery>,
    Json(body): Json<RightsInput>,
) -> Response {
    run(state, user, move |conn, v| {
        let org = org_scope(conn, v, q.org.as_deref())?;
        org_role(conn, &org, &role_id)?;
        let holds = rights::user_role_ids(conn, &org, &v.user_id).map_err(dbf)?.contains(&role_id);
        may_edit_rights(conn, v, &org, holds)?;
        let checked = check_rights(conn, &org, body)?;
        let tx = conn.transaction().map_err(dbf)?;
        let mut touched = device_ids(&tx, "role", &role_id)?;
        tx.execute("DELETE FROM control_role_rights WHERE role_id = ?1", params![role_id]).map_err(dbf)?;
        for p in &checked.places {
            tx.execute(
                "INSERT INTO control_role_rights (id, role_id, place_id, kind, level, custom_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    format!("crr_{}", uuid::Uuid::new_v4().simple()),
                    role_id,
                    p.place_id,
                    p.kind.as_str(),
                    p.level.as_str(),
                    custom_json(&p.custom)
                ],
            )
            .map_err(dbf)?;
        }
        tx.execute("DELETE FROM control_device_rights WHERE subject_kind = 'role' AND subject_id = ?1", params![role_id])
            .map_err(dbf)?;
        for (computer, level) in &checked.devices {
            tx.execute(
                "INSERT INTO control_device_rights (subject_kind, subject_id, computer_id, level) VALUES ('role', ?1, ?2, ?3)",
                params![role_id, computer, level.as_str()],
            )
            .map_err(dbf)?;
            if !touched.contains(computer) {
                touched.push(computer.clone());
            }
        }
        let saved = match &checked.schedule {
            Some(s) => tx.execute(
                "INSERT INTO control_role_schedules (role_id, days, start_min, end_min, tz) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(role_id) DO UPDATE SET days = excluded.days, start_min = excluded.start_min,
                   end_min = excluded.end_min, tz = excluded.tz",
                params![role_id, serde_json::to_string(&s.days).unwrap_or_else(|_| "[]".into()), s.start_min, s.end_min, s.tz],
            ),
            None => tx.execute("DELETE FROM control_role_schedules WHERE role_id = ?1", params![role_id]),
        };
        saved.map_err(dbf)?;
        let body = role_rights_json(&tx, &role_id).map_err(dbf)?;
        tx.commit().map_err(dbf)?;
        Ok(Done { body, audit: rights_audit(json!({ "role_id": role_id }), &touched) })
    })
    .await
}

async fn get_person_rights_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(user_id): Path<String>,
    Query(q): Query<OrgQuery>,
) -> Response {
    run(state, user, move |conn, v| {
        let org = org_scope(conn, v, q.org.as_deref())?;
        if !is_member(conn, &org, &user_id).map_err(dbf)? {
            return Err(fail(StatusCode::NOT_FOUND, "not_member", "That person is not a member of this organization."));
        }
        done(person_rights_json(conn, &org, &user_id).map_err(dbf)?)
    })
    .await
}

async fn put_person_rights_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(user_id): Path<String>,
    Query(q): Query<OrgQuery>,
    Json(body): Json<RightsInput>,
) -> Response {
    run(state, user, move |conn, v| {
        let org = org_scope(conn, v, q.org.as_deref())?;
        if !is_member(conn, &org, &user_id).map_err(dbf)? {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "not_member", "That person is not a member of this organization."));
        }
        may_edit_rights(conn, v, &org, user_id == v.user_id)?;
        let checked = check_rights(conn, &org, body)?;
        let tx = conn.transaction().map_err(dbf)?;
        let mut touched = device_ids(&tx, "user", &user_id)?;
        tx.execute("DELETE FROM control_person_rights WHERE org_id = ?1 AND user_id = ?2", params![org, user_id]).map_err(dbf)?;
        for p in &checked.places {
            tx.execute(
                "INSERT INTO control_person_rights (id, org_id, user_id, place_id, kind, level, custom_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    format!("cpr_{}", uuid::Uuid::new_v4().simple()),
                    org,
                    user_id,
                    p.place_id,
                    p.kind.as_str(),
                    p.level.as_str(),
                    custom_json(&p.custom)
                ],
            )
            .map_err(dbf)?;
        }
        // Device rights are per computer, and the computers checked above
        // are this org's, so only this org's device rows are replaced.
        tx.execute(
            "DELETE FROM control_device_rights WHERE subject_kind = 'user' AND subject_id = ?1
               AND computer_id IN (SELECT id FROM computers WHERE owner_type = 'org' AND owner_id = ?2)",
            params![user_id, org],
        )
        .map_err(dbf)?;
        for (computer, level) in &checked.devices {
            tx.execute(
                "INSERT INTO control_device_rights (subject_kind, subject_id, computer_id, level) VALUES ('user', ?1, ?2, ?3)",
                params![user_id, computer, level.as_str()],
            )
            .map_err(dbf)?;
            if !touched.contains(computer) {
                touched.push(computer.clone());
            }
        }
        let saved = match &checked.schedule {
            Some(s) => tx.execute(
                "INSERT INTO control_person_schedules (org_id, user_id, days, start_min, end_min, tz) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(org_id, user_id) DO UPDATE SET days = excluded.days, start_min = excluded.start_min,
                   end_min = excluded.end_min, tz = excluded.tz",
                params![org, user_id, serde_json::to_string(&s.days).unwrap_or_else(|_| "[]".into()), s.start_min, s.end_min, s.tz],
            ),
            None => tx.execute("DELETE FROM control_person_schedules WHERE org_id = ?1 AND user_id = ?2", params![org, user_id]),
        };
        saved.map_err(dbf)?;
        let body = person_rights_json(&tx, &org, &user_id).map_err(dbf)?;
        tx.commit().map_err(dbf)?;
        Ok(Done { body, audit: rights_audit(json!({ "user_id": user_id, "org_id": org }), &touched) })
    })
    .await
}

// ------------------------------------------------------------------ saved views

#[derive(Debug, Deserialize)]
struct SavedViewInput {
    #[serde(default)]
    org_id: Option<String>,
    name: String,
    filter: Value,
}

fn saved_view_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let filter: String = r.get(4)?;
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "owner_user_id": r.get::<_, String>(1)?,
        "org_id": r.get::<_, Option<String>>(2)?,
        "name": r.get::<_, String>(3)?,
        "filter": serde_json::from_str::<Value>(&filter).unwrap_or_else(|_| json!({})),
    }))
}

async fn list_saved_views_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<OrgQuery>) -> Response {
    run(state, user, move |conn, v| {
        let org = match q.org.as_deref() {
            Some(asked) => scope(conn, v, Some(asked))?.org_id().map(str::to_string),
            None => None,
        };
        let mut stmt = conn
            .prepare(
                "SELECT id, owner_user_id, org_id, name, filter_json FROM control_saved_views
                 WHERE owner_user_id = ?1 AND (?2 IS NULL OR org_id IS NULL OR org_id = ?2)
                 ORDER BY created_at, id",
            )
            .map_err(dbf)?;
        let views: Vec<Value> = stmt
            .query_map(params![v.user_id, org], saved_view_json)
            .map_err(dbf)?
            .collect::<Result<_, _>>()
            .map_err(dbf)?;
        done(json!({ "views": views }))
    })
    .await
}

async fn create_saved_view_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Json(body): Json<SavedViewInput>,
) -> Response {
    run(state, user, move |conn, v| {
        let name = body.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(bad("invalid_name", "A saved view needs a name of 1 to 80 characters."));
        }
        if !body.filter.is_object() {
            return Err(bad("invalid_filter", "filter must be an object."));
        }
        let filter = body.filter.to_string();
        if filter.len() > MAX_FILTER_BYTES {
            return Err(bad("invalid_filter", "filter is too large."));
        }
        let org = match body.org_id.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
            Some(asked) => Some(org_scope(conn, v, Some(asked))?),
            None => None,
        };
        let id = format!("csv_{}", uuid::Uuid::new_v4().simple());
        conn.execute(
            "INSERT INTO control_saved_views (id, owner_user_id, org_id, name, filter_json) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, v.user_id, org, name, filter],
        )
        .map_err(dbf)?;
        let view = conn
            .query_row(
                "SELECT id, owner_user_id, org_id, name, filter_json FROM control_saved_views WHERE id = ?1",
                params![id],
                saved_view_json,
            )
            .map_err(dbf)?;
        let audit = match &org {
            Some(org) => vec![Audit::new("", AUDIT_SAVED_VIEW, json!({ "view_id": id, "org_id": org, "action": "created" }))],
            None => Vec::new(),
        };
        Ok(Done { body: view, audit })
    })
    .await
}

async fn delete_saved_view_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    run(state, user, move |conn, v| {
        let org: Option<Option<String>> = conn
            .query_row(
                "SELECT org_id FROM control_saved_views WHERE id = ?1 AND owner_user_id = ?2",
                params![id, v.user_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(dbf)?;
        let Some(org) = org else {
            return Err(fail(StatusCode::NOT_FOUND, "saved_view_not_found", "That saved view doesn't exist."));
        };
        conn.execute("DELETE FROM control_saved_views WHERE id = ?1 AND owner_user_id = ?2", params![id, v.user_id])
            .map_err(dbf)?;
        let audit = match org {
            Some(org) => vec![Audit::new("", AUDIT_SAVED_VIEW, json!({ "view_id": id, "org_id": org, "action": "deleted" }))],
            None => Vec::new(),
        };
        Ok(Done { body: json!({ "ok": true }), audit })
    })
    .await
}

// ------------------------------------------------------------------ standing permissions

#[derive(Debug, Deserialize)]
struct StandingInput {
    remote_control_open: bool,
    agents_may_use: bool,
}

fn standing_json(conn: &Connection, computer_id: &str) -> rusqlite::Result<Value> {
    let open: Option<i64> = conn
        .query_row(
            "SELECT enabled FROM computer_standing_permissions
             WHERE computer_id = ?1 AND subject_kind = 'owner' AND subject_id = '' AND kind = 'remote_control_open'",
            params![computer_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json!({
        "remote_control_open": open.is_some_and(|v| v != 0),
        "agents_may_use": crate::computer_control_lease::agents_may_use(conn, computer_id)?,
    }))
}

async fn get_standing_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    match crate::computer_routes::fetch_computer(&state, &user, &id).await {
        Ok(Some(_)) => {}
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "computer not found" }))).into_response(),
        Err(resp) => return resp,
    }
    run(state, user, move |conn, _| done(standing_json(conn, &id).map_err(dbf)?)).await
}

async fn put_standing_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    Json(body): Json<StandingInput>,
) -> Response {
    let computer = match crate::computer_routes::fetch_computer(&state, &user, &id).await {
        Ok(Some(c)) => c,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "computer not found" }))).into_response(),
        Err(resp) => return resp,
    };
    run(state, user, move |conn, v| {
        // Owner only: the people who answer its control asks, listed
        // explicitly (no "nobody answers here" fallback for these switches).
        let answerers = crate::computer_routes::control_answerers(conn, &computer).map_err(dbf)?;
        if !answerers.iter().any(|a| *a == v.user_id) {
            return Err(forbidden("Only the computer's owner can change these switches."));
        }
        let at = chrono::Utc::now().to_rfc3339();
        for (kind, enabled) in [("remote_control_open", body.remote_control_open), ("agents_may_use", body.agents_may_use)] {
            conn.execute(
                "INSERT INTO computer_standing_permissions (computer_id, subject_kind, subject_id, kind, enabled, updated_by, updated_at)
                 VALUES (?1, 'owner', '', ?2, ?3, ?4, ?5)
                 ON CONFLICT(computer_id, subject_kind, subject_id, kind)
                 DO UPDATE SET enabled = excluded.enabled, updated_by = excluded.updated_by, updated_at = excluded.updated_at",
                params![id, kind, enabled as i64, v.user_id, at],
            )
            .map_err(dbf)?;
        }
        let body = standing_json(conn, &id).map_err(dbf)?;
        Ok(Done { audit: vec![Audit::new(&id, AUDIT_STANDING, body.clone())], body })
    })
    .await
}

// ------------------------------------------------------------------ pairing codes

/// The credential cloud-api issues the code for: the caller's own bearer
/// (Clerk session or API token), else this runtime's device token when the
/// caller is the person it is paired to. `None` = nothing that speaks for
/// the caller.
fn pairing_credentials(headers: &HeaderMap, user_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(bearer) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.starts_with("Bearer "))
    {
        out.push(bearer.to_string());
    }
    let secret = crate::relay_auth::process_secret();
    if crate::relay_auth::RelaySecret::paired_owner(secret.as_ref()).as_deref() == Some(user_id) {
        if let Some(token) = crate::relay_auth::RelaySecret::device_token(secret.as_ref()) {
            out.push(format!("Bearer {token}"));
        }
    }
    out
}

/// The contract's `ControlPairingCode` from cloud-api's answer.
pub fn pairing_code_json(cloud: &Value) -> Option<Value> {
    let code = cloud.get("code")?.as_str()?;
    let field = |camel: &str, snake: &str| cloud.get(camel).or_else(|| cloud.get(snake)).cloned().unwrap_or(Value::Null);
    Some(json!({
        "code": code,
        "expires_at": field("expiresAt", "expires_at"),
        "command": field("command", "command"),
        "install_command": field("installCommand", "install_command"),
        "code_command": field("codeCommand", "code_command"),
        "redeem_path": "/api/v1/computers/pair",
    }))
}

async fn create_pairing_code_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, headers: HeaderMap) -> Response {
    let credentials = pairing_credentials(&headers, &user.user_id);
    if credentials.is_empty() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "not_signed_in", "message": "Sign in to Allternit to make a pairing code." })),
        )
            .into_response();
    }
    let url = format!("{}{CLOUD_PAIRING_CODES_PATH}", crate::phone_sync::cloud_base());
    let mut last = (StatusCode::BAD_GATEWAY, json!({ "error": "cloud_unreachable", "message": "Allternit couldn't make a code right now. Try again." }));
    for auth in credentials {
        let sent = crate::net_client::client()
            .post(&url)
            .header("authorization", auth)
            .header("content-type", "application/json")
            .body("{}")
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await;
        let res = match sent {
            Ok(res) => res,
            Err(e) => {
                tracing::debug!(error = %e, "control pairing code: cloud unreachable");
                continue;
            }
        };
        let status = res.status();
        let answer: Value = res.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            let Some(body) = pairing_code_json(&answer) else {
                return (StatusCode::BAD_GATEWAY, Json(json!({ "error": "cloud_bad_answer" }))).into_response();
            };
            crate::computer_audit::log_computer_access(
                &state.db,
                "",
                &user.user_id,
                AUDIT_PAIRING_CODE,
                &json!({ "expires_at": body["expires_at"] }).to_string(),
            );
            return (StatusCode::CREATED, Json(body)).into_response();
        }
        // A local session token cloud-api doesn't know: try the next credential.
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            last = (StatusCode::UNAUTHORIZED, json!({ "error": "not_signed_in", "message": "Sign in to Allternit to make a pairing code." }));
            continue;
        }
        let code = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        return (code, Json(answer)).into_response();
    }
    (last.0, Json(last.1)).into_response()
}
