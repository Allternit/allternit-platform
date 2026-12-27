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
//! - `POST /computers/:id/wake`, `GET|POST /control/wake-targets`,
//!   `DELETE /control/wake-targets/:id`, `POST /control/wake-targets/:id/wake`:
//!   Wake-on-LAN (step A4, see the A4 section below).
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
        // A3: one call per surface for Overview, Requests and Tools, and the live session.
        .route("/control/overview", get(overview_route))
        .route("/control/requests", get(requests_route))
        .route("/control/tools", get(tools_route))
        .route("/computers/:id/session", get(session_route))
        // A4: Wake-on-LAN through a computer on the sleeping one's network.
        .route("/computers/:id/wake", post(wake_computer_route))
        .route("/control/wake-targets", get(list_wake_targets_route).post(create_wake_target_route))
        .route("/control/wake-targets/:id", axum::routing::delete(delete_wake_target_route))
        .route("/control/wake-targets/:id/wake", post(wake_target_route))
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
fn require_org_role_id(conn: &Connection, org: &str, role_id: &str) -> Result<(), Fail> {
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
        require_org_role_id(conn, &org, &role_id)?;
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
        require_org_role_id(conn, &org, &role_id)?;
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

// ================================================================== A3
//
// Overview, Requests, Tools and the live session (Control plan step A3).
//
// Routing (checked 2026-12-16): ai.allternit.com, the PWA and the phones call
// `https://api.allternit.com/api/v1/...` (cloud-api). cloud-api serves no
// `/control/*` or `/computers/:id/control|session` route, so its fallback
// (`routes/data_plane_fallback.rs`) relays them to the caller's default node,
// where this runtime answers. Overview is therefore one call from every
// surface (D5): the local parts (places, computers, asks, approvals,
// subscriptions) come from this database, and cloud-api's console alerts are
// fetched here with the caller's bearer. When that fetch fails the answer
// says so in `unavailable: ["alerts"]` instead of leaving them out silently.

/// 48 slots of 30 minutes: the last 24 hours, the newest slot last.
pub const HEALTH_SLOTS: usize = 48;
pub const HEALTH_SLOT_SECS: i64 = 1800;
/// How often [`run_sampler`] samples computer health and sweeps ended grants.
const SAMPLE_EVERY: std::time::Duration = std::time::Duration::from_secs(300);
/// Samples older than this are dropped.
const SAMPLE_KEEP_SECS: i64 = 2 * 24 * 3600;
/// cloud-api's console alert events (`routes/computer_alerts.rs`).
pub const CLOUD_ALERTS_PATH: &str = "/api/v1/computers/alerts";
const MAX_ATTENTION: usize = 50;
/// The most people one control ask alerts (owner, org admins, place admins).
pub const MAX_PUSH_RECIPIENTS: usize = 20;

fn iso_at(secs: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0).map(|d| d.to_rfc3339()).unwrap_or_default()
}

/// A stored time as unix seconds: RFC 3339 or SQLite's `YYYY-MM-DD HH:MM:SS` (UTC).
pub fn parse_any_ts(value: &str) -> Option<i64> {
    let value = value.trim();
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(value) {
        return Some(t.timestamp());
    }
    chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S").ok().map(|t| t.and_utc().timestamp())
}

fn iso_or_raw(value: Option<String>) -> Option<String> {
    value.map(|v| parse_any_ts(&v).map(iso_at).unwrap_or(v))
}

/// A person's display name (name, else email).
fn person_name(conn: &Connection, user_id: &str) -> rusqlite::Result<Option<String>> {
    Ok(conn
        .query_row("SELECT COALESCE(NULLIF(name, ''), email) FROM users WHERE id = ?1", params![user_id], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

/// What to call whoever asked: their label, a person's name, else plain words.
fn requester_name(conn: &Connection, from: &crate::computer_control_lease::Holder) -> rusqlite::Result<String> {
    use crate::computer_control_lease::HolderKind;
    if let Some(label) = from.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        return Ok(label.to_string());
    }
    Ok(match from.kind {
        HolderKind::User => person_name(conn, &from.id)?.unwrap_or_else(|| "Someone".to_string()),
        _ => "An agent".to_string(),
    })
}

/// Every row of `sql`, mapped.
fn rows_of<T, P: rusqlite::Params>(conn: &Connection, sql: &str, p: P, f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> rusqlite::Result<Vec<T>> {
    let mut stmt = conn.prepare(sql)?;
    let out = stmt.query_map(p, f)?.collect::<rusqlite::Result<Vec<T>>>();
    out
}

fn soft<T: Default>(what: &str, result: rusqlite::Result<T>) -> T {
    result.unwrap_or_else(|e| {
        tracing::debug!(error = %e, source = what, "control: a source could not be read");
        T::default()
    })
}

/// One computer the viewer can see, with what Overview needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenComputer {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub group_id: Option<String>,
    pub last_seen: Option<String>,
}

/// Whether a computer counts as up (`Some(true)`), down (`Some(false)`), or
/// is off on purpose and left out of health (`None`): a cloud computer the
/// person stopped, or one still being made.
pub fn availability(kind: &str, status: &str) -> Option<bool> {
    match status {
        "running" => Some(true),
        "deleted" => None,
        "stopped" | "creating" if kind == "cloud_desktop" => None,
        _ => Some(false),
    }
}

fn visible_computers(conn: &Connection, v: &Viewer, owner: &Owner) -> rusqlite::Result<Vec<SeenComputer>> {
    let visibility = crate::computer_routes::computer_visibility_clause(1, Some(2));
    let sql = format!(
        "SELECT c.id, c.name, c.kind, c.status, c.group_id, COALESCE(c.last_activity_at, c.updated_at)
         FROM computers c LEFT JOIN agents a ON a.id = c.bot_id
         WHERE {visibility} AND c.status != 'deleted' AND IFNULL(c.role, 'user') = 'user'
         ORDER BY c.name, c.id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![v.user_id, owner.org_id()], |r| {
        Ok(SeenComputer {
            id: r.get(0)?,
            name: r.get(1)?,
            kind: r.get(2)?,
            status: r.get(3)?,
            group_id: r.get(4)?,
            last_seen: iso_or_raw(r.get(5)?),
        })
    })?;
    rows.collect()
}

// ------------------------------------------------------------------ health series

/// The key one health sample is stored under: the place, or the owner's
/// computers that are in no place.
pub fn health_key(group_id: Option<&str>, owner_type: &str, owner_id: &str) -> String {
    match group_id.filter(|g| !g.is_empty()) {
        Some(place) => format!("place:{place}"),
        None => format!("unplaced:{owner_type}:{owner_id}"),
    }
}

/// 48 half-hour slots ending with the one `now` is in. Each slot is the share
/// of counted computers that were up across that slot's samples (0 to 1,
/// three decimals), or `None` when nothing was sampled then (the runtime was
/// asleep, or there were no computers). `samples` are `(slot_start,
/// online_sum, total_sum)`, any number per slot.
pub fn health_series(samples: &[(i64, i64, i64)], now: i64) -> Vec<Option<f64>> {
    let current = now - now.rem_euclid(HEALTH_SLOT_SECS);
    let first = current - (HEALTH_SLOTS as i64 - 1) * HEALTH_SLOT_SECS;
    let mut sums = vec![(0i64, 0i64); HEALTH_SLOTS];
    for &(slot, online, total) in samples {
        if slot < first || slot > current || slot.rem_euclid(HEALTH_SLOT_SECS) != 0 {
            continue;
        }
        let i = ((slot - first) / HEALTH_SLOT_SECS) as usize;
        sums[i].0 += online.max(0);
        sums[i].1 += total.max(0);
    }
    sums.into_iter()
        .map(|(online, total)| (total > 0).then(|| ((online.min(total) as f64 / total as f64) * 1000.0).round() / 1000.0))
        .collect()
}

fn health_samples(conn: &Connection, keys: &[String], now: i64) -> rusqlite::Result<Vec<(i64, i64, i64)>> {
    let from = now - now.rem_euclid(HEALTH_SLOT_SECS) - (HEALTH_SLOTS as i64 - 1) * HEALTH_SLOT_SECS;
    let mut stmt = conn.prepare(
        "SELECT slot_start, online_sum, total_sum FROM control_health_samples WHERE scope_key = ?1 AND slot_start >= ?2",
    )?;
    let mut out = Vec::new();
    for key in keys {
        for row in stmt.query_map(params![key, from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
            out.push(row?);
        }
    }
    Ok(out)
}

/// Add one sample of every computer's health to its place's slot.
pub fn sample_health(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    let slot = now - now.rem_euclid(HEALTH_SLOT_SECS);
    let mut sums: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT kind, status, group_id, owner_type, owner_id FROM computers
             WHERE status != 'deleted' AND IFNULL(role, 'user') = 'user'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
        })?;
        for row in rows {
            let (kind, status, group, owner_type, owner_id) = row?;
            let Some(up) = availability(&kind, &status) else { continue };
            let entry = sums.entry(health_key(group.as_deref(), &owner_type, &owner_id)).or_insert((0, 0));
            entry.0 += up as i64;
            entry.1 += 1;
        }
    }
    for (key, (online, total)) in sums {
        conn.execute(
            "INSERT INTO control_health_samples (scope_key, slot_start, online_sum, total_sum) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(scope_key, slot_start) DO UPDATE SET
                online_sum = online_sum + excluded.online_sum, total_sum = total_sum + excluded.total_sum",
            params![key, slot, online, total],
        )?;
    }
    conn.execute("DELETE FROM control_health_samples WHERE slot_start < ?1", params![now - SAMPLE_KEEP_SECS])?;
    Ok(())
}

