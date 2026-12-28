//! Who gave the order for a job (`docs/contracts/CONTRACT-job-facts.md`).
//!
//! Stored once, in the `DagCreated` payload (`ordered_by`), when the job is
//! planned. A ledger from before this field, or a caller nobody could place,
//! reads as [`OrderKind::Unknown`]: shown "Not recorded", never guessed.

use serde::{Deserialize, Serialize};

use crate::core::types::{ActorType, AllternitEvent};

/// Header allternit-api's proxy sets on a run it forwards: an [`OrderedBy`] as
/// JSON, worked out from the caller's credential. The proxy never forwards one
/// it was sent, and the peer listener removes it.
pub const ORDER_HEADER: &str = "x-allternit-ordered-by";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrderKind {
    Person,
    Bot,
    #[default]
    #[serde(other)]
    Unknown,
}

/// `{ kind, id, name, via }`, the same shape on threads and Factory jobs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderedBy {
    #[serde(default)]
    pub kind: OrderKind,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// `chat` | `routine` | `mention` | `coordinator` | `phone` |
    /// `outside_app` | `terminal`.
    #[serde(default)]
    pub via: Option<String>,
}

impl OrderedBy {
    /// Nobody could be named, but the way in is known.
    pub fn unknown_via(via: &str) -> Self {
        OrderedBy { via: Some(via.to_string()), ..Default::default() }
    }

    /// The order behind a plan a remote identity submitted (the bridge).
    pub fn from_origin(actor: &crate::core::types::Actor) -> Self {
        let (kind, id) = match actor.r#type {
            ActorType::Agent => (OrderKind::Bot, actor.id.strip_prefix("bot:").unwrap_or(&actor.id)),
            ActorType::User => (OrderKind::Person, actor.id.as_str()),
            ActorType::Gate => return Self::unknown_via("outside_app"),
        };
        OrderedBy { kind, id: Some(id.to_string()), name: None, via: Some("outside_app".into()) }
    }

    /// The order recorded when `dag_id` was planned.
    pub fn of_dag(events: &[AllternitEvent], dag_id: &str) -> Self {
        events
            .iter()
            .find(|e| e.r#type == "DagCreated" && e.payload.get("dag_id").and_then(|v| v.as_str()) == Some(dag_id))
            .and_then(|e| serde_json::from_value(e.payload.get("ordered_by")?.clone()).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn created(payload: serde_json::Value) -> AllternitEvent {
        serde_json::from_value(json!({
            "event_id": "e1", "ts": "2026-12-01T00:00:00Z", "actor": { "type": "gate", "id": "gate" },
            "type": "DagCreated", "payload": payload,
        }))
        .unwrap()
    }

    #[test]
    fn a_job_from_before_the_field_reads_as_not_recorded() {
        let old = [created(json!({ "dag_id": "dag_1" }))];
        assert_eq!(serde_json::to_value(OrderedBy::of_dag(&old, "dag_1")).unwrap(), json!({ "kind": "unknown", "id": null, "name": null, "via": null }));
        assert_eq!(OrderedBy::of_dag(&old, "dag_2"), OrderedBy::default());
        // A kind from a newer version is not taken for a person.
        let newer = [created(json!({ "dag_id": "dag_1", "ordered_by": { "kind": "committee", "id": "c1" } }))];
        assert_eq!(OrderedBy::of_dag(&newer, "dag_1").kind, OrderKind::Unknown);
    }

    #[test]
    fn a_recorded_order_reads_back_for_its_own_job_only() {
        let mia = json!({ "kind": "bot", "id": "bot-mia", "name": "Mia", "via": "coordinator" });
        let evs = [created(json!({ "dag_id": "dag_1", "ordered_by": mia })), created(json!({ "dag_id": "dag_2" }))];
        assert_eq!(serde_json::to_value(OrderedBy::of_dag(&evs, "dag_1")).unwrap(), mia);
        assert_eq!(OrderedBy::of_dag(&evs, "dag_2"), OrderedBy::default());
    }
}
