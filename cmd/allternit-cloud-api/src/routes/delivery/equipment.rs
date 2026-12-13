//! Measured pickup/trailer profiles and provisional, unstacked floor placement.
use super::{DlError, DlResult};
use serde_json::{json, Value};

pub fn validate_profile(profile: &Value) -> DlResult<()> {
    let object = profile
        .as_object()
        .ok_or_else(|| DlError::bad("rig_profile must be an object."))?;
    for (key, value) in object {
        match key.as_str() {
            "vehicle_type"
                if value.as_str().is_some_and(|v| {
                    ["pickup_trailer", "pickup", "van", "box_truck", "other"].contains(&v)
                }) => {}
            "trim"
                if value.as_str().is_some_and(|v| {
                    v.chars().count() <= 60 && !v.chars().any(char::is_control)
                }) => {}
            "paint"
                if value.as_str().is_some_and(|v| {
                    v.len() == 7
                        && v.starts_with('#')
                        && v[1..].bytes().all(|b| b.is_ascii_hexdigit())
                }) => {}
            "measurements_confirmed" if value.is_boolean() => {}
            "bed_length_in" | "bed_width_in" | "bed_height_in" | "trailer_length_in"
            | "trailer_width_in" | "trailer_height_in" => {
                if !value.is_null()
                    && !value
                        .as_f64()
                        .is_some_and(|v| v.is_finite() && v > 0.0 && v <= 1200.0)
                {
                    return Err(DlError::bad(
                        "Cargo dimensions must be positive inches, up to 1200.",
                    ));
                }
            }
            "bed_payload_lb" | "trailer_payload_lb" => {
                if !value.is_null()
                    && !value
                        .as_f64()
                        .is_some_and(|v| v.is_finite() && v > 0.0 && v <= 100000.0)
                {
                    return Err(DlError::bad("Payload ratings must be positive pounds."));
                }
            }
            _ => return Err(DlError::bad("Unknown or invalid rig profile field.")),
        }
    }
    Ok(())
}
pub fn validate_item(item: &Value) -> DlResult<()> {
    for key in ["length_in", "width_in", "height_in", "weight_lb"] {
        if let Some(v) = item.get(key) {
            let max = if key == "weight_lb" { 100000.0 } else { 1200.0 };
            if !v.is_null()
                && !v
                    .as_f64()
                    .is_some_and(|n| n.is_finite() && n > 0.0 && n <= max)
            {
                return Err(DlError::bad(
                    "Item dimensions and weight must be positive measured values.",
                ));
            }
        }
    }
    if item.get("cargo_zone").is_some_and(|v| {
        !v.is_null()
            && !v
                .as_str()
                .is_some_and(|s| ["pickup_bed", "trailer"].contains(&s))
    }) {
        return Err(DlError::bad("cargo_zone is pickup_bed, trailer or null."));
    }
    Ok(())
}
#[derive(Clone)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    l: f64,
}
struct Zone {
    key: &'static str,
    length: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    payload: Option<f64>,
    free: Vec<Rect>,
    placements: Vec<Value>,
    weight: f64,
    unknown_weight: bool,
}
impl Zone {
    fn new(key: &'static str, prefix: &str, p: &Value) -> Self {
        let length = p[format!("{prefix}_length_in")].as_f64();
        let width = p[format!("{prefix}_width_in")].as_f64();
        Self {
            key,
            length,
            width,
            height: p[format!("{prefix}_height_in")].as_f64(),
            payload: p[format!("{prefix}_payload_lb")].as_f64(),
            free: match (length, width) {
                (Some(l), Some(w)) => vec![Rect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    l,
                }],
                _ => vec![],
            },
            placements: vec![],
            weight: 0.0,
            unknown_weight: false,
        }
    }
    fn place(&mut self, item: &Value, seq: &Value, order: &Value, piece: u64) -> bool {
        let (Some(l), Some(w)) = (item["length_in"].as_f64(), item["width_in"].as_f64()) else {
            return false;
        };
        if let (Some(height), Some(limit)) = (item["height_in"].as_f64(), self.height) {
            if height > limit {
                return false;
            }
        }
        for index in 0..self.free.len() {
            let r = self.free[index].clone();
            for (placed_w, placed_l, rotated) in [(w, l, false), (l, w, true)] {
                if placed_w <= r.w && placed_l <= r.l {
                    self.free.remove(index);
                    if r.w > placed_w {
                        self.free.push(Rect {
                            x: r.x + placed_w,
                            y: r.y,
                            w: r.w - placed_w,
                            l: placed_l,
                        });
                    }
                    if r.l > placed_l {
                        self.free.push(Rect {
                            x: r.x,
                            y: r.y + placed_l,
                            w: r.w,
                            l: r.l - placed_l,
                        });
                    }
                    self.placements.push(json!({"description":item["description"],"order_no":order,"seq":seq,"piece":piece,"x_in":r.x,"y_in":r.y,"width_in":placed_w,"length_in":placed_l,"rotated":rotated,"height_in":item["height_in"],"sku":item["sku"],"is_removal":item["is_removal"]}));
                    if let Some(weight) = item["weight_lb"].as_f64() {
                        self.weight += weight;
                    } else {
                        self.unknown_weight = true;
                    }
                    return true;
                }
            }
        }
        false
    }
    fn value(&self) -> Value {
        json!({"key":self.key,"length_in":self.length,"width_in":self.width,"height_in":self.height,"payload_lb":self.payload,"known_weight_lb":self.weight,"weight_incomplete":self.unknown_weight,"over_payload":self.payload.is_some_and(|p|self.weight>p),"placements":self.placements})
    }
}
pub fn load_plan(rows: &[Value], profile: &Value) -> Value {
    let mut zones = vec![
        Zone::new("trailer", "trailer", profile),
        Zone::new("pickup_bed", "bed", profile),
    ];
    let mut unresolved = vec![];
    let mut total = 0_u64;
    // A completed collection occupies floor space until its dump stop.
    let dumped: std::collections::HashSet<&str> = rows
        .iter()
        .filter(|r| r["kind"] == "dump" && r["status"] == "done")
        .filter_map(|r| r["order_id"].as_str())
        .collect();
    if !matches!(
        profile["vehicle_type"].as_str(),
        None | Some("pickup_trailer")
    ) {
        zones.retain(|z| z.key != "trailer");
    }
    // Pack later deliveries deepest. Only include completed collections still aboard.
    for row in rows.iter().rev().filter(|r| {
        (r["kind"] == "removal"
            && r["status"] == "done"
            && !r["order_id"].as_str().is_some_and(|id| dumped.contains(id)))
            || r["kind"] == "delivery"
                && r["status"] != "done"
                && r["status"] != "skipped"
                && r["order_status"] != "cancelled"
    }) {
        for source in row["items"].as_array().into_iter().flatten() {
            let mut item = source.clone();
            item["is_removal"] = json!(row["kind"] == "removal");
            let item = &item;
            let qty = item["qty"].as_u64().unwrap_or(0);
            total += qty;
            let mut unplaced = 0_u64;
            for piece in 1..=qty.min(128) {
                let requested = item["cargo_zone"].as_str();
                if !zones
                    .iter_mut()
                    .filter(|z| requested.is_none() || requested == Some(z.key))
                    .any(|z| z.place(item, &row["seq"], &row["order_no"], piece))
                {
                    unplaced += 1;
                }
            }
            unplaced += qty.saturating_sub(128);
            if unplaced > 0 {
                let reason = if item["length_in"].as_f64().is_none()
                    || item["width_in"].as_f64().is_none()
                {
                    "item_dimensions_missing"
                } else if zones
                    .iter()
                    .filter(|z| {
                        item["cargo_zone"].as_str().is_none()
                            || item["cargo_zone"].as_str() == Some(z.key)
                    })
                    .all(|z| z.length.is_none() || z.width.is_none())
                {
                    "cargo_dimensions_missing"
                } else {
                    "not_placed"
                };
                unresolved.push(json!({"seq":row["seq"],"order_id":row["order_id"],"order_no":row["order_no"],"description":item["description"],"qty":unplaced,"reason":reason}));
            }
        }
    }
    let removals = rows
        .iter()
        .any(|r| r["kind"] == "removal" && r["status"] != "done" && r["status"] != "skipped");
    let mut suggestions=vec!["Load later deliveries toward the cab/hitch; keep the next delivery accessible at the rear.".to_string()];
    if zones
        .iter()
        .any(|z| z.length.is_none() || z.width.is_none())
    {
        suggestions.push(
            "Enter inside length and usable width for each cargo area to suggest floor positions."
                .into(),
        );
    }
    if !unresolved.is_empty() {
        suggestions.push(
            "Measure or review every unplaced item before deciding whether another trip is needed."
                .into(),
        );
    }
    if removals {
        suggestions.push(
            "Reserve separate space for removals; they remain aboard until the dump stop.".into(),
        );
    }
    if zones
        .iter()
        .any(|z| z.payload.is_none() || z.unknown_weight)
    {
        suggestions.push("Payload cannot be checked until item weights and usable vehicle/trailer payload ratings are entered.".into());
    }
    if zones
        .iter()
        .any(|z| z.payload.is_some_and(|p| z.weight > p))
    {
        suggestions.push("The known assigned weight exceeds an entered payload rating; revise the load before travel.".into());
    }
    json!({"basis":"remaining_deliveries","vehicle_type":profile["vehicle_type"],"measurements_confirmed":profile["measurements_confirmed"]==true,"provisional":true,"stacking":false,"item_count":total,"zones":zones.iter().map(Zone::value).collect::<Vec<_>>(),"unplaced":unresolved,"removals_pending":removals,"suggestions":suggestions,"limitations":"Floor positions are suggestions, not a 3D fit or towing approval. Check packaging, wheel wells, access, securement, payload and towing/hitch ratings."})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_rejects_unknown_negative_and_guessed_text() {
        for v in [
            json!({"trailer_width_in":-1}),
            json!({"bed_length_in":"6ft"}),
            json!({"bogus":1}),
        ] {
            assert!(validate_profile(&v).is_err());
        }
        assert!(validate_profile(&json!({"vehicle_type":"pickup_trailer","bed_length_in":79,"trailer_length_in":144,"trailer_width_in":null,"measurements_confirmed":false})).is_ok());
    }
    #[test]
    fn dump_only_clears_matching_order_and_pickup_has_no_trailer() {
        let profile = json!({"vehicle_type":"pickup","paint":"#ed2345","trim":"Crew cab","bed_length_in":78,"bed_width_in":50});
        assert!(validate_profile(&profile).is_ok());
        assert!(validate_profile(&json!({"paint":"url(x)"})).is_err());
        let item = json!({"description":"old chair","length_in":25,"width_in":24,"qty":1});
        let p = load_plan(
            &[
                json!({"kind":"removal","seq":1,"order_id":"a","status":"done","items":[item]}),
                json!({"kind":"removal","seq":2,"order_id":"b","status":"done","items":[item]}),
                json!({"kind":"dump","seq":3,"order_id":"b","status":"done"}),
            ],
            &profile,
        );
        assert_eq!(p["zones"].as_array().unwrap().len(), 1);
        assert_eq!(p["item_count"], 1);
        assert_eq!(p["zones"][0]["placements"][0]["is_removal"], true);
        assert_eq!(p["zones"][0]["placements"][0]["seq"], 1);
    }
    #[test]
    fn unknown_width_never_becomes_a_fit_claim() {
        let p = load_plan(
            &[
                json!({"kind":"delivery","status":"pending","seq":1,"items":[{"description":"sofa","qty":1,"length_in":80,"width_in":36}]}),
            ],
            &json!({"trailer_length_in":144}),
        );
        assert_eq!(p["zones"][0]["placements"], json!([]));
        assert_eq!(p["unplaced"][0]["reason"], "cargo_dimensions_missing");
    }
    #[test]
    fn measured_floor_packing_never_overlaps_or_claims_stack() {
        let p = load_plan(
            &[
                json!({"kind":"delivery","status":"pending","seq":1,"items":[{"description":"chair","qty":3,"length_in":40,"width_in":30,"weight_lb":50}]}),
            ],
            &json!({"trailer_length_in":80,"trailer_width_in":60,"trailer_payload_lb":100}),
        );
        assert_eq!(p["zones"][0]["placements"].as_array().unwrap().len(), 3);
        assert_eq!(p["zones"][0]["over_payload"], true);
        assert_eq!(p["stacking"], false);
    }
}