/// Write `expired` to the history of every grant whose time ran out, once.
/// The lease under a grant already ends with it (lease renewal is capped at
/// `ends_at`), so this only records it.
pub fn sweep_expired_grants(conn: &Connection, data_dir: &std::path::Path, now: i64) {
    let ended: Vec<(String, String, Option<String>, String)> = soft(
        "expired grants",
        rows_of(
            conn,
            "SELECT id, computer_id, grantee_label, grantee_id FROM computer_control_grants
             WHERE revoked_at IS NULL AND expiry_logged = 0 AND ends_at <= ?1 LIMIT 200",
            params![iso_at(now)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ),
    );
    for (id, computer, label, grantee) in ended {
        let claimed = soft(
            "expired grant claim",
            conn.execute("UPDATE computer_control_grants SET expiry_logged = 1 WHERE id = ?1 AND expiry_logged = 0", params![id]),
        );
        if claimed == 1 {
            let who = label.filter(|l| !l.trim().is_empty()).unwrap_or(grantee);
            crate::computer_history::record_control(data_dir, &computer, crate::computer_history::ControlEvent::Expired, &who, None);
        }
    }
}

/// Background task (main.rs): every 5 minutes, sample health and record
/// grants that ended.
pub async fn run_sampler(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(SAMPLE_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let (db, dir) = (state.db.clone(), state.data_dir.clone());
        let result = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
            let conn = db.connect()?;
            let at = now();
            sample_health(&conn, at)?;
            sweep_expired_grants(&conn, &dir, at);
            Ok(())
        })
        .await;
        if let Ok(Err(e)) = result {
            tracing::debug!(error = %e, "control health sample failed");
        }
    }
}

// ------------------------------------------------------------------ requests

fn org_member_role(conn: &Connection, org_id: &str, user_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT role FROM organization_members WHERE organization_id = ?1 AND user_id = ?2",
        params![org_id, user_id],
        |r| r.get(0),
    )
    .optional()
}

