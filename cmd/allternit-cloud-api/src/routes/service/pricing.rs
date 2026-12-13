//! Policy inputs are private app configuration. No suggested total is binding.
use super::{bad, string, Result};
use serde_json::{json, Value};

pub(super) fn quote(policy: &Value, answers: &Value, d: &Value) -> Result<Value> {
    let count = |k: &str, min: i64, max: i64| {
        d[k].as_i64()
            .filter(|v| (*v >= min) && (*v <= max))
            .ok_or_else(bad)
    };
    let rooms = count("rooms", 1, 100)?;
    let minutes = count("minutes", 0, 10080)?;
    let goods = count("goods_cents", 0, 1_000_000_000)?;
    let items = d["items"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 100)
        .ok_or_else(bad)?;
    let mut bunks = 0;
    let mut pieces = 0;
    let mut removal = false;
    for i in items {
        let qty = i["qty"]
            .as_i64()
            .filter(|q| (1..=100).contains(q))
            .ok_or_else(bad)?;
        let name = string(i, "name").trim();
        if name.is_empty() || name.len() > 300 {
            return Err(bad());
        }
        if i["removal"] == true {
            removal = true
        } else if i["bunk"] == true || name.to_lowercase().contains("bunk") {
            bunks += qty
        }
        pieces += qty;
    }
    let money = |key: &str| {
        policy[key]
            .as_i64()
            .filter(|n| (0..=100_000_000).contains(n))
            .ok_or_else(bad)
    };
    let has = |key: &str, v: &str| {
        policy[key].as_array().is_some_and(|a| {
            a.iter()
                .any(|s| s.as_str().is_some_and(|t| t.eq_ignore_ascii_case(v.trim())))
        })
    };
    let mut reasons = vec![];
    let mut low = 0;
    if answers["service"] == policy["rearrangement"] && policy["rearrangement"].is_string() {
        low = money("rearrangement_cents")?;
        reasons.push("On-site rearrangement starts at the base rate. Complexity can increase it.")
    } else if goods > money("threshold_cents")? && has("threshold_stores", string(d, "store")) {
        low = money("reference_cents")?;
        reasons.push("Store order value meets the reference threshold.")
    }
    if minutes >= money("reference_minutes")? {
        low = low.max(money("reference_cents")?);
        reasons.push("Expected time on site calls for the labor reference rate.")
    }
    if bunks > 0 {
        low = low.max(bunks * money("bunk_cents")?);
        reasons.push("Bunk assembly has a separate starting rate.");
        if pieces > bunks {
            reasons.push("Additional pieces need a separate labor estimate.")
        }
    }
    if removal {
        reasons.push("Crew will review removal photos and disposal costs.")
    }
    if has("priority_windows", string(answers, "timing")) {
        reasons.push("Priority timing needs a crew-approved premium.")
    }
    if rooms > 1 {
        reasons.push("The range includes an allowance per additional room.")
    }
    let (min, max) = (money("room_low_cents")?, money("room_high_cents")?);
    if min > max {
        return Err(bad());
    }
    if low == 0 {
        reasons.push("Crew will assess labor, travel and access before setting a price.")
    }
    Ok(
        json!({"low_cents":(low>0).then_some(low+(rooms-1)*min),"high_cents":(low>0).then_some(low+(rooms-1)*max),"review":true,"reasons":reasons}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_is_tenant_scoped_and_thresholds_do_not_stack() {
        let p = json!({"threshold_stores":["A"],"threshold_cents":500,"reference_cents":110,"reference_minutes":15,"room_low_cents":10,"room_high_cents":20,"bunk_cents":170,"priority_windows":["urgent"]});
        let a = json!({"service":"drop","timing":"urgent"});
        let mut d = json!({"rooms":2,"minutes":0,"goods_cents":501,"store":"B","items":[{"name":"table","qty":1}]});
        assert!(quote(&p, &a, &d).unwrap()["low_cents"].is_null());
        d["store"] = json!("A");
        assert_eq!(quote(&p, &a, &d).unwrap()["low_cents"], 120);
        d["minutes"] = json!(15);
        assert_eq!(quote(&p, &a, &d).unwrap()["high_cents"], 130);
        d["items"][0]["bunk"] = json!(true);
        assert_eq!(quote(&p, &a, &d).unwrap()["low_cents"], 180);
        d["rooms"] = json!(-1);
        assert!(quote(&p, &a, &d).is_err());
    }
}
