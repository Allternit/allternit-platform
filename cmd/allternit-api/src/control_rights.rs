//! Control rights (Control plan section 3, step A2).
//!
//! [`resolve`] answers `Allow`, `Ask` or `Deny` for one person, one item
//! (a computer, another placed item, or a place), one kind and one action:
//!
//! 1. The owner always gets Allow. For a computer, "owner" is whoever
//!    answers its control asks (`computer_routes::is_control_answerer`): the
//!    owner of a personal computer, and for an org computer the org's owners
//!    and admins plus its place admins (Full on Computers for the place).
//! 2. Device rights override place rights, and place rights override the
//!    all-places rights (`place_id` NULL). At each level a person's own
//!    rights (`control_person_rights`) override their roles' rights, and
//!    among roles the highest level wins.
//! 3. A schedule outside its window downgrades that right to View.
//! 4. For control, anyone who is not the owner gets Ask unless a live grant
//!    covers the action's scope (`computer_control_lease::live_grant`).
//!
//! Who holds a role: members of the Allternit groups (`rbac_groups`) the
//! role is in. Org owners and admins hold Full everywhere. A member with no
//! rights row sees what the computer list already shows them (View).
//!
//! The decision itself ([`pick`], [`combine`], [`windowed`], [`decide`]) is
//! pure, so the resolution table is tested without a database.

use std::collections::BTreeMap;

use chrono::{Datelike, Timelike};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::computer_control_lease::{self as lease, ControlScope, Holder, HolderKind};

/// What a right is about (contract `ControlRightKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Computers,
    Bots,
    AgentRuns,
    People,
    Subs,
    Phones,
    Tools,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Computers => "computers",
            Kind::Bots => "bots",
            Kind::AgentRuns => "agent_runs",
            Kind::People => "people",
            Kind::Subs => "subs",
            Kind::Phones => "phones",
            Kind::Tools => "tools",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "computers" => Some(Kind::Computers),
            "bots" => Some(Kind::Bots),
            "agent_runs" => Some(Kind::AgentRuns),
            "people" => Some(Kind::People),
            "subs" => Some(Kind::Subs),
            "phones" => Some(Kind::Phones),
            "tools" => Some(Kind::Tools),
            _ => None,
        }
    }

    /// The right kind that covers a placed item (contract `ControlItemKind`).
    pub fn for_item(item_kind: &str) -> Option<Self> {
        match item_kind {
            "computer" => Some(Kind::Computers),
            "bot" => Some(Kind::Bots),
            "agent_run" => Some(Kind::AgentRuns),
            "person" => Some(Kind::People),
            "sub" => Some(Kind::Subs),
            "phone" => Some(Kind::Phones),
            "tool" => Some(Kind::Tools),
            _ => None,
        }
    }
}

/// The item kinds a place holds (contract `ControlItemKind`).
pub const ITEM_KINDS: [&str; 7] = ["computer", "bot", "agent_run", "person", "sub", "phone", "tool"];

/// A right's level. Ordered View < Custom < Full, so the highest wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    View,
    Custom,
    Full,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::View => "view",
            Level::Custom => "custom",
            Level::Full => "full",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "view" => Some(Level::View),
            "custom" => Some(Level::Custom),
            "full" => Some(Level::Full),
            _ => None,
        }
    }
}

/// Custom toggle that allows changing an item (Manage).
pub const TOGGLE_MANAGE: &str = "manage";
/// Custom toggle for asking to take control ("Take control (asks the owner
/// first)"). Off means the person may not even ask.
pub const TOGGLE_TAKE_CONTROL: &str = "take_control";

/// One right: a level plus, for Custom, its toggles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Right {
    pub level: Level,
    pub custom: BTreeMap<String, bool>,
}

impl Right {
    pub fn of(level: Level) -> Self {
        Right { level, custom: BTreeMap::new() }
    }

    fn toggle(&self, key: &str) -> Option<bool> {
        self.custom.get(key).copied()
    }
}

/// What the caller wants to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// See the item.
    View,
    /// Change it (rename, move, settings, rights).
    Manage,
    /// Drive a computer: mouse and keyboard, shell or files.
    Control(ControlScope),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allow,
    Ask,
    Deny,
}

/// When a role's (or a person's) rights apply. Minutes from local midnight
/// in `tz`; `end_min` below `start_min` is an overnight window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub days: Vec<u8>,
    pub start_min: i64,
    pub end_min: i64,
    pub tz: String,
}