/// Control asks the viewer answers, on computers they can see in this scope.
fn control_requests(conn: &Connection, v: &Viewer, owner: &Owner, now: i64) -> rusqlite::Result<Vec<Value>> {
    use crate::computer_control_lease::{self as lease, HolderKind};
    let visibility = crate::computer_routes::computer_visibility_clause(1, Some(2));
    let sql = format!(
        "SELECT DISTINCT h.computer_id, c.name, c.owner_type, c.owner_id, g.name
         FROM computer_control_handoffs h
         JOIN computers c ON c.id = h.computer_id
         LEFT JOIN agents a ON a.id = c.bot_id
         LEFT JOIN computer_groups g ON g.id = c.group_id
         WHERE h.status = 'pending' AND h.duration_secs IS NOT NULL AND h.expires_at > ?3
           AND c.status != 'deleted' AND {visibility}"
    );
    let computers: Vec<(String, String, String, String, Option<String>)> = {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![v.user_id, owner.org_id(), iso_at(now)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (computer_id, computer_name, owner_type, owner_id, place) in computers {
        if !crate::computer_routes::is_control_answerer_by_id(conn, &computer_id, &v.user_id)?.unwrap_or(false) {
            continue;
        }
        for h in lease::pending_handoffs(conn, &computer_id, now)? {
            if !h.is_consent() || (h.from.kind == HolderKind::User && h.from.id == v.user_id) {
                continue;
            }
            let role = match (owner_type.as_str(), h.from.kind) {
                ("org", HolderKind::User) => org_member_role(conn, &owner_id, &h.from.id)?,
                (_, HolderKind::User) => None,
                _ => Some("agent".to_string()),
            };
            out.push(json!({
                "kind": "control",
                "id": h.id,
                "computer_id": computer_id,
                "computer_name": computer_name,
                "requester_name": requester_name(conn, &h.from)?,
                "requester_kind": h.from.kind,
                "requester_role": role,
                "place": place,
                "reason": h.reason,
                "duration_secs": h.duration_secs,
                "scopes": h.scopes,
                "shared": h.shared,
                "asked_at": h.created_at,
                "expires_at": h.expires_at,
            }));
        }
    }
    Ok(out)
}

/// Phones waiting for the viewer to approve pairing (`phone_app`).
fn pairing_requests(pairs: &[(Value, String)]) -> Vec<Value> {
    pairs
        .iter()
        .map(|(p, asked_at)| {
            let phone = p.get("phoneId").and_then(Value::as_str).unwrap_or_default();
            let name = p.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty());
            let model = p.get("model").and_then(Value::as_str).filter(|n| !n.trim().is_empty());
            json!({
                "kind": "pairing",
                "id": format!("phone:{phone}"),
                "computer_id": Value::Null,
                "requester_name": name.or(model).unwrap_or("A phone"),
                "requester_role": Value::Null,
                "place": Value::Null,
                "reason": model,
                "duration_secs": Value::Null,
                "scopes": [],
                "asked_at": asked_at,
                "expires_at": p.get("expiresAt").cloned().unwrap_or(Value::Null),
                "phone_id": phone,
                "platform": p.get("platform").cloned().unwrap_or(Value::Null),
                "code": p.get("code").cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

/// The viewer's open agent approvals (the Needs-you inbox approval kinds).
fn agent_approvals(conn: &Connection, user_id: &str) -> Vec<Value> {
    let items = soft("needs-you inbox", crate::inbox_needs::collect(conn, user_id, crate::inbox_needs::DEFAULT_UNANSWERED_MINUTES));
    items
        .into_iter()
        .filter(|it| {
            let kind = it.get("kind").and_then(Value::as_str).unwrap_or_default();
            kind == "kernel_approval" || crate::inbox_needs::APPROVAL_KINDS.contains(&kind)
        })
        .map(|it| {
            let bot = it.get("botName").and_then(Value::as_str).filter(|b| !b.trim().is_empty());
            json!({
                "kind": "agent_approval",
                "id": it["id"],
                "computer_id": Value::Null,
                "requester_name": bot.unwrap_or("An agent"),
                "requester_role": "agent",
                "place": Value::Null,
                "reason": it.get("summary").cloned().unwrap_or(Value::Null),
                "duration_secs": Value::Null,
                "scopes": [],
                "asked_at": it.get("at").cloned().unwrap_or(Value::Null),
                "inbox_kind": it["kind"],
                "bot_id": it.get("botId").cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

fn newest_first(items: &mut [Value]) {
    let at = |v: &Value| v.get("asked_at").and_then(Value::as_str).and_then(parse_any_ts).unwrap_or(0);
    items.sort_by_key(|v| std::cmp::Reverse(at(v)));
}

fn all_requests(conn: &Connection, v: &Viewer, owner: &Owner, pairs: &[(Value, String)], now: i64) -> Result<Vec<Value>, Fail> {
    let mut requests = control_requests(conn, v, owner, now).map_err(dbf)?;
    requests.extend(pairing_requests(pairs));
    requests.extend(agent_approvals(conn, &v.user_id));
    newest_first(&mut requests);
    Ok(requests)
}

/// The most sent asks `GET /control/requests?direction=sent` lists.
pub const MAX_SENT_ASKS: usize = 50;

/// Where one ask the caller sent stands now (`direction=sent`):
/// - `pending`: open, and its 10 minutes to answer have not run out;
/// - `expired`: nobody answered in time (a pending row past `expires_at`
///   counts too, before the next read marks it);
/// - `declined`;
/// - `allowed`: allowed and the grant is still running (see `ends_at`);
/// - `stopped`: allowed, then stopped early by the owner or the asker;
/// - `ended`: allowed, and its time ran out.
///
/// `grant` is the grant's `(ends_at, revoked_at)` when the ask was allowed.
/// `None` for a status that is not shown (`cancelled`: the asker asked
/// again, so the newer ask stands for it).
pub fn sent_state(status: &str, expires_at: &str, grant: Option<(&str, Option<&str>)>, now: i64) -> Option<&'static str> {
    let past = |at: &str| parse_any_ts(at).is_none_or(|t| t <= now);
    Some(match status {
        "pending" if past(expires_at) => "expired",
        "pending" => "pending",
        "expired" => "expired",
        "declined" => "declined",
        "accepted" => match grant {
            Some((_, Some(revoked))) if !revoked.trim().is_empty() => "stopped",
            Some((ends_at, _)) if !past(ends_at) => "allowed",
            _ => "ended",
        },
        _ => return None,
    })
}

/// One row of a sent ask, as read.
struct SentRow {
    id: String,
    computer_id: String,
    computer_name: Option<String>,
    place: Option<String>,
    status: String,
    reason: Option<String>,
    duration_secs: Option<i64>,
    scopes: Option<String>,
    created_at: String,
    expires_at: String,
    resolved_at: Option<String>,
    grant_id: Option<String>,
    ends_at: Option<String>,
    revoked_at: Option<String>,
    granted_by: Option<String>,
}

/// Control asks the viewer sent (newest first, at most [`MAX_SENT_ASKS`]),
/// with where each stands, so "You asked" survives a reload. Only the
/// viewer's own asks as a person; every computer they asked about, in any
/// scope.
fn sent_requests(conn: &Connection, v: &Viewer, now: i64) -> rusqlite::Result<Vec<Value>> {
    let rows = rows_of(
        conn,
        "SELECT h.id, h.computer_id, c.name, g.name, h.status, h.reason, h.duration_secs, h.scopes,
                h.created_at, h.expires_at, h.resolved_at, gr.id, gr.ends_at, gr.revoked_at, gr.granted_by
         FROM computer_control_handoffs h
         LEFT JOIN computers c ON c.id = h.computer_id
         LEFT JOIN computer_groups g ON g.id = c.group_id
         LEFT JOIN computer_control_grants gr ON gr.handoff_id = h.id
         WHERE h.from_kind = 'user' AND h.from_id = ?1 AND h.direction = 'request' AND h.duration_secs IS NOT NULL
           AND h.status IN ('pending', 'accepted', 'declined', 'expired')
         ORDER BY h.created_at DESC LIMIT ?2",
        params![v.user_id, (MAX_SENT_ASKS * 2) as i64],
        |r| {
            Ok(SentRow {
                id: r.get(0)?,
                computer_id: r.get(1)?,
                computer_name: r.get(2)?,
                place: r.get(3)?,
                status: r.get(4)?,
                reason: r.get(5)?,
                duration_secs: r.get(6)?,
                scopes: r.get(7)?,
                created_at: r.get(8)?,
                expires_at: r.get(9)?,
                resolved_at: r.get(10)?,
                grant_id: r.get(11)?,
                ends_at: r.get(12)?,
                revoked_at: r.get(13)?,
                granted_by: r.get(14)?,
            })
        },
    )?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        // One grant per ask; a second join row would repeat the ask.
        if !seen.insert(row.id.clone()) {
            continue;
        }
        let grant = row.ends_at.as_deref().map(|ends| (ends, row.revoked_at.as_deref()));
        let Some(state) = sent_state(&row.status, &row.expires_at, grant, now) else { continue };
        let (scopes, shared) = crate::computer_control_lease::parse_scopes(row.scopes.as_deref());
        let allowed_by = match row.granted_by.as_deref() {
            Some(uid) => person_name(conn, uid)?,
            None => None,
        };
        out.push(json!({
            "kind": "control",
            "direction": "sent",
            "id": row.id,
            "state": state,
            "computer_id": row.computer_id,
            "computer_name": row.computer_name,
            "place": row.place,
            "reason": row.reason,
            "duration_secs": row.duration_secs,
            "scopes": scopes,
            "shared": shared,
            "asked_at": row.created_at,
            "expires_at": row.expires_at,
            "answered_at": if state == "pending" { None } else { iso_or_raw(row.resolved_at) },
            "grant_id": row.grant_id,
            "ends_at": row.ends_at,
            "stopped_at": row.revoked_at,
            "allowed_by_name": allowed_by,
        }));
        if out.len() >= MAX_SENT_ASKS {
            break;
        }
    }
    Ok(out)
}

#[derive(Debug, Deserialize, Default)]
struct RequestsQuery {
    #[serde(default)]
    org: Option<String>,
    /// `received` (default): asks the caller answers; `sent`: asks the caller made.
    #[serde(default)]
    direction: Option<String>,
}

async fn requests_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<RequestsQuery>) -> Response {
    match q.direction.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        None | Some("received") => {}
        Some("sent") => {
            return run(state, user, move |conn, v| {
                done(json!({ "requests": sent_requests(conn, v, now()).map_err(dbf)? }))
            })
            .await
        }
        Some(_) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_direction", "message": "direction is received or sent." })))
                .into_response()
        }
    }
    let pairs = crate::phone_app::pending_pair_requests(&user.user_id).await;
    run(state, user, move |conn, v| {
        let owner = scope(conn, v, q.org.as_deref())?;
        done(json!({ "requests": all_requests(conn, v, &owner, &pairs, now())? }))
    })
    .await
}

// ------------------------------------------------------------------ needs attention

/// One event from cloud-api's console alerts (newest first as it lists them).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CloudAlert {
    pub computer_id: String,
    pub computer_name: String,
    pub rule: String,
    /// `fired` or `resolved`.
    pub state: String,
    pub message: String,
    pub at: String,
}

impl CloudAlert {
    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let alert = CloudAlert {
            computer_id: s("computerId"),
            computer_name: s("computerName"),
            rule: s("rule"),
            state: s("state"),
            message: s("message"),
            at: s("at"),
        };
        (!alert.computer_id.is_empty() && !alert.rule.is_empty()).then_some(alert)
    }
}

/// A Subscriptions login that needs the person (not ready, not paused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubIssue {
    pub login_id: String,
    pub provider: Option<String>,
    pub health: String,
    pub updated_at: String,
}

fn subscription_issues(conn: &Connection, user_id: &str) -> Vec<SubIssue> {
    soft(
        "subscription logins",
        rows_of(
            conn,
            "SELECT login_id, provider, health, updated_at FROM subscription_login_health
             WHERE owner = ?1 AND health NOT IN ('ready', 'paused') ORDER BY updated_at DESC",
            params![user_id],
            |r| Ok(SubIssue { login_id: r.get(0)?, provider: r.get(1)?, health: r.get(2)?, updated_at: r.get(3)? }),
        ),
    )
}

fn attention(kind: &str, reference: &str, title: String, detail: String, action: &str, at: Option<&str>) -> Value {
    json!({ "kind": kind, "ref": reference, "title": title, "detail": detail, "action": action, "at": at })
}

fn alert_title(rule: &str, name: &str) -> String {
    match rule {
        "offline" => format!("{name} is offline"),
        "cpu" => format!("{name} is busy"),
        "disk" => format!("{name} is running out of space"),
        "memory" => format!("{name} is low on memory"),
        _ => format!("{name} needs a look"),
    }
}

fn subscription_detail(health: &str) -> (&'static str, &'static str) {
    match health {
        "auth_required" => ("Sign in again to keep using it.", "sign_in"),
        "challenge_presented" => ("A check is waiting. Open it to continue.", "sign_in"),
        "account_restricted" => ("The provider restricted this account.", "open"),
        "rate_limited" | "capped" | "over_limit" => ("It hit its usage limit.", "open"),
        _ => ("It isn't working right now.", "open"),
    }
}

/// The server-side merge behind `needs_attention` (Control plan section 3):
/// asks that wait on the viewer first (newest first), then console alerts
/// that are still firing (only the newest event per computer and rule
/// counts, so a resolved alert drops out), then computers that are down and
/// have no offline alert already listed, then Subscriptions logins that need
/// the person. At most 50 items.
pub fn merge_attention(requests: &[Value], alerts: &[CloudAlert], down: &[SeenComputer], subs: &[SubIssue]) -> Vec<Value> {
    let mut out = Vec::new();
    for r in requests {
        let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let who = Some(s("requester_name")).filter(|w| !w.is_empty()).unwrap_or_else(|| "Someone".to_string());
        let (kind, title) = match s("kind").as_str() {
            "control" => {
                let what = Some(s("computer_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "a computer".to_string());
                ("control_request", format!("{who} asks to control {what}"))
            }
            "pairing" => ("pairing_request", format!("{who} wants to pair")),
            _ => ("agent_approval", format!("{who} needs your OK")),
        };
        let at = s("asked_at");
        out.push(attention(kind, &s("id"), title, s("reason"), "review", Some(at.as_str()).filter(|a| !a.is_empty())));
    }
    let mut sorted: Vec<&CloudAlert> = alerts.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(parse_any_ts(&a.at).unwrap_or(0)));
    let mut seen = HashSet::new();
    let mut offline_alerted = HashSet::new();
    for a in sorted {
        if !seen.insert((a.computer_id.as_str(), a.rule.as_str())) || a.state != "fired" {
            continue;
        }
        if a.rule == "offline" {
            offline_alerted.insert(a.computer_id.as_str());
        }
        let name = if a.computer_name.is_empty() { "A computer" } else { a.computer_name.as_str() };
        out.push(attention("alert", &a.computer_id, alert_title(&a.rule, name), a.message.clone(), "open_computer", Some(a.at.as_str())));
    }
    for c in down {
        if offline_alerted.contains(c.id.as_str()) {
            continue;
        }
        let detail = match c.last_seen.as_deref() {
            Some(at) => format!("Last seen {at}."),
            None => "Not seen yet.".to_string(),
        };
        out.push(attention("offline", &c.id, format!("{} is offline", c.name), detail, "wake", c.last_seen.as_deref()));
    }
    for s in subs {
        let (detail, action) = subscription_detail(&s.health);
        let provider = s.provider.as_deref().filter(|p| !p.is_empty()).unwrap_or("A subscription");
        out.push(attention("subscription", &s.login_id, format!("{provider} needs you"), detail.to_string(), action, Some(s.updated_at.as_str())));
    }
    out.truncate(MAX_ATTENTION);
    out
}

/// cloud-api's console alerts for the caller, with the caller's bearer (else
/// this runtime's device token when the caller is its paired owner). `None`
/// when cloud-api can't be asked or refuses: Overview then says so.
async fn fetch_cloud_alerts(headers: &HeaderMap, user_id: &str) -> Option<Vec<CloudAlert>> {
    let url = format!("{}{CLOUD_ALERTS_PATH}?limit=200", crate::phone_sync::cloud_base());
    for auth in pairing_credentials(headers, user_id) {
        let sent = crate::net_client::client()
            .get(&url)
            .header("authorization", auth)
            .timeout(std::time::Duration::from_secs(4))
            .send()
            .await;
        let Ok(res) = sent else { return None };
        let status = res.status();
        if status.is_success() {
            let body: Value = res.json().await.ok()?;
            let alerts = body.get("alerts")?.as_array()?;
            return Some(alerts.iter().filter_map(CloudAlert::from_json).collect());
        }
        if status != reqwest::StatusCode::UNAUTHORIZED && status != reqwest::StatusCode::FORBIDDEN {
            return None;
        }
    }
    None
}

// ------------------------------------------------------------------ overview

#[derive(Debug, Deserialize, Default)]
struct OverviewQuery {
    #[serde(default)]
    org: Option<String>,
    #[serde(default)]
    place: Option<String>,
    /// Comma list of `online`, `offline`.
    #[serde(default)]
    status: Option<String>,
    /// `1h`, `24h`, `7d`, `30d`: computers seen within that time.
    #[serde(default)]
    last_seen: Option<String>,
}

fn parse_status_filter(raw: Option<&str>) -> Result<Option<(bool, bool)>, Fail> {
    let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else { return Ok(None) };
    let (mut online, mut offline) = (false, false);
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part {
            "online" => online = true,
            "offline" => offline = true,
            other => return Err(bad("invalid_status", format!("unknown status `{other}`; use online or offline"))),
        }
    }
    Ok(Some((online, offline)))
}

fn parse_last_seen(raw: Option<&str>) -> Result<Option<i64>, Fail> {
    let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else { return Ok(None) };
    let unit = raw.chars().last().unwrap_or('?');
    let (n, unit) = (&raw[..raw.len() - unit.len_utf8()], unit);
    let n: i64 = n.parse().ok().filter(|n| *n > 0 && *n <= 365 * 24).ok_or_else(|| bad("invalid_last_seen", "last_seen is like 1h, 24h, 7d or 30d."))?;
    match unit {
        'h' => Ok(Some(n * 3600)),
        'd' => Ok(Some(n * 86_400)),
        _ => Err(bad("invalid_last_seen", "last_seen is like 1h, 24h, 7d or 30d.")),
    }
}

async fn overview_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Query(q): Query<OverviewQuery>,
) -> Response {
    let alerts = fetch_cloud_alerts(&headers, &user.user_id).await;
    let pairs = crate::phone_app::pending_pair_requests(&user.user_id).await;
    let data_dir = state.data_dir.clone();
    run(state, user, move |conn, v| {
        let at = now();
        sweep_expired_grants(conn, &data_dir, at);
        let owner = scope(conn, v, q.org.as_deref())?;
        let place = match q.place.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => {
                let (place_owner, _) = visible_place(conn, v, p)?;
                if place_owner != owner {
                    return Err(fail(StatusCode::NOT_FOUND, "place_not_found", "That place doesn't exist."));
                }
                Some(p.to_string())
            }
            None => None,
        };
        let status = parse_status_filter(q.status.as_deref())?;
        let since = parse_last_seen(q.last_seen.as_deref())?.map(|secs| at - secs);
        let computers: Vec<SeenComputer> = visible_computers(conn, v, &owner)
            .map_err(dbf)?
            .into_iter()
            .filter(|c| place.as_deref().is_none_or(|p| c.group_id.as_deref() == Some(p)))
            .filter(|c| match (status, availability(&c.kind, &c.status)) {
                (None, _) => true,
                (Some((online, _)), Some(true)) => online,
                (Some((_, offline)), Some(false)) => offline,
                (Some(_), None) => false,
            })
            .filter(|c| since.is_none_or(|s| c.last_seen.as_deref().and_then(parse_any_ts).is_some_and(|t| t >= s)))
            .collect();

        let mut places = list_places(conn, &owner).map_err(dbf)?;
        places.retain(|p| place.as_deref().is_none_or(|id| p["id"] == id));
        let mut keys = Vec::new();
        for p in places.iter_mut() {
            let id = p["id"].as_str().unwrap_or_default().to_string();
            let key = health_key(Some(&id), "", "");
            p["counts"]["computer"] = json!(computers.iter().filter(|c| c.group_id.as_deref() == Some(id.as_str())).count());
            p["health"] = json!(health_series(&health_samples(conn, std::slice::from_ref(&key), at).map_err(dbf)?, at));
            keys.push(key);
        }
        if place.is_none() {
            keys.push(health_key(None, owner.owner_type(), owner.owner_id()));
            if owner.org_id().is_some() {
                keys.push(health_key(None, "user", &v.user_id));
            }
        }
        let health = health_series(&health_samples(conn, &keys, at).map_err(dbf)?, at);

        let in_view: HashSet<&str> = computers.iter().map(|c| c.id.as_str()).collect();
        let mut requests = all_requests(conn, v, &owner, &pairs, at)?;
        if place.is_some() {
            requests.retain(|r| r["kind"] == "control" && r["computer_id"].as_str().is_some_and(|c| in_view.contains(c)));
        }
        let down: Vec<SeenComputer> = computers.iter().filter(|c| availability(&c.kind, &c.status) == Some(false)).cloned().collect();
        let cloud: Vec<CloudAlert> = alerts
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|a| place.is_none() || in_view.contains(a.computer_id.as_str()))
            .cloned()
            .collect();
        let subs = if place.is_none() { subscription_issues(conn, &v.user_id) } else { Vec::new() };
        let mut body = json!({
            "places": places,
            "health": health,
            "needs_attention": merge_attention(&requests, &cloud, &down, &subs),
        });
        if alerts.is_none() {
            body["unavailable"] = json!(["alerts"]);
        }
        done(body)
    })
    .await
}

