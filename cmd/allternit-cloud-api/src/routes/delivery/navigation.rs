//! Read-only route handoff. Creating links does not contact a mapping provider.
use super::{crew, ctx, Cap, DlError, DlResult};
use crate::ApiState;
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v2/delivery/routes/:id/export", get(export))
}
#[derive(Deserialize)]
struct Options {
    scope: Option<String>,
}
async fn export(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(options): Query<Options>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    let scope = options.scope.as_deref().unwrap_or("remaining");
    if !["remaining", "all"].contains(&scope) {
        return Err(DlError::bad("scope is remaining or all."));
    }
    let sql = format!(
        "SELECT {}, r.driver_ids FROM dl_routes r WHERE r.id=$1 AND r.workspace_id=$2",
        crew::route_card_sql()
    );
    let (card, drivers): (Value, Vec<String>) = sqlx::query_as(&sql)
        .bind(&id)
        .bind(&c.workspace_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(DlError::not_found)?;
    if !c.is_staff() {
        c.on_route(Cap::StopActions, &drivers)?;
    }
    let workspace: Value =
        sqlx::query_scalar("SELECT to_jsonb(w) FROM dl_workspaces w WHERE id=$1")
            .bind(&c.workspace_id)
            .fetch_one(&state.db)
            .await?;
    let stores: Vec<Value> =
        sqlx::query_scalar("SELECT to_jsonb(s) FROM dl_stores s WHERE workspace_id=$1")
            .bind(&c.workspace_id)
            .fetch_all(&state.db)
            .await?;
    let stops = card["stops"].as_array().cloned().unwrap_or_default();
    let points = destinations(&stops, &workspace, &stores, scope == "remaining")?;
    Ok(Json(
        json!({"route_id":id,"scope":scope,"stop_count":points.len(),"google":segments(&points,"google")?,"apple":segments(&points,"apple")?,"note":"Stop order is preserved. External maps recalculate roads and ETA; check access and trailer clearances. Links are shared only when you choose Open or Copy."}),
    ))
}
#[derive(Clone, Debug)]
struct Destination {
    seq: i64,
    location: String,
    kind: String,
}
fn position(value: &Value, lat: &str, lng: &str, address: &str) -> Option<String> {
    if let (Some(a), Some(b)) = (value[lat].as_f64(), value[lng].as_f64()) {
        if a.is_finite()
            && b.is_finite()
            && (-90.0..=90.0).contains(&a)
            && (-180.0..=180.0).contains(&b)
        {
            return Some(format!("{a},{b}"));
        }
    }
    value[address]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn destinations(
    stops: &[Value],
    workspace: &Value,
    stores: &[Value],
    remaining: bool,
) -> DlResult<Vec<Destination>> {
    let mut ordered = stops.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|s| s["seq"].as_i64().unwrap_or(0));
    let mut points = vec![];
    for stop in ordered {
        if remaining && ["done", "skipped"].contains(&stop["status"].as_str().unwrap_or("")) {
            continue;
        }
        let order = &stop["order"];
        let kind = stop["kind"].as_str().unwrap_or("");
        let location = match kind {
            "pickup"
                if order["pickup_location"] == "store"
                    || (order["type"] == "transfer"
                        && order["pickup_location"].is_null()
                        && order["store_id"].as_str().is_some()) =>
            {
                stores
                    .iter()
                    .find(|s| s["id"] == order["store_id"])
                    .and_then(|s| position(s, "lat", "lng", "address"))
            }
            "pickup" => position(
                workspace,
                "warehouse_lat",
                "warehouse_lng",
                "warehouse_address",
            ),
            "dump" => position(workspace, "dump_lat", "dump_lng", "dump_address"),
            _ => position(order, "lat", "lng", "address_text"),
        }
        .ok_or_else(|| {
            DlError::bad("Every exported stop needs a saved map pin or address.")
                .with(json!({"stop_seq":stop["seq"]}))
        })?;
        points.push(Destination {
            seq: stop["seq"].as_i64().unwrap_or(0),
            location,
            kind: kind.into(),
        });
    }
    if points.is_empty() {
        return Err(DlError::bad("No stops remain to export."));
    }
    Ok(points)
}
fn link(provider: &str, origin: Option<&str>, destinations: &[Destination]) -> String {
    let mut url = url::Url::parse(if provider == "google" {
        "https://www.google.com/maps/dir/"
    } else {
        "https://maps.apple.com/directions"
    })
    .unwrap();
    {
        let mut q = url.query_pairs_mut();
        if provider == "google" {
            q.append_pair("api", "1")
                .append_pair("travelmode", "driving");
            if let Some(origin) = origin {
                q.append_pair("origin", origin);
            }
            q.append_pair("destination", &destinations.last().unwrap().location);
            if destinations.len() > 1 {
                q.append_pair(
                    "waypoints",
                    &destinations[..destinations.len() - 1]
                        .iter()
                        .map(|s| s.location.as_str())
                        .collect::<Vec<_>>()
                        .join("|"),
                );
            }
        } else {
            q.append_pair("mode", "driving");
            if let Some(origin) = origin {
                q.append_pair("source", origin);
            }
            q.append_pair("destination", &destinations.last().unwrap().location);
            for point in &destinations[..destinations.len() - 1] {
                q.append_pair("waypoint", &point.location);
            }
        }
    }
    url.to_string()
}
fn segments(points: &[Destination], provider: &str) -> DlResult<Vec<Value>> {
    let mut output = vec![];
    let mut cursor = 0;
    let mut origin = None;
    while cursor < points.len() {
        let mut end = (cursor + 4).min(points.len());
        let mut url = link(provider, origin, &points[cursor..end]);
        while url.len() > 2048 && end > cursor + 1 {
            end -= 1;
            url = link(provider, origin, &points[cursor..end]);
        }
        if url.len() > 2048 {
            return Err(DlError::bad(
                "An export address is too long. Save its map pin before exporting.",
            ));
        }
        output.push(json!({"part":output.len()+1,"url":url,"from_seq":points[cursor].seq,"to_seq":points[end-1].seq,"stops":points[cursor..end].iter().map(|p|json!({"seq":p.seq,"kind":p.kind})).collect::<Vec<_>>()}));
        origin = Some(points[end - 1].location.as_str());
        cursor = end;
    }
    Ok(output)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mobile_segments_include_every_stop_and_chain_origin() {
        let p = (1..=10)
            .map(|seq| Destination {
                seq,
                location: format!("44.{seq},-93"),
                kind: "delivery".into(),
            })
            .collect::<Vec<_>>();
        let out = segments(&p, "google").unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(
            out.iter()
                .map(|v| v["stops"].as_array().unwrap().len())
                .sum::<usize>(),
            10
        );
        let second = url::Url::parse(out[1]["url"].as_str().unwrap()).unwrap();
        assert!(second
            .query_pairs()
            .any(|(k, v)| k == "origin" && v == "44.4,-93"));
    }
    #[test]
    fn apple_repeats_waypoints_and_escapes_addresses() {
        let p = vec![
            Destination {
                seq: 1,
                location: "10 Main St & 2nd".into(),
                kind: "delivery".into(),
            },
            Destination {
                seq: 2,
                location: "20 Main St".into(),
                kind: "delivery".into(),
            },
            Destination {
                seq: 3,
                location: "30 Main St".into(),
                kind: "delivery".into(),
            },
        ];
        let result = segments(&p, "apple").unwrap();
        let url = url::Url::parse(result[0]["url"].as_str().unwrap()).unwrap();
        assert_eq!(url.host_str(), Some("maps.apple.com"));
        assert_eq!(
            url.query_pairs().filter(|(k, _)| k == "waypoint").count(),
            2
        );
        assert!(url
            .query_pairs()
            .any(|(k, v)| k == "waypoint" && v == "10 Main St & 2nd"));
    }
    #[test]
    fn done_stops_are_excluded_and_missing_coordinates_never_default_to_zero() {
        let stops = vec![
            json!({"seq":1,"status":"done","kind":"pickup"}),
            json!({"seq":2,"status":"pending","kind":"delivery","order":{"lat":null,"lng":null}}),
        ];
        assert!(destinations(&stops, &json!({}), &[], true).is_err());
        let stops =
            vec![json!({"seq":2,"status":"pending","kind":"delivery","order":{"lat":0,"lng":0}})];
        assert_eq!(
            destinations(&stops, &json!({}), &[], true).unwrap()[0].location,
            "0,0"
        );
    }
}
