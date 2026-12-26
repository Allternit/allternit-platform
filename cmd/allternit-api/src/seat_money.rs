//! Spending under a seat cap in `limit` mode (`seat_caps`).
//!
//! A write passes without asking only when it is one of [`MONEY_TOOLS`], its amount and currency
//! can be read from the call, and it fits both the item limit and today's total. Everything else
//! asks. The check and the reservation are one immediate transaction, so parallel calls can never
//! pass the day's amount together. A reservation is released only when the call is known to have
//! failed; when nobody knows (a timeout), it keeps counting.

use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::seat_caps::{self, Rule};

/// What the number in the amount field counts.
#[allow(dead_code)] // no listed tool uses it yet; see MONEY_TOOLS
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Cents,
    Dollars,
}

/// How the tool's schema says the money is US dollars.
#[allow(dead_code)] // no listed tool uses it yet; see MONEY_TOOLS
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Currency {
    /// The schema allows only USD, and there is no field to say otherwise.
    OnlyUsd,
    /// This field must be present and say `USD`.
    Field(&'static str),
}

/// A connector tool that spends money and says how much in its own input.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MoneyTool {
    /// The connector service, the part of the action id before the dot (`square`). Clients get
    /// [`catalog_app`] instead.
    pub app: &'static str,
    /// The action without its service (`create_payout`).
    pub tool: &'static str,
    /// The top-level input field with the amount.
    pub amount: &'static str,
    pub unit: Unit,
    pub currency: Currency,
}

/// Empty on purpose (2026-12-26). No action in `services/open-connector/src/providers` both spends
/// money and states the amount with a fixed unit and currency in its input schema. Brex is read
/// only, `square.create_payment_link` asks a customer to pay and moves nothing, and the payout and
/// refund actions elsewhere take their currency from the account. Until a tool is listed, a
/// `limit` cap asks before every write. To add one, quote its input schema in the change.
pub(crate) const MONEY_TOOLS: &[MoneyTool] = &[];

/// The id the app catalog lists a connector service under (some differ): clients look the app's
/// name up by it.
pub(crate) fn catalog_app(service: &str) -> String {
    crate::open_connector_proxy::allternit_id(service).unwrap_or_else(|| service.to_string())
}

pub(crate) fn find(app: &str, tool: &str) -> Option<&'static MoneyTool> {
    MONEY_TOOLS.iter().find(|t| t.app == app && t.tool == tool)
}

/// The amount of one call in US cents. `None` (missing, zero, negative, not a plain number, a
/// fraction of a cent, too large, not USD) = ask.
pub(crate) fn cents(tool: &MoneyTool, input: &Value) -> Option<i64> {
    if let Currency::Field(name) = tool.currency {
        if !input.get(name)?.as_str()?.trim().eq_ignore_ascii_case("usd") {
            return None;
        }
    }
    let Value::Number(n) = input.get(tool.amount)? else { return None };
    let amount = match tool.unit {
        Unit::Cents => n.as_i64()?,
        Unit::Dollars => dollars_to_cents(&n.to_string())?,
    };
    (amount > 0).then_some(amount)
}

/// `"12.5"` → 1250, from the digits, never by float math. `None` for a sign, an exponent, more
/// than two decimals, or an amount past `i64`.
pub(crate) fn dollars_to_cents(text: &str) -> Option<i64> {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    // serde_json writes 5.0 for a whole float: zeros past the cents are fine.
    let frac = frac.trim_end_matches('0');
    if whole.is_empty() || !digits(whole) || !digits(frac) || frac.len() > 2 {
        return None;
    }
    let frac: i64 = format!("{frac:0<2}").parse().ok()?;
    whole.parse::<i64>().ok()?.checked_mul(100)?.checked_add(frac)
}

/// The UTC day a spend counts on (the same day `autonomy` uses).
fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

/// What the bot spent on its own today, reservations with an unknown outcome included.
pub(crate) fn spent_today(conn: &Connection, bot_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) FROM bot_seat_spends WHERE bot_id = ?1 AND day = ?2 AND state <> 'released'",
        params![bot_id, today()],
        |r| r.get(0),
    )
}

/// Reserve `amount` for one call if the bot's cap allows it: the reservation's id, or `None` = ask.
/// The cap is read inside the transaction, so one tightened a moment ago already counts.
pub(crate) fn reserve(conn: &Connection, owner: &str, bot_id: &str, app: &str, tool: &str, amount: i64) -> rusqlite::Result<Option<String>> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let Some(Rule::Limit { item, day }) = seat_caps::effective(&tx, bot_id).and_then(|c| c.rule) else { return Ok(None) };
    if amount <= 0 || amount > item {
        return Ok(None);
    }
    let Some(total) = spent_today(&tx, bot_id)?.checked_add(amount) else { return Ok(None) };
    if day.is_some_and(|d| total > d) {
        return Ok(None);
    }
    let id = crate::agent_gateway_routes::id("spd");
    tx.execute(
        "INSERT INTO bot_seat_spends (id, owner, bot_id, app, tool, amount_cents, day, state, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,'held',?8)",
        params![id, owner, bot_id, app, tool, amount, today(), crate::agent_gateway_routes::now()],
    )?;
    tx.commit()?;
    Ok(Some(id))
}

/// How a call that held a reservation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done,
    /// It never ran: the money is free again.
    Failed,
    /// Nobody knows: it keeps counting.
    Unknown,
}

pub(crate) fn settle(conn: &Connection, id: &str, outcome: Outcome) -> rusqlite::Result<()> {
    let state = match outcome {
        Outcome::Done => "spent",
        Outcome::Failed => "released",
        Outcome::Unknown => return Ok(()),
    };
    conn.execute(
        "UPDATE bot_seat_spends SET state = ?2, settled_at = ?3 WHERE id = ?1 AND state = 'held'",
        params![id, state, crate::agent_gateway_routes::now()],
    )?;
    Ok(())
}