// ------------------------------------------------------------------ tools

fn tool(kind: &str, id: &str, name: String, status: &str, used_by: Option<Vec<String>>, last_used_at: Option<String>) -> Value {
    json!({ "kind": kind, "id": id, "name": name, "status": status, "used_by": used_by, "last_used_at": last_used_at })
}

/// Everything the viewer connected on this runtime. Secrets are names only.
/// `used_by` and `last_used_at` are null wherever this runtime keeps no
/// record of them (connectors, MCP servers and SSH hosts don't log which bot
/// used them). The browser extension is not listed: its pairing lives in the
/// browser, and this runtime has no record of it.
fn list_tools(conn: &Connection, user_id: &str, now_secs: i64) -> Vec<Value> {
    let mut out = Vec::new();
    let connectors: Vec<(String, String, String)> = soft(
        "connectors",
        rows_of(conn, "SELECT id, connector_id, status FROM connector_connections WHERE user_id = ?1 ORDER BY connector_id", params![user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))),
    );
    for (id, name, status) in connectors {
        out.push(tool("connector", &id, name, &status, None, None));
    }
    let mcp: Vec<(String, String, bool)> = soft(
        "mcp servers",
        rows_of(conn, "SELECT id, name, enabled FROM mcp_connectors WHERE user_id = ?1 ORDER BY name", params![user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0))),
    );
    for (id, name, enabled) in mcp {
        out.push(tool("mcp", &id, name, if enabled { "on" } else { "off" }, None, None));
    }
    let agent_secrets: Vec<(String, String, String)> = soft(
        "agent secrets",
        rows_of(
            conn,
            "SELECT s.id, COALESCE(NULLIF(s.name, ''), s.key), COALESCE(a.name, s.agent_id)
             FROM agent_secrets s LEFT JOIN agents a ON a.id = s.agent_id
             WHERE s.user_id = ?1 AND s.key NOT LIKE 'harness:%' ORDER BY s.name",
            params![user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ),
    );
    for (id, name, agent) in agent_secrets {
        out.push(tool("secret", &id, name, "set", Some(vec![agent]), None));
    }
    let vault: Vec<(String, String, Option<String>, Option<String>, Option<String>)> = soft(
        "vault credentials",
        rows_of(
            conn,
            "SELECT v.id, v.provider, v.expires_at, COALESCE(a.name, v.agent_id),
                    (SELECT MAX(l.created_at) FROM vault_credential_use_log l WHERE l.credential_id = v.id)
             FROM allternit_vault_credentials v LEFT JOIN agents a ON a.id = v.agent_id
             WHERE v.user_id = ?1 AND v.revoked_at IS NULL ORDER BY v.provider",
            params![user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ),
    );
    for (id, provider, expires, agent, last_used) in vault {
        let expired = expires.as_deref().and_then(parse_any_ts).is_some_and(|t| t <= now_secs);
        out.push(tool("secret", &id, provider, if expired { "expired" } else { "set" }, agent.map(|a| vec![a]), iso_or_raw(last_used)));
    }
    let ssh: Vec<(String, String, String, Option<String>)> = soft(
        "ssh hosts",
        rows_of(conn, "SELECT id, name, status, last_connected_at FROM ssh_connections WHERE user_id = ?1 ORDER BY name", params![user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))),
    );
    for (id, name, status, last) in ssh {
        out.push(tool("ssh_host", &id, name, &status, None, iso_or_raw(last)));
    }
    out
}

async fn tools_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<OrgQuery>) -> Response {
    run(state, user, move |conn, v| {
        // Tools are the viewer's own; `org` only checks membership, as on every Control route.
        scope(conn, v, q.org.as_deref())?;
        done(json!({ "tools": list_tools(conn, &v.user_id, now()) }))
    })
    .await
}

// ------------------------------------------------------------------ session

const MAX_ACTIVITY: usize = 50;