impl Schedule {
    /// Problems with a schedule from a client, in plain words.
    pub fn check(&self) -> Result<(), String> {
        if self.days.iter().any(|d| *d > 6) {
            return Err("schedule days are 0 (Sunday) to 6".into());
        }
        if !(0..=1440).contains(&self.start_min) || !(0..=1440).contains(&self.end_min) {
            return Err("start_min and end_min are minutes from midnight, 0 to 1440".into());
        }
        if self.tz.parse::<chrono_tz::Tz>().is_err() {
            return Err(format!("unknown time zone `{}`", self.tz));
        }
        Ok(())
    }

    /// Whether `now` (unix seconds) falls inside the window. An unknown
    /// time zone reads as UTC.
    pub fn contains(&self, now: i64) -> bool {
        let Some(utc) = chrono::DateTime::<chrono::Utc>::from_timestamp(now, 0) else {
            return true;
        };
        let tz: chrono_tz::Tz = self.tz.parse().unwrap_or(chrono_tz::UTC);
        let local = utc.with_timezone(&tz);
        let minute = (local.hour() * 60 + local.minute()) as i64;
        in_window(&self.days, self.start_min, self.end_min, local.weekday().num_days_from_sunday() as u8, minute)
    }
}

/// The window test on local facts (pure, for the table test).
pub fn in_window(days: &[u8], start_min: i64, end_min: i64, weekday: u8, minute: i64) -> bool {
    if !days.contains(&weekday) {
        return false;
    }
    if start_min <= end_min {
        start_min <= minute && minute < end_min
    } else {
        minute >= start_min || minute < end_min
    }
}

// ------------------------------------------------------------------ pure rules

/// Rule 3: outside its schedule window a right drops to View.
pub fn windowed(right: Right, in_window: bool) -> Right {
    if in_window {
        right
    } else {
        Right::of(Level::View)
    }
}

/// One level (device, place or all places): the person's own right wins;
/// otherwise the highest of their roles' rights, with Custom toggles merged
/// (a toggle is on when any role turns it on).
pub fn combine(person: Option<Right>, roles: Vec<Right>) -> Option<Right> {
    if person.is_some() {
        return person;
    }
    let top = roles.iter().map(|r| r.level).max()?;
    let mut custom = BTreeMap::new();
    for role in roles.iter().filter(|r| r.level == top) {
        for (k, v) in &role.custom {
            let entry = custom.entry(k.clone()).or_insert(false);
            *entry = *entry || *v;
        }
    }
    Some(Right { level: top, custom })
}

/// Rule 2: device beats place beats all places.
pub fn pick(device: Option<Right>, place: Option<Right>, all_places: Option<Right>) -> Option<Right> {
    device.or(place).or(all_places)
}

/// Everything [`decide`] needs, already read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// Rule 1.
    pub is_owner: bool,
    /// The effective right after rules 2 and 3; `None` = no row (View).
    pub right: Option<Right>,
    /// Scopes of the caller's live grant on the computer, if any.
    pub grant_scopes: Option<Vec<ControlScope>>,
}

/// Rules 1 and 4 over the effective right.
pub fn decide(facts: &Facts, action: Action) -> Verdict {
    if facts.is_owner {
        return Verdict::Allow;
    }
    let right = facts.right.clone().unwrap_or_else(|| Right::of(Level::View));
    match action {
        Action::View => Verdict::Allow,
        Action::Manage => match right.level {
            Level::Full => Verdict::Allow,
            Level::Custom if right.toggle(TOGGLE_MANAGE) == Some(true) => Verdict::Allow,
            _ => Verdict::Deny,
        },
        Action::Control(scope) => {
            if right.level == Level::Custom && right.toggle(TOGGLE_TAKE_CONTROL) == Some(false) {
                return Verdict::Deny;
            }
            match &facts.grant_scopes {
                Some(scopes) if scopes.contains(&scope) => Verdict::Allow,
                _ => Verdict::Ask,
            }
        }
    }
}

// ------------------------------------------------------------------ reading rights