/// Reserve for one connector action, when it is a listed money tool with a readable amount.
pub(crate) fn reserve_call(conn: &Connection, owner: &str, bot_id: &str, app: &str, tool: &str, input: &Value) -> rusqlite::Result<Option<String>> {
    match find(app, tool).and_then(|t| cents(t, input)) {
        Some(amount) => reserve(conn, owner, bot_id, app, tool, amount),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    async fn state(rule: (&str, Option<i64>, Option<i64>)) -> Arc<crate::AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-seatmoney-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        st.db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO bot_seat_caps (bot_id, owner, mode, per_item_cents, per_day_cents, version, created_at, updated_at) VALUES ('bot-1','user-a',?1,?2,?3,1,'t','t')",
                params![rule.0, rule.1, rule.2],
            )
            .unwrap();
        st
    }

    #[test]
    fn clients_get_the_id_the_app_catalog_uses() {
        assert_eq!(catalog_app("agent_mail"), "agent-mail");
        assert_eq!(catalog_app("square"), "square");
    }

    #[test]
    fn an_amount_that_cannot_be_read_asks() {
        let cents_tool = MoneyTool { app: "x", tool: "pay", amount: "amount", unit: Unit::Cents, currency: Currency::Field("currency") };
        let read = |v: Value| cents(&cents_tool, &v);
        assert_eq!(read(json!({ "amount": 1250, "currency": "USD" })), Some(1250));
        for bad in [
            json!({ "currency": "USD" }),
            json!({ "amount": null, "currency": "USD" }),
            json!({ "amount": -5, "currency": "USD" }),
            json!({ "amount": 0, "currency": "USD" }),
            json!({ "amount": "1250", "currency": "USD" }),
            json!({ "amount": 12.5, "currency": "USD" }),
            json!({ "amount": u64::MAX, "currency": "USD" }),
            json!({ "amount": 1250 }),
            json!({ "amount": 1250, "currency": "EUR" }),
        ] {
            assert_eq!(read(bad.clone()), None, "{bad}");
        }
        let dollars = MoneyTool { app: "x", tool: "pay", amount: "usd", unit: Unit::Dollars, currency: Currency::OnlyUsd };
        let read = |v: Value| cents(&dollars, &json!({ "usd": v }));
        assert_eq!(read(json!(12.5)), Some(1250));
        assert_eq!(read(json!(5.0)), Some(500));
        assert_eq!(read(json!(19.99)), Some(1999));
        for bad in [json!(-1), json!(0), json!(0.001), json!(1e300), json!(i64::MAX), json!("12"), json!({})] {
            assert_eq!(read(bad.clone()), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn parallel_spends_allow_exactly_what_the_day_allows() {
        let st = state(("limit", Some(1000), Some(5000))).await;
        let threads: Vec<_> = (0..12)
            .map(|_| {
                let db = st.db.clone();
                std::thread::spawn(move || {
                    // Another writer holding the lock past the busy timeout is an error (= ask); try again.
                    for _ in 0..50 {
                        if let Ok(r) = reserve(&db.connect().unwrap(), "user-a", "bot-1", "x", "pay", 1000) {
                            return r;
                        }
                    }
                    panic!("the database stayed locked");
                })
            })
            .collect();
        let ids: Vec<String> = threads.into_iter().filter_map(|t| t.join().unwrap()).collect();
        assert_eq!(ids.len(), 5, "$50 a day at $10 each is five");
        let conn = st.db.connect().unwrap();
        assert_eq!(spent_today(&conn, "bot-1").unwrap(), 5000);

        // An unknown outcome keeps counting; a known failure gives the money back once.
        settle(&conn, &ids[0], Outcome::Unknown).unwrap();
        settle(&conn, &ids[1], Outcome::Done).unwrap();
        settle(&conn, &ids[1], Outcome::Failed).unwrap();
        assert!(reserve(&conn, "user-a", "bot-1", "x", "pay", 1).unwrap().is_none());
        settle(&conn, &ids[2], Outcome::Failed).unwrap();
        assert_eq!(spent_today(&conn, "bot-1").unwrap(), 4000);
        assert!(reserve(&conn, "user-a", "bot-1", "x", "pay", 1000).unwrap().is_some());
        assert!(reserve(&conn, "user-a", "bot-1", "x", "pay", 1000).unwrap().is_none());
    }

    #[tokio::test]
    async fn no_item_amount_an_ask_cap_and_an_unlisted_tool_all_ask() {
        for rule in [("limit", None, None), ("limit", Some(0), None), ("ask", None, None), ("limit", Some(100), Some(0))] {
            let st = state(rule).await;
            let conn = st.db.connect().unwrap();
            assert!(reserve(&conn, "user-a", "bot-1", "x", "pay", 1).unwrap().is_none(), "{rule:?}");
        }
        let st = state(("limit", Some(1000), None)).await;
        let conn = st.db.connect().unwrap();
        assert!(reserve(&conn, "user-a", "bot-1", "x", "pay", 1001).unwrap().is_none(), "over the item limit");
        assert!(reserve(&conn, "user-a", "bot-1", "x", "pay", 1000).unwrap().is_some());
        let link = json!({ "amount_cents": 100, "currency": "USD" });
        assert!(reserve_call(&conn, "user-a", "bot-1", "square", "create_payment_link", &link).unwrap().is_none());
        assert!(reserve(&conn, "user-a", "bot-none", "x", "pay", 1).unwrap().is_none(), "no cap: nothing to reserve against");
    }
}