async fn session_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    let computer = match crate::computer_routes::fetch_computer(&state, &user, &id).await {
        Ok(Some(c)) => c,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "computer not found" }))).into_response(),
        Err(resp) => return resp,
    };
    // Facts this runtime can read only about the machine it runs on; every
    // other computer reports none here, so they are null (the UI hides them).
    let this_device = crate::computer_routes::is_this_device(&computer);
    let (agent_version, uptime_secs, resolution) = if this_device {
        let uptime = tokio::task::spawn_blocking(|| host_probe::snapshot::snapshot().ok().map(|s| s.uptime_sec as i64)).await.ok().flatten();
        let resolution = crate::computer_routes::this_device_screen_points().await.map(|f| format!("{}x{}", f.width, f.height));
        (Some(env!("CARGO_PKG_VERSION").to_string()), uptime, resolution)
    } else {
        (None, None, None)
    };
    let open = crate::computer_ws::open_viewers(&id);
    let data_dir = state.data_dir.clone();
    let os = computer.os.clone();
    run(state, user, move |conn, _| {
        use crate::computer_control_lease as lease;
        let at = now();
        sweep_expired_grants(conn, &data_dir, at);
        let control = lease::current(conn, &id, at).map_err(dbf)?;
        let mut grant = match &control {
            Some(l) => lease::live_grant(conn, &id, &l.holder, at).map_err(dbf)?,
            None => None,
        };
        if grant.is_none() {
            let latest: Option<String> = conn
                .query_row(
                    "SELECT id FROM computer_control_grants WHERE computer_id = ?1 AND revoked_at IS NULL AND ends_at > ?2
                     ORDER BY ends_at DESC LIMIT 1",
                    params![id, iso_at(at)],
                    |r| r.get(0),
                )
                .optional()
                .map_err(dbf)?;
            if let Some(gid) = latest {
                grant = lease::grant_by_id(conn, &id, &gid).map_err(dbf)?;
            }
        }
        let mut viewers = Vec::new();
        for viewer in open {
            let label = match viewer.user_id.as_deref() {
                Some(uid) => person_name(conn, uid).map_err(dbf)?.unwrap_or_else(|| uid.to_string()),
                None => "Someone with a view-only link".to_string(),
            };
            viewers.push(json!({
                "id": viewer.id,
                "label": label,
                "kind": viewer.kind,
                "user_id": viewer.user_id,
                "read_only": viewer.read_only,
                "since": viewer.since,
            }));
        }
        let events = crate::computer_history::control_events(&data_dir, &id);
        let activity: Vec<Value> = events
            .iter()
            .skip(events.len().saturating_sub(MAX_ACTIVITY))
            .map(|s| json!({ "id": s.id, "at": s.at, "event": s.event, "actor": s.actor, "label": s.label }))
            .collect();
        done(json!({
            "lease": control,
            "grant": grant,
            "viewers": viewers,
            "agent_version": agent_version,
            "os": os,
            "uptime_secs": uptime_secs,
            "resolution": resolution,
            "activity": activity,
        }))
    })
    .await
}

// ------------------------------------------------------------------ ask alerts

/// Hand-offs already announced, so an agent that retries each step alerts
/// once per ask.
static ANNOUNCED: once_cell::sync::Lazy<std::sync::Mutex<std::collections::HashMap<String, i64>>> =
    once_cell::sync::Lazy::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// The push for one control ask (cloud-api `routes/aci_push.rs`, kind
/// `control_request`). The keys phones read are exactly `kind, computer_id,
/// handoff_id, requester_name, computer_name, reason, duration_secs`;
/// `recipients` and `org_id` tell cloud-api who to alert, and it checks them.
pub fn control_push_data(handoff: &crate::computer_control_lease::Handoff, computer_name: &str, requester: &str, recipients: &[String], org_id: Option<&str>) -> Value {
    json!({
        "kind": "control_request",
        "computer_id": handoff.computer_id,
        "handoff_id": handoff.id,
        "requester_name": requester,
        "computer_name": computer_name,
        "reason": handoff.reason,
        "duration_secs": handoff.duration_secs,
        "recipients": recipients,
        "org_id": org_id,
    })
}

fn load_computer(conn: &Connection, id: &str) -> rusqlite::Result<Option<crate::computer_routes::ComputerResponse>> {
    conn.query_row(
        "SELECT c.id, c.kind, c.provider, c.status, c.owner_type, c.owner_id, c.bot_id, c.session_id, c.name, c.os,
                c.cpu_cores, c.memory_mb, c.disk_mb, c.region, c.host, c.native_id, c.template_id, c.billing_source,
                c.created_at, c.updated_at, c.idle_timeout_secs, c.last_activity_at, c.group_id, c.role
         FROM computers c WHERE c.id = ?1",
        params![id],
        crate::computer_routes::computer_from_row,
    )
    .optional()
}

fn announce_blocking(db: &crate::db::DbHandle, data_dir: &std::path::Path, handoff: &crate::computer_control_lease::Handoff) -> rusqlite::Result<()> {
    use crate::computer_control_lease::HolderKind;
    let conn = db.connect()?;
    let Some(computer) = load_computer(&conn, &handoff.computer_id)? else { return Ok(()) };
    let requester = requester_name(&conn, &handoff.from)?;
    crate::computer_history::record_control(data_dir, &handoff.computer_id, crate::computer_history::ControlEvent::Asked, &requester, handoff.reason.as_deref());
    let mut recipients = crate::computer_routes::control_answerers(&conn, &computer)?;
    recipients.retain(|r| !(handoff.from.kind == HolderKind::User && *r == handoff.from.id));
    recipients.truncate(MAX_PUSH_RECIPIENTS);
    if recipients.is_empty() {
        return Ok(());
    }
    let org = (computer.owner_type == "org").then_some(computer.owner_id.as_str());
    crate::computer_block::push_from_runtime(control_push_data(handoff, &computer.name, &requester, &recipients, org));
    Ok(())
}

/// A new control ask: write `asked` to the computer's history and alert the
/// people who answer it (owner, org admins, place admins) on every device,
/// in the background. Runs once per hand-off.
pub fn announce_control_ask(db: crate::db::DbHandle, data_dir: std::path::PathBuf, handoff: crate::computer_control_lease::Handoff) {
    if !handoff.is_consent() {
        return;
    }
    {
        let at = now();
        let mut seen = ANNOUNCED.lock().unwrap_or_else(|p| p.into_inner());
        seen.retain(|_, t| at - *t < crate::computer_control_lease::HANDOFF_TTL_SECS);
        if seen.insert(handoff.id.clone(), at).is_some() {
            return;
        }
    }
    let work = move || {
        if let Err(e) = announce_blocking(&db, &data_dir, &handoff) {
            tracing::warn!(error = %e, "control ask could not be announced");
        }
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn_blocking(work);
        }
        Err(_) => work(),
    }
}

// ================================================================== A4
//
// Wake-on-LAN (Control plan D8). No company computer sends anything: the
// packet goes out from an online computer on the sleeping one's network, as
// the typed host action `wol.send {mac}` (host-probe actions engine), through
// cloud-api's host action relay (`POST /api/v1/computers/:id/approvals`, then
// `POST /api/v1/computers/:id/host/actions`) with the caller's own bearer,
// the same as the Computers console. A cloud computer keeps its start path.
//
// The host rule ([`pick_wake_host`]): online, not the target, in the same
// place, able to run host actions (this device, or a paired machine), and on
// the same subnet behind the same public IP. LAN facts come from heartbeats
// (`computers.lan_mac`, `lan_subnet`, `lan_public_ip`, A1).

pub const AUDIT_WAKE: &str = "control_wake";
pub const AUDIT_WAKE_TARGET: &str = "control_wake_target";
/// The host-probe action that sends the magic packet.
pub const WOL_ACTION: &str = "wol.send";
/// cloud-api's console routes for one computer (`routes/computers_host.rs`).
pub const CLOUD_COMPUTERS_PATH: &str = "/api/v1/computers";
const MAX_WAKE_TARGETS_PER_PLACE: i64 = 500;

/// One computer's LAN facts, as the host rule reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanRow {
    pub id: String,
    pub name: String,
    /// The place: its group id, or `owner:<type>:<id>` for computers in no place.
    pub place: String,
    pub online: bool,
    pub mac: Option<String>,
    pub subnet: Option<String>,
    pub public_ip: Option<String>,
    /// The id cloud-api's host relay knows it by; `None` = it can't run host actions.
    pub console_id: Option<String>,
    /// A wake target with no agent: its network is unknown, so any one
    /// network of the place will do.
    pub agentless: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickError {
    /// The target never reported its MAC (or, for a computer, its network).
    NoLan,
    /// `via_host_id` is not a computer of that place.
    ViaNotFound,
    /// `via_host_id` breaks the rule: `same_computer`, `offline`,
    /// `other_place`, `no_relay` or `other_network`.
    ViaMismatch(&'static str),
    /// Nothing online on that network.
    NoHost,
    /// A target with no agent in a place with computers on more than one
    /// network: the caller picks one of these host ids.
    ChooseHost(Vec<String>),
}

fn has(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|s| !s.trim().is_empty())
}

fn same_network(target: &LanRow, host: &LanRow) -> bool {
    if !has(&host.subnet) || !has(&host.public_ip) {
        return false;
    }
    target.agentless || (host.subnet == target.subnet && host.public_ip == target.public_ip)
}

/// Why `host` can't send `target`'s wake, or `None` when it can.
fn host_problem(target: &LanRow, host: &LanRow) -> Option<&'static str> {
    if host.id == target.id {
        Some("same_computer")
    } else if !host.online {
        Some("offline")
    } else if host.place != target.place {
        Some("other_place")
    } else if host.console_id.is_none() {
        Some("no_relay")
    } else if !same_network(target, host) {
        Some("other_network")
    } else {
        None
    }
}