fn parse_custom(raw: Option<String>) -> BTreeMap<String, bool> {
    raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn parse_days(raw: &str) -> Vec<u8> {
    serde_json::from_str(raw).unwrap_or_else(|_| (0..=6).collect())
}

pub fn role_schedule(conn: &Connection, role_id: &str) -> rusqlite::Result<Option<Schedule>> {
    conn.query_row(
        "SELECT days, start_min, end_min, tz FROM control_role_schedules WHERE role_id = ?1",
        params![role_id],
        |r| Ok(Schedule { days: parse_days(&r.get::<_, String>(0)?), start_min: r.get(1)?, end_min: r.get(2)?, tz: r.get(3)? }),
    )
    .optional()
}

pub fn person_schedule(conn: &Connection, org_id: &str, user_id: &str) -> rusqlite::Result<Option<Schedule>> {
    conn.query_row(
        "SELECT days, start_min, end_min, tz FROM control_person_schedules WHERE org_id = ?1 AND user_id = ?2",
        params![org_id, user_id],
        |r| Ok(Schedule { days: parse_days(&r.get::<_, String>(0)?), start_min: r.get(1)?, end_min: r.get(2)?, tz: r.get(3)? }),
    )
    .optional()
}

/// The roles `user_id` holds in `org_id`, through Allternit groups.
pub fn user_role_ids(conn: &Connection, org_id: &str, user_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT gr.role_id FROM rbac_group_members m
         JOIN rbac_group_roles gr ON gr.group_id = m.group_id
         JOIN rbac_roles r ON r.id = gr.role_id
         WHERE m.user_id = ?1 AND r.organization_id = ?2
         ORDER BY gr.role_id",
    )?;
    let rows = stmt.query_map(params![user_id, org_id], |r| r.get::<_, String>(0))?;
    rows.collect()
}

pub fn is_org_admin(conn: &Connection, org_id: &str, user_id: &str) -> rusqlite::Result<bool> {
    crate::rbac::is_org_admin(conn, org_id, user_id)
}

fn in_schedule(schedule: &Option<Schedule>, now: i64) -> bool {
    schedule.as_ref().is_none_or(|s| s.contains(now))
}