/// The computer that sends `target`'s magic packet (see the A4 notes above).
/// `candidates` are tried in order (the caller puts this device first, then
/// the most recently seen). `via` must meet the same rule.
pub fn pick_wake_host<'a>(target: &LanRow, candidates: &'a [LanRow], via: Option<&str>) -> Result<&'a LanRow, PickError> {
    if !has(&target.mac) || (!target.agentless && (!has(&target.subnet) || !has(&target.public_ip))) {
        return Err(PickError::NoLan);
    }
    if let Some(via) = via.map(str::trim).filter(|v| !v.is_empty()) {
        let host = candidates.iter().find(|c| c.id == via).ok_or(PickError::ViaNotFound)?;
        return match host_problem(target, host) {
            None => Ok(host),
            Some(why) => Err(PickError::ViaMismatch(why)),
        };
    }
    let fit: Vec<&LanRow> = candidates.iter().filter(|c| host_problem(target, c).is_none()).collect();
    if target.agentless {
        let networks: HashSet<(Option<&str>, Option<&str>)> =
            fit.iter().map(|h| (h.subnet.as_deref(), h.public_ip.as_deref())).collect();
        if networks.len() > 1 {
            return Err(PickError::ChooseHost(fit.iter().map(|h| h.id.clone()).collect()));
        }
    }
    fit.first().copied().ok_or(PickError::NoHost)
}

fn pick_fail(e: PickError, candidates: &[LanRow]) -> Fail {
    match e {
        PickError::NoLan => fail(
            StatusCode::CONFLICT,
            "no_lan_facts",
            "This computer hasn't reported its network yet. Turn it on once with Allternit running, then it can be woken.",
        ),
        PickError::ViaNotFound => fail(StatusCode::NOT_FOUND, "via_host_not_found", "That computer isn't in this place."),
        PickError::ViaMismatch(why) => {
            let message = match why {
                "same_computer" => "A computer can't wake itself. Pick another computer on its network.",
                "offline" => "That computer is offline, so it can't send the wake.",
                "other_place" => "That computer is in another place.",
                "no_relay" => "That computer can't send a wake. Pick one of your paired computers.",
                _ => "That computer is on another network.",
            };
            (StatusCode::CONFLICT, json!({ "error": "via_host_unsuitable", "reason": why, "message": message }))
        }
        PickError::NoHost => fail(
            StatusCode::CONFLICT,
            "no_wake_host",
            "No computer on that network is online to send the wake. Turn on another computer there with Allternit running.",
        ),
        PickError::ChooseHost(ids) => {
            let hosts: Vec<Value> = ids
                .iter()
                .filter_map(|id| candidates.iter().find(|c| &c.id == id))
                .map(|h| json!({ "id": h.id, "name": h.name, "subnet": h.subnet }))
                .collect();
            (
                StatusCode::CONFLICT,
                json!({ "error": "choose_host", "message": "This place has computers on more than one network. Pick the one on the same network as the device.", "hosts": hosts }),
            )
        }
    }
}

/// The place key of a computer: its group, or its owner when it is in none.
fn place_key(group_id: Option<&str>, owner_type: &str, owner_id: &str) -> String {
    match group_id.filter(|g| !g.is_empty()) {
        Some(g) => g.to_string(),
        None => format!("owner:{owner_type}:{owner_id}"),
    }
}

/// The id cloud-api's host relay knows a computer by: this runtime's own
/// device id for this device, the paired id for a paired machine.
fn console_id(kind: &str, provider: &str, native_id: Option<String>) -> Option<String> {
    if kind == "local" && provider == crate::computer_routes::THIS_DEVICE_PROVIDER {
        let secret = crate::relay_auth::process_secret();
        return crate::relay_auth::RelaySecret::runtime_id(secret.as_ref()).filter(|r| !r.is_empty());
    }
    if provider == crate::mesh_bridge::FABRIC_PROVIDER {
        return native_id.filter(|n| !n.is_empty());
    }
    None
}

const LAN_COLUMNS: &str = "id, name, kind, provider, status, owner_type, owner_id, group_id, native_id, lan_mac, lan_subnet, lan_public_ip";

fn lan_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LanRow> {
    let kind: String = r.get(2)?;
    let provider: String = r.get(3)?;
    let status: String = r.get(4)?;
    let owner_type: String = r.get(5)?;
    let owner_id: String = r.get(6)?;
    let group_id: Option<String> = r.get(7)?;
    Ok(LanRow {
        id: r.get(0)?,
        name: r.get(1)?,
        place: place_key(group_id.as_deref(), &owner_type, &owner_id),
        online: status == "running",
        console_id: console_id(&kind, &provider, r.get(8)?),
        mac: r.get(9)?,
        subnet: r.get(10)?,
        public_ip: r.get(11)?,
        agentless: false,
    })
}

/// Every computer that could send a wake in `place`: this device first, then
/// the most recently seen.
fn wake_candidates(conn: &Connection, place: &str) -> rusqlite::Result<Vec<LanRow>> {
    let sql = format!(
        "SELECT {LAN_COLUMNS} FROM computers
         WHERE status != 'deleted' AND IFNULL(role, 'user') = 'user' AND lan_subnet IS NOT NULL
         ORDER BY (kind = 'local' AND provider = ?1) DESC, COALESCE(last_activity_at, updated_at) DESC, id"
    );
    let rows = rows_of(conn, &sql, params![crate::computer_routes::THIS_DEVICE_PROVIDER], lan_row)?;
    Ok(rows.into_iter().filter(|r| r.place == place).collect())
}

/// `aa:bb:cc:dd:ee:ff`, or `None` for anything that is not a card's address.
fn clean_mac(raw: &str) -> Option<String> {
    host_probe::lan::parse_mac(raw).map(|m| host_probe::lan::format_mac(&m))
}

/// Send `wol.send {mac}` through `host` with the caller's credential: an
/// approval from cloud-api, then the action through its host relay. The
/// node's answer (`changeId`, `note`) on success.
async fn send_wake(headers: &HeaderMap, user_id: &str, host_console_id: &str, mac: &str) -> Result<Value, Fail> {
    if !host_console_id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return Err(fail(StatusCode::CONFLICT, "via_host_unsuitable", "That computer can't send a wake."));
    }
    let credentials = pairing_credentials(headers, user_id);
    if credentials.is_empty() {
        return Err(fail(StatusCode::SERVICE_UNAVAILABLE, "not_signed_in", "Sign in to Allternit to wake a computer."));
    }
    let base = format!("{}{CLOUD_COMPUTERS_PATH}/{host_console_id}", crate::phone_sync::cloud_base());
    let unreachable = || fail(StatusCode::BAD_GATEWAY, "cloud_unreachable", "Allternit couldn't send the wake right now. Try again.");
    let mut last = unreachable();
    for auth in credentials {
        let post = |path: &str, body: Value| {
            crate::net_client::client()
                .post(format!("{base}{path}"))
                .header("authorization", auth.clone())
                .header("content-type", "application/json")
                .body(body.to_string())
                .timeout(std::time::Duration::from_secs(20))
                .send()
        };
        let Ok(res) = post("/approvals", json!({ "type": WOL_ACTION, "target": mac })).await else {
            last = unreachable();
            continue;
        };
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::NOT_FOUND {
            // A local session token cloud-api doesn't know, or a computer it
            // doesn't show this credential: try the next one.
            last = fail(StatusCode::CONFLICT, "via_host_unsuitable", "Allternit couldn't reach that computer for you.");
            continue;
        }
        let answer: Value = res.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(host_answer_fail(status.as_u16(), &answer));
        }
        let Some(approval) = answer.get("approvalId").and_then(Value::as_str).map(str::to_string) else {
            return Err(fail(StatusCode::BAD_GATEWAY, "cloud_bad_answer", "Allternit couldn't send the wake right now. Try again."));
        };
        let Ok(res) = post("/host/actions", json!({ "type": WOL_ACTION, "target": mac, "approval_id": approval })).await else {
            return Err(unreachable());
        };
        let status = res.status();
        let answer: Value = res.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(answer);
        }
        return Err(host_answer_fail(status.as_u16(), &answer));
    }
    Err(last)
}

/// A failed approval or relay answer, in the wake route's words.
fn host_answer_fail(status: u16, answer: &Value) -> Fail {
    let code = answer.get("error").and_then(Value::as_str).unwrap_or_default();
    match (status, code) {
        (409, _) | (503, _) | (_, "asleep") | (_, "offline") => fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "host_offline",
            "The computer that would send the wake isn't connected right now. Try again, or pick another one.",
        ),
        _ => {
            let detail = answer.get("message").and_then(Value::as_str).unwrap_or("The wake couldn't be sent.");
            (StatusCode::BAD_GATEWAY, json!({ "error": "wake_failed", "message": detail, "host_error": code }))
        }
    }
}

#[derive(Debug, Deserialize, Default)]
struct WakeBody {
    #[serde(default, alias = "viaHostId")]
    via_host_id: Option<String>,
}

/// The body is optional; `{}` and no body both mean "pick the host".
fn wake_body(raw: &[u8]) -> Result<WakeBody, Fail> {
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Ok(WakeBody::default());
    }
    serde_json::from_slice(raw).map_err(|_| bad("invalid_body", "The body is {\"via_host_id\"?: string}."))
}