/// One level of rights for a person: `Where::Device` reads
/// `control_device_rights`, the others the place tables.
enum Where<'a> {
    Device(&'a str),
    Place(&'a str),
    AllPlaces,
}

fn level_for(
    conn: &Connection,
    org_id: &str,
    user_id: &str,
    roles: &[(String, bool)],
    person_in_window: bool,
    kind: Kind,
    at: Where<'_>,
) -> rusqlite::Result<Option<Right>> {
    let person: Option<Right> = match &at {
        Where::Device(computer_id) => conn
            .query_row(
                "SELECT level FROM control_device_rights WHERE subject_kind = 'user' AND subject_id = ?1 AND computer_id = ?2",
                params![user_id, computer_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|l| Level::parse(&l))
            .map(Right::of),
        Where::Place(place_id) => conn
            .query_row(
                "SELECT level, custom_json FROM control_person_rights
                 WHERE org_id = ?1 AND user_id = ?2 AND place_id = ?3 AND kind = ?4",
                params![org_id, user_id, place_id, kind.as_str()],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .and_then(|(l, c)| Level::parse(&l).map(|level| Right { level, custom: parse_custom(c) })),
        Where::AllPlaces => conn
            .query_row(
                "SELECT level, custom_json FROM control_person_rights
                 WHERE org_id = ?1 AND user_id = ?2 AND place_id IS NULL AND kind = ?3",
                params![org_id, user_id, kind.as_str()],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .and_then(|(l, c)| Level::parse(&l).map(|level| Right { level, custom: parse_custom(c) })),
    };
    let person = person.map(|r| windowed(r, person_in_window));
    let mut role_rights = Vec::new();
    for (role_id, role_in_window) in roles {
        let row: Option<(String, Option<String>)> = match &at {
            Where::Device(computer_id) => conn
                .query_row(
                    "SELECT level, NULL FROM control_device_rights WHERE subject_kind = 'role' AND subject_id = ?1 AND computer_id = ?2",
                    params![role_id, computer_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
            Where::Place(place_id) => conn
                .query_row(
                    "SELECT level, custom_json FROM control_role_rights WHERE role_id = ?1 AND place_id = ?2 AND kind = ?3",
                    params![role_id, place_id, kind.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
            Where::AllPlaces => conn
                .query_row(
                    "SELECT level, custom_json FROM control_role_rights WHERE role_id = ?1 AND place_id IS NULL AND kind = ?2",
                    params![role_id, kind.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?,
        };
        if let Some((level, custom)) = row {
            if let Some(level) = Level::parse(&level) {
                role_rights.push(windowed(Right { level, custom: parse_custom(custom) }, *role_in_window));
            }
        }
    }
    Ok(combine(person, role_rights))
}

/// The effective right of `user_id` in `org_id` on one kind at a place
/// (and for a computer, on that device), after rules 2 and 3. Org owners
/// and admins hold Full. `None` = no row at any level.
pub fn effective_right(
    conn: &Connection,
    org_id: &str,
    user_id: &str,
    place_id: Option<&str>,
    computer_id: Option<&str>,
    kind: Kind,
    now: i64,
) -> rusqlite::Result<Option<Right>> {
    if is_org_admin(conn, org_id, user_id)? {
        return Ok(Some(Right::of(Level::Full)));
    }
    let mut roles = Vec::new();
    for role_id in user_role_ids(conn, org_id, user_id)? {
        let open = in_schedule(&role_schedule(conn, &role_id)?, now);
        roles.push((role_id, open));
    }
    let person_open = in_schedule(&person_schedule(conn, org_id, user_id)?, now);
    let device = match (kind, computer_id) {
        (Kind::Computers, Some(c)) => level_for(conn, org_id, user_id, &roles, person_open, kind, Where::Device(c))?,
        _ => None,
    };
    let place = match place_id {
        Some(p) => level_for(conn, org_id, user_id, &roles, person_open, kind, Where::Place(p))?,
        None => None,
    };
    let all = level_for(conn, org_id, user_id, &roles, person_open, kind, Where::AllPlaces)?;
    Ok(pick(device, place, all))
}

/// Whether `user_id` is a place admin: Full on Computers for the place (or
/// for all places when the computer has no place), inside their schedule.
pub fn is_place_admin(conn: &Connection, org_id: &str, place_id: Option<&str>, user_id: &str, now: i64) -> rusqlite::Result<bool> {
    let member: bool = conn
        .query_row(
            "SELECT 1 FROM organization_members WHERE organization_id = ?1 AND user_id = ?2",
            params![org_id, user_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !member {
        return Ok(false);
    }
    Ok(effective_right(conn, org_id, user_id, place_id, None, Kind::Computers, now)?.is_some_and(|r| r.level == Level::Full))
}

/// Every place admin of a place (org owners and admins included), the
/// people who answer control asks on its computers. First answer wins.
pub fn place_admins(conn: &Connection, org_id: &str, place_id: Option<&str>, now: i64) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT user_id FROM organization_members WHERE organization_id = ?1 ORDER BY user_id")?;
    let members: Vec<String> = stmt.query_map(params![org_id], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for user_id in members {
        if effective_right(conn, org_id, &user_id, place_id, None, Kind::Computers, now)?.is_some_and(|r| r.level == Level::Full) {
            out.push(user_id);
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ resolve

/// What [`resolve`] is asked about.
#[derive(Debug, Clone, Copy)]
pub enum Item<'a> {
    Computer(&'a str),
    /// A placed item that is not a computer (`control_place_items`).
    Placed { item_kind: &'a str, item_id: &'a str },
    /// A place itself (`None` = all places) of an org.
    Place { org_id: &'a str, place_id: Option<&'a str> },
}

/// The place's owning org, when it is an org place.
pub fn place_org(conn: &Connection, place_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT owner_type, owner_id FROM computer_groups WHERE id = ?1",
        params![place_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .optional()
}

/// `resolve(user, computer|item, kind, action) -> Allow | Ask | Deny`.
pub fn resolve(conn: &Connection, user_id: &str, item: Item<'_>, kind: Kind, action: Action, now: i64) -> rusqlite::Result<Verdict> {
    match item {
        Item::Computer(computer_id) => {
            let row: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT owner_type, owner_id, group_id FROM computers WHERE id = ?1 AND status != 'deleted'",
                    params![computer_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((owner_type, owner_id, group_id)) = row else {
                return Ok(Verdict::Deny);
            };
            let is_owner = crate::computer_routes::is_control_answerer_by_id(conn, computer_id, user_id)? == Some(true);
            if !is_owner && owner_type != "org" {
                // Someone else's personal computer: nobody but the owner sees it.
                return Ok(Verdict::Deny);
            }
            let right = if owner_type == "org" {
                effective_right(conn, &owner_id, user_id, group_id.as_deref(), Some(computer_id), kind, now)?
            } else {
                None
            };
            let grant_scopes = match action {
                Action::Control(_) => {
                    let who = Holder { kind: HolderKind::User, id: user_id.to_string(), label: None, device_id: None };
                    lease::live_grant(conn, computer_id, &who, now)?.map(|g| g.scopes)
                }
                _ => None,
            };
            Ok(decide(&Facts { is_owner, right, grant_scopes }, action))
        }
        Item::Placed { item_kind, item_id } => {
            let is_owner = item_kind == "bot"
                && conn
                    .query_row("SELECT user_id FROM agents WHERE id = ?1", params![item_id], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten()
                    .as_deref()
                    == Some(user_id);
            let place: Option<String> = conn
                .query_row(
                    "SELECT place_id FROM control_place_items WHERE item_kind = ?1 AND item_id = ?2 ORDER BY place_id LIMIT 1",
                    params![item_kind, item_id],
                    |r| r.get(0),
                )
                .optional()?;
            let org = match place.as_deref() {
                Some(p) => place_org(conn, p)?.filter(|(t, _)| t == "org").map(|(_, o)| o),
                None => None,
            };
            let right = match org.as_deref() {
                Some(org) => effective_right(conn, org, user_id, place.as_deref(), None, kind, now)?,
                None => None,
            };
            Ok(decide(&Facts { is_owner, right, grant_scopes: None }, action))
        }
        Item::Place { org_id, place_id } => {
            let right = effective_right(conn, org_id, user_id, place_id, None, kind, now)?;
            Ok(decide(&Facts { is_owner: false, right, grant_scopes: None }, action))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(level: Level, toggles: &[(&str, bool)]) -> Right {
        Right { level, custom: toggles.iter().map(|(k, v)| (k.to_string(), *v)).collect() }
    }

    /// The resolution table (Control plan section 3): owner Allow, device
    /// override beats place, schedule outside its window downgrades to View,
    /// a non-owner gets Ask for control, and a live grant with the scope
    /// gives Allow.
    #[test]
    fn control_rights_resolution_table() {
        let full = Some(Right::of(Level::Full));
        let view = Some(Right::of(Level::View));
        let input = Action::Control(ControlScope::Input);

        // 1. The owner always gets Allow, even with only View rights.
        let owner = Facts { is_owner: true, right: view.clone(), grant_scopes: None };
        assert_eq!(decide(&owner, Action::Manage), Verdict::Allow);
        assert_eq!(decide(&owner, input), Verdict::Allow);

        // 2. Device beats place beats all places.
        let device_view = pick(view.clone(), full.clone(), full.clone());
        assert_eq!(device_view, view);
        let facts = Facts { is_owner: false, right: device_view, grant_scopes: None };
        assert_eq!(decide(&facts, Action::Manage), Verdict::Deny);
        let device_full = pick(full.clone(), view.clone(), view.clone());
        let facts = Facts { is_owner: false, right: device_full, grant_scopes: None };
        assert_eq!(decide(&facts, Action::Manage), Verdict::Allow);
        assert_eq!(pick(None, view.clone(), full.clone()), view, "place beats all places");
        assert_eq!(pick(None, None, full.clone()), full, "all places when nothing closer");
        // A person's own right beats their roles; among roles the highest wins.
        assert_eq!(combine(view.clone(), vec![Right::of(Level::Full)]), view);
        assert_eq!(combine(None, vec![Right::of(Level::View), Right::of(Level::Full)]), full);

        // 3. Outside its window a schedule downgrades to View.
        // Mon-Fri 8:00-18:00; Saturday noon and Monday 19:00 are outside.
        let weekdays = [1, 2, 3, 4, 5];
        assert!(in_window(&weekdays, 480, 1080, 1, 600));
        assert!(!in_window(&weekdays, 480, 1080, 6, 720));
        assert!(!in_window(&weekdays, 480, 1080, 1, 1140));
        assert!(in_window(&[0, 1, 2, 3, 4, 5, 6], 1320, 360, 3, 60), "overnight window");
        let outside = windowed(Right::of(Level::Full), false);
        assert_eq!(outside.level, Level::View);
        let facts = Facts { is_owner: false, right: Some(outside), grant_scopes: None };
        assert_eq!(decide(&facts, Action::Manage), Verdict::Deny);
        assert_eq!(decide(&facts, Action::View), Verdict::Allow);
        assert_eq!(windowed(Right::of(Level::Full), true).level, Level::Full);

        // 4. A non-owner gets Ask for control, even with Full rights.
        let member = Facts { is_owner: false, right: full.clone(), grant_scopes: None };
        assert_eq!(decide(&member, input), Verdict::Ask);
        // A live grant that covers the scope gives Allow; one that doesn't, Ask.
        let granted = Facts { is_owner: false, right: view.clone(), grant_scopes: Some(vec![ControlScope::Input, ControlScope::Files]) };
        assert_eq!(decide(&granted, input), Verdict::Allow);
        assert_eq!(decide(&granted, Action::Control(ControlScope::Terminal)), Verdict::Ask);
        // Custom with "take control" off may not even ask.
        let no_ask = Facts { is_owner: false, right: Some(custom(Level::Custom, &[(TOGGLE_TAKE_CONTROL, false)])), grant_scopes: None };
        assert_eq!(decide(&no_ask, input), Verdict::Deny);
        let manage = Facts { is_owner: false, right: Some(custom(Level::Custom, &[(TOGGLE_MANAGE, true)])), grant_scopes: None };
        assert_eq!(decide(&manage, Action::Manage), Verdict::Allow);
    }
}