fn caller_label(user: &AuthUser) -> String {
    user.name.clone().or_else(|| user.email.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Someone".to_string())
}

/// Picked in the blocking step, sent after it.
struct WakePlan {
    host_id: String,
    host_name: String,
    host_console_id: String,
    mac: String,
}

fn plan_from(target: &LanRow, candidates: &[LanRow], via: Option<&str>) -> Result<WakePlan, Fail> {
    let host = pick_wake_host(target, candidates, via).map_err(|e| pick_fail(e, candidates))?;
    let mac = target.mac.as_deref().and_then(clean_mac).ok_or_else(|| pick_fail(PickError::NoLan, candidates))?;
    Ok(WakePlan {
        host_id: host.id.clone(),
        host_name: host.name.clone(),
        host_console_id: host.console_id.clone().unwrap_or_default(),
        mac,
    })
}

async fn blocking<T: Send + 'static>(state: &Arc<AppState>, f: impl FnOnce(&Connection) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(dbf)?;
        f(&conn)
    })
    .await
    .unwrap_or_else(|_| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Something went wrong.")))
}

fn respond(result: Result<Value, Fail>, ok: StatusCode) -> Response {
    match result {
        Ok(body) => (ok, Json(body)).into_response(),
        Err((status, body)) => (status, Json(body)).into_response(),
    }
}

/// `POST /computers/:id/wake {via_host_id?}`: Wake-on-LAN through a computer
/// on the sleeping one's network. Needs Full on Computers for its place. A
/// cloud computer is started instead (its existing start path, unchanged).
async fn wake_computer_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    use crate::computer_routes::ComputerKind;
    let body = match wake_body(&body) {
        Ok(b) => b,
        Err(f) => return respond(Err(f), StatusCode::ACCEPTED),
    };
    let computer = match crate::computer_routes::fetch_computer(&state, &user, &id).await {
        Ok(Some(c)) => c,
        Ok(None) => return (StatusCode::NOT_FOUND, Json(json!({ "error": "computer not found" }))).into_response(),
        Err(resp) => return resp,
    };
    let this_device = crate::computer_routes::is_this_device(&computer);
    if computer.kind == ComputerKind::CloudDesktop || (computer.kind == ComputerKind::Local && !this_device) {
        return crate::computer_routes::start_computer(State(state), Extension(user), Path(id)).await.into_response();
    }
    if this_device {
        return respond(Err(fail(StatusCode::CONFLICT, "already_on", "This computer is on: it answered this request.")), StatusCode::ACCEPTED);
    }
    let (user_id, target_id, via) = (user.user_id.clone(), id.clone(), body.via_host_id.clone());
    let plan = blocking(&state, move |conn| {
        if rights::resolve(conn, &user_id, Item::Computer(&target_id), Kind::Computers, Action::Manage, now()).map_err(dbf)? != Verdict::Allow {
            return Err(forbidden("Waking a computer needs Full on Computers for its place."));
        }
        let sql = format!("SELECT {LAN_COLUMNS} FROM computers WHERE id = ?1 AND status != 'deleted'");
        let target = conn
            .query_row(&sql, params![target_id], lan_row)
            .optional()
            .map_err(dbf)?
            .ok_or_else(|| fail(StatusCode::NOT_FOUND, "computer_not_found", "computer not found"))?;
        let candidates = wake_candidates(conn, &target.place).map_err(dbf)?;
        plan_from(&target, &candidates, via.as_deref())
    })
    .await;
    let plan = match plan {
        Ok(p) => p,
        Err(f) => return respond(Err(f), StatusCode::ACCEPTED),
    };
    let sent = send_wake(&headers, &user.user_id, &plan.host_console_id, &plan.mac).await;
    let ok = sent.is_ok();
    crate::computer_audit::log_computer_access(
        &state.db,
        &id,
        &user.user_id,
        AUDIT_WAKE,
        &json!({ "via_host_id": plan.host_id, "mac": plan.mac, "sent": ok }).to_string(),
    );
    if ok {
        crate::computer_history::record_control(
            &state.data_dir,
            &id,
            crate::computer_history::ControlEvent::Woke,
            &caller_label(&user),
            Some(&format!("through {}", plan.host_name)),
        );
    }
    respond(sent.map(|node| json!({ "sent": true, "via_host_id": plan.host_id, "change_id": node.get("changeId") })), StatusCode::ACCEPTED)
}

// ------------------------------------------------------------------ wake targets

#[derive(Debug, Deserialize, Default)]
struct WakeTargetQuery {
    #[serde(default)]
    org: Option<String>,
    #[serde(default)]
    place: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WakeTargetInput {
    #[serde(default)]
    place_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    mac: Option<String>,
}

fn wake_target_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "place_id": r.get::<_, String>(1)?,
        "name": r.get::<_, String>(2)?,
        "mac": r.get::<_, String>(3)?,
        "added_by": r.get::<_, String>(4)?,
    }))
}

/// A wake target and its place, when the viewer can see the place.
fn visible_wake_target(conn: &Connection, v: &Viewer, id: &str) -> Result<(Value, Owner), Fail> {
    let target = conn
        .query_row("SELECT id, place_id, name, mac, added_by FROM computer_wake_targets WHERE id = ?1", params![id], wake_target_json)
        .optional()
        .map_err(dbf)?
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "wake_target_not_found", "That device isn't in Control."))?;
    let place = target["place_id"].as_str().unwrap_or_default().to_string();
    let (owner, _) = visible_place(conn, v, &place)
        .map_err(|_| fail(StatusCode::NOT_FOUND, "wake_target_not_found", "That device isn't in Control."))?;
    Ok((target, owner))
}

async fn list_wake_targets_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<WakeTargetQuery>) -> Response {
    run(state, user, move |conn, v| {
        let owner = match q.place.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(place) => visible_place(conn, v, place)?.0,
            None => scope(conn, v, q.org.as_deref())?,
        };
        let place = q.place.clone().filter(|p| !p.trim().is_empty());
        let targets = rows_of(
            conn,
            "SELECT t.id, t.place_id, t.name, t.mac, t.added_by FROM computer_wake_targets t
             JOIN computer_groups g ON g.id = t.place_id
             WHERE g.owner_type = ?1 AND g.owner_id = ?2 AND (?3 IS NULL OR t.place_id = ?3)
             ORDER BY t.name, t.id",
            params![owner.owner_type(), owner.owner_id(), place],
            wake_target_json,
        )
        .map_err(dbf)?;
        done(json!({ "targets": targets }))
    })
    .await
}

async fn create_wake_target_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Json(body): Json<WakeTargetInput>) -> Response {
    run(state, user, move |conn, v| {
        let place_id = body.place_id.as_deref().map(str::trim).filter(|p| !p.is_empty()).ok_or_else(|| bad("invalid_place", "Pick the place the device is in."))?;
        let (owner, _) = visible_place(conn, v, place_id)?;
        if !may_manage(conn, v, &owner, Kind::Computers, Some(place_id))? {
            return Err(forbidden("Adding a device to wake needs Full on Computers for the place."));
        }
        let name = body.name.as_deref().map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= 80).ok_or_else(|| bad("invalid_name", "A device needs a name of 1 to 80 characters."))?;
        let mac = body.mac.as_deref().and_then(clean_mac).ok_or_else(|| bad("invalid_mac", "That isn't a network card address. It looks like aa:bb:cc:dd:ee:ff."))?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM computer_wake_targets WHERE place_id = ?1", params![place_id], |r| r.get(0))
            .map_err(dbf)?;
        if count >= MAX_WAKE_TARGETS_PER_PLACE {
            return Err(fail(StatusCode::CONFLICT, "too_many_wake_targets", "This place has as many devices to wake as it can hold."));
        }
        let id = format!("wt_{}", uuid::Uuid::new_v4().simple());
        conn.execute(
            "INSERT INTO computer_wake_targets (id, place_id, name, mac, added_by) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, place_id, name, mac, v.user_id],
        )
        .map_err(dbf)?;
        let target = json!({ "id": id, "place_id": place_id, "name": name, "mac": mac, "added_by": v.user_id });
        Ok(Done { audit: vec![Audit::new("", AUDIT_WAKE_TARGET, json!({ "action": "added", "target": target }))], body: target })
    })
    .await
}

async fn delete_wake_target_route(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Path(id): Path<String>) -> Response {
    run(state, user, move |conn, v| {
        let (target, owner) = visible_wake_target(conn, v, &id)?;
        let place = target["place_id"].as_str().unwrap_or_default().to_string();
        if !may_manage(conn, v, &owner, Kind::Computers, Some(&place))? {
            return Err(forbidden("Removing a device needs Full on Computers for the place."));
        }
        conn.execute("DELETE FROM computer_wake_targets WHERE id = ?1", params![id]).map_err(dbf)?;
        Ok(Done { audit: vec![Audit::new("", AUDIT_WAKE_TARGET, json!({ "action": "removed", "target": target }))], body: json!({ "ok": true }) })
    })
    .await
}

/// `POST /control/wake-targets/:id/wake {via_host_id?}`: wake a device with
/// no agent through a computer in its place. Its network is unknown, so when
/// the place has computers on more than one network the answer is 409
/// `choose_host` with the hosts to pick from.
async fn wake_target_route(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let body = match wake_body(&body) {
        Ok(b) => b,
        Err(f) => return respond(Err(f), StatusCode::ACCEPTED),
    };
    let caller = user.clone();
    let plan = blocking(&state, move |conn| {
        let viewer = resolve_viewer(conn, &caller).map_err(dbf)?;
        let (target, owner) = visible_wake_target(conn, &viewer, &id)?;
        let place = target["place_id"].as_str().unwrap_or_default().to_string();
        if !may_manage(conn, &viewer, &owner, Kind::Computers, Some(&place))? {
            return Err(forbidden("Waking a device needs Full on Computers for its place."));
        }
        let row = LanRow {
            id: id.clone(),
            name: target["name"].as_str().unwrap_or_default().to_string(),
            place: place.clone(),
            online: false,
            mac: target["mac"].as_str().map(str::to_string),
            subnet: None,
            public_ip: None,
            console_id: None,
            agentless: true,
        };
        let candidates = wake_candidates(conn, &place).map_err(dbf)?;
        Ok((plan_from(&row, &candidates, body.via_host_id.as_deref())?, row.name, id))
    })
    .await;
    let (plan, name, target_id) = match plan {
        Ok(p) => p,
        Err(f) => return respond(Err(f), StatusCode::ACCEPTED),
    };
    let sent = send_wake(&headers, &user.user_id, &plan.host_console_id, &plan.mac).await;
    crate::computer_audit::log_computer_access(
        &state.db,
        "",
        &user.user_id,
        AUDIT_WAKE,
        &json!({ "wake_target_id": target_id, "name": name, "via_host_id": plan.host_id, "mac": plan.mac, "sent": sent.is_ok() }).to_string(),
    );
    respond(sent.map(|node| json!({ "sent": true, "via_host_id": plan.host_id, "change_id": node.get("changeId") })), StatusCode::ACCEPTED)
}


#[cfg(test)]
mod a3_tests {
    use super::*;

    const NOW: i64 = 1_765_000_000; // a moment inside some slot

    fn slot(back: i64) -> i64 {
        NOW - NOW.rem_euclid(HEALTH_SLOT_SECS) - back * HEALTH_SLOT_SECS
    }

    #[test]
    fn health_series_is_48_slots_newest_last_with_gaps_as_null() {
        let samples = [
            // Current slot: two samples, 3 of 4 up then 4 of 4 up -> 7/8.
            (slot(0), 3, 4),
            (slot(0), 4, 4),
            // One hour ago: nothing up.
            (slot(2), 0, 2),
            // The oldest slot shown.
            (slot(47), 1, 1),
            // Too old, in the future, or not on a slot boundary: ignored.
            (slot(48), 5, 5),
            (slot(-1), 5, 5),
            (slot(1) + 7, 1, 1),
        ];
        let series = health_series(&samples, NOW);
        assert_eq!(series.len(), HEALTH_SLOTS);
        assert_eq!(series[47], Some(0.875));
        assert_eq!(series[45], Some(0.0));
        assert_eq!(series[0], Some(1.0));
        assert_eq!(series[46], None, "no sample = unknown, never a made-up 100%");
        assert_eq!(series.iter().filter(|s| s.is_some()).count(), 3);
    }

    fn alert(computer: &str, rule: &str, state: &str, at: &str) -> CloudAlert {
        CloudAlert { computer_id: computer.into(), computer_name: format!("{computer}-name"), rule: rule.into(), state: state.into(), message: "m".into(), at: at.into() }
    }

    fn down(id: &str) -> SeenComputer {
        SeenComputer { id: id.into(), name: format!("{id}-name"), kind: "local".into(), status: "error".into(), group_id: None, last_seen: Some("2026-12-16T09:00:00+00:00".into()) }
    }

    #[test]
    fn needs_attention_merges_requests_first_newest_alert_wins_and_offline_once() {
        let requests = vec![json!({ "kind": "control", "id": "handoff_1", "requester_name": "Sam", "computer_name": "Studio Mac", "reason": "fix printer", "asked_at": "2026-12-16T10:00:00+00:00" })];
        let alerts = vec![
            // Resolved after it fired: the newest event wins, so it drops out.
            alert("c1", "cpu", "fired", "2026-12-16T08:00:00Z"),
            alert("c1", "cpu", "resolved", "2026-12-16T09:00:00Z"),
            // Still firing.
            alert("c2", "offline", "fired", "2026-12-16T09:30:00Z"),
        ];
        let subs = vec![SubIssue { login_id: "l1".into(), provider: Some("Claude".into()), health: "auth_required".into(), updated_at: "2026-12-16T07:00:00Z".into() }];
        let items = merge_attention(&requests, &alerts, &[down("c2"), down("c3")], &subs);
        let kinds: Vec<(&str, &str)> = items.iter().map(|i| (i["kind"].as_str().unwrap(), i["ref"].as_str().unwrap())).collect();
        assert_eq!(
            kinds,
            vec![("control_request", "handoff_1"), ("alert", "c2"), ("offline", "c3"), ("subscription", "l1")],
            "c1's cpu alert resolved; c2 is listed once, as its alert",
        );
        assert_eq!(items[0]["title"], "Sam asks to control Studio Mac");
        assert_eq!(items[0]["action"], "review");
        assert_eq!(items[2]["action"], "wake");
        assert_eq!(items[3]["action"], "sign_in");
        for item in &items {
            for key in ["kind", "ref", "title", "detail", "action"] {
                assert!(item[key].is_string(), "{key} missing in {item}");
            }
        }
    }
}

#[cfg(test)]
mod a4_tests {
    use super::*;

    fn host(id: &str, place: &str, online: bool, subnet: &str, public_ip: &str) -> LanRow {
        LanRow {
            id: id.into(),
            name: id.into(),
            place: place.into(),
            online,
            mac: Some(format!("02:00:00:00:00:{:02x}", id.len())),
            subnet: Some(subnet.into()),
            public_ip: Some(public_ip.into()),
            console_id: Some(format!("pc_{id}")),
            agentless: false,
        }
    }

    /// The Wake-on-LAN host rule (Control plan D8): online, not the target,
    /// same place, same subnet and same public IP, able to run host actions;
    /// `via_host_id` must meet the same rule.
    #[test]
    fn wake_host_is_online_in_the_same_place_subnet_and_public_ip() {
        let target = LanRow { online: false, ..host("nas", "home", false, "192.168.1.0/24", "203.0.113.7") };
        let candidates = vec![
            target.clone(),
            host("asleep", "home", false, "192.168.1.0/24", "203.0.113.7"),
            host("office", "office", true, "192.168.1.0/24", "203.0.113.7"),
            host("neighbour", "home", true, "192.168.1.0/24", "198.51.100.4"),
            host("guest-wifi", "home", true, "10.0.0.0/24", "203.0.113.7"),
            LanRow { console_id: None, ..host("cloud", "home", true, "192.168.1.0/24", "203.0.113.7") },
            host("mac", "home", true, "192.168.1.0/24", "203.0.113.7"),
            host("linux", "home", true, "192.168.1.0/24", "203.0.113.7"),
        ];
        // The first that fits, in the caller's order.
        assert_eq!(pick_wake_host(&target, &candidates, None).unwrap().id, "mac");
        assert_eq!(pick_wake_host(&target, &candidates, Some("linux")).unwrap().id, "linux");
        for (via, why) in [
            ("nas", "same_computer"),
            ("asleep", "offline"),
            ("office", "other_place"),
            ("cloud", "no_relay"),
            ("neighbour", "other_network"),
            ("guest-wifi", "other_network"),
        ] {
            assert_eq!(pick_wake_host(&target, &candidates, Some(via)), Err(PickError::ViaMismatch(why)), "{via}");
        }
        assert_eq!(pick_wake_host(&target, &candidates, Some("nobody")), Err(PickError::ViaNotFound));
        assert_eq!(pick_wake_host(&target, &candidates[..6], None), Err(PickError::NoHost));
        // A computer that never reported its network can't be matched.
        let unknown = LanRow { public_ip: None, ..target.clone() };
        assert_eq!(pick_wake_host(&unknown, &candidates, None), Err(PickError::NoLan));
        let no_mac = LanRow { mac: None, ..target.clone() };
        assert_eq!(pick_wake_host(&no_mac, &candidates, None), Err(PickError::NoLan));

        // A device with no agent: any one network of its place; two networks = pick one.
        let printer = LanRow { subnet: None, public_ip: None, agentless: true, ..host("printer", "home", false, "", "") };
        assert_eq!(
            pick_wake_host(&printer, &candidates, None),
            Err(PickError::ChooseHost(vec!["neighbour".into(), "guest-wifi".into(), "mac".into(), "linux".into()]))
        );
        assert_eq!(pick_wake_host(&printer, &candidates, Some("guest-wifi")).unwrap().id, "guest-wifi");
        let one_network = [candidates[6].clone(), candidates[7].clone()];
        assert_eq!(pick_wake_host(&printer, &one_network, None).unwrap().id, "mac");
    }
}

#[cfg(test)]
mod sent_request_tests {
    use super::*;

    #[test]
    fn sent_requests_only_show_the_callers_personal_asks() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("
            CREATE TABLE computers(id, name, group_id);
            CREATE TABLE computer_groups(id, name);
            CREATE TABLE computer_control_grants(handoff_id, id, ends_at, revoked_at, granted_by);
            CREATE TABLE computer_control_handoffs(
                id, from_kind, from_id, direction, computer_id DEFAULT 'pc',
                status DEFAULT 'pending', reason, duration_secs DEFAULT 60, scopes,
                created_at DEFAULT '2026-01-01T00:00:00Z', expires_at DEFAULT '2027-01-01T00:00:00Z', resolved_at
            );
            INSERT INTO computer_control_handoffs(id,from_kind,from_id,direction) VALUES
                ('first','user','alice','request'), ('second','user','bob','request'),
                ('org','org','alice','request'), ('offer','user','alice','offer');
        ").unwrap();
        for (id, expected) in [("alice", "first"), ("bob", "second")] {
            let viewer = Viewer { user_id: id.into(), org_id: None, is_admin: true, name: None, avatar: None };
            let rows = sent_requests(&db, &viewer, 0).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["id"], expected);
            assert_eq!(rows[0]["direction"], "sent");
        }
    }
}
