//! Public survey pages (contract §10). No sign-in: the HMAC token in `?t=`
//! names the person and the survey (`services::product_activity::survey_token`,
//! payload `<user_id>:<survey_id>`).
//!
//! - `GET /api/v1/survey/:survey_id?t=` renders the questions as a plain HTML
//!   form in the email look (types: `multi`, `scale_1_5`, `text`, `yes_no`;
//!   `scale` is read as `scale_1_5`), filled with the person's earlier answers.
//! - `POST` the same path (form body) stores the answers, one row per person
//!   per survey; a second POST updates it. Only an `open` survey takes answers.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;

use crate::services::product_activity as activity;
use crate::ApiState;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v1/survey/:survey_id", get(survey_page).post(submit_survey))
}

const MAX_TEXT: usize = 2000;

#[derive(Debug, Deserialize)]
struct TokenQuery {
    #[serde(default)]
    t: Option<String>,
}

fn esc(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// A page in the email look (cream background, ink text, the wordmark).
fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title>\
         <style>body{{margin:0;background:#FDF8F3;color:#1A1A1A;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif;line-height:1.5}}\
         main{{max-width:520px;margin:0 auto;padding:28px 16px 48px}}h1{{font-size:26px;line-height:32px;margin:8px 0 12px}}\
         fieldset{{border:0;margin:0 0 18px;padding:16px 18px;background:#F3ECE3;border-radius:12px}}\
         legend{{float:left;width:100%;padding:0 0 8px;font-weight:600}}label{{display:block;padding:4px 0}}\
         .scale label{{display:inline-block;margin-right:14px}}textarea{{width:100%;box-sizing:border-box;min-height:84px;font:inherit;padding:8px;border:1px solid #D9CFC3;border-radius:8px;background:#fff}}\
         button{{font:inherit;font-weight:600;padding:13px 22px;border-radius:8px;border:0;background:#1A1A1A;color:#FDF8F3;cursor:pointer}}\
         .muted{{color:#6B6560;font-size:14px}}.error{{color:#A3341F;font-weight:600}}</style></head>\
         <body><main><img src=\"https://allternit.com/email/wordmark.png\" width=\"200\" alt=\"A://TERNIT\" style=\"display:block;width:200px;height:auto;margin:4px 0 18px\">\
         <h1>{title}</h1>{body}</main></body></html>",
        title = esc(title),
    );
    (status, Html(html)).into_response()
}

fn bad_link() -> Response {
    page(
        StatusCode::BAD_REQUEST,
        "This link is not valid",
        "<p>Open the newest email from Allternit and use its survey link.</p>",
    )
}

/// The user the token names, only when it was signed for this survey.
fn token_user(query: &TokenQuery, survey_id: &str) -> Result<String, Response> {
    let Some(secret) = activity::unsubscribe_secret() else {
        return Err(page(StatusCode::SERVICE_UNAVAILABLE, "This survey is not available", "<p>Please try again later.</p>"));
    };
    match query.t.as_deref().and_then(|t| activity::verify_survey_token(&secret, t)) {
        Some((user_id, token_survey)) if token_survey == survey_id => Ok(user_id),
        _ => Err(bad_link()),
    }
}

async fn load_survey(state: &ApiState, survey_id: &str) -> Result<Option<(String, Vec<Value>, String)>, sqlx::Error> {
    let row: Option<(String, Value, String)> = sqlx::query_as("SELECT title, questions, status FROM surveys WHERE id = $1")
        .bind(survey_id)
        .fetch_optional(&state.db)
        .await?;
    Ok(row.map(|(title, questions, status)| (title, questions.as_array().cloned().unwrap_or_default(), status)))
}

fn kind_of(q: &Value) -> &str {
    match q["type"].as_str().unwrap_or_default() {
        "scale" => "scale_1_5",
        other => other,
    }
}

fn optional(q: &Value) -> bool {
    q["optional"].as_bool().unwrap_or(false)
}

fn checked(on: bool) -> &'static str {
    if on {
        " checked"
    } else {
        ""
    }
}

/// The form for `questions`, prefilled from `answers`.
pub fn render_form(survey_id: &str, token: &str, questions: &[Value], answers: &Value, error: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(error) = error {
        out.push_str(&format!("<p class=\"error\">{}</p>", esc(error)));
    }
    out.push_str(&format!(
        "<form method=\"post\" action=\"/api/v1/survey/{}?t={}\">",
        esc(survey_id),
        esc(token)
    ));
    for (n, q) in questions.iter().enumerate() {
        let id = q["id"].as_str().unwrap_or_default();
        let name = format!("q_{id}");
        let text = q["text"].as_str().unwrap_or_default();
        let hint = if optional(q) { " <span class=\"muted\">(optional)</span>" } else { "" };
        let previous = &answers[id];
        out.push_str(&format!("<fieldset><legend>{}. {}{hint}</legend>", n + 1, esc(text)));
        match kind_of(q) {
            "multi" => {
                out.push_str("<p class=\"muted\" style=\"margin:0 0 4px\">Pick any.</p>");
                for option in q["options"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let on = previous.as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(option)));
                    out.push_str(&format!(
                        "<label><input type=\"checkbox\" name=\"{}\" value=\"{}\"{}> {}</label>",
                        esc(&name),
                        esc(option),
                        checked(on),
                        esc(option)
                    ));
                }
            }
            "scale_1_5" => {
                out.push_str("<div class=\"scale\">");
                for v in 1..=5 {
                    out.push_str(&format!(
                        "<label><input type=\"radio\" name=\"{}\" value=\"{v}\"{}> {v}</label>",
                        esc(&name),
                        checked(previous.as_i64() == Some(v))
                    ));
                }
                out.push_str("</div><p class=\"muted\" style=\"margin:4px 0 0\">1 = not well, 5 = very well</p>");
            }
            "yes_no" => {
                for (value, label, on) in [("yes", "Yes", previous.as_bool() == Some(true)), ("no", "No", previous.as_bool() == Some(false))] {
                    out.push_str(&format!(
                        "<label><input type=\"radio\" name=\"{}\" value=\"{value}\"{}> {label}</label>",
                        esc(&name),
                        checked(on)
                    ));
                }
            }
            _ => {
                out.push_str(&format!(
                    "<textarea name=\"{}\" maxlength=\"{MAX_TEXT}\">{}</textarea>",
                    esc(&name),
                    esc(previous.as_str().unwrap_or_default())
                ));
            }
        }
        out.push_str("</fieldset>");
    }
    out.push_str("<button type=\"submit\">Send my answers</button></form>");
    out
}

/// Answers from a form body, kept only where they fit the question. `Err`
/// names the first required question left empty.
pub fn parse_answers(questions: &[Value], body: &[u8]) -> Result<Map<String, Value>, (Map<String, Value>, String)> {
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(body).into_owned().collect();
    let values = |name: &str| pairs.iter().filter(|(k, _)| k == name).map(|(_, v)| v.trim().to_string()).collect::<Vec<_>>();
    let mut answers = Map::new();
    let mut missing: Option<String> = None;
    for q in questions {
        let id = q["id"].as_str().unwrap_or_default();
        let given = values(&format!("q_{id}"));
        let answer = match kind_of(q) {
            "multi" => {
                let options: Vec<&str> = q["options"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let picked: Vec<Value> = options
                    .iter()
                    .filter(|o| given.iter().any(|g| g == *o))
                    .map(|o| Value::String(o.to_string()))
                    .collect();
                (!picked.is_empty()).then_some(Value::Array(picked))
            }
            "scale_1_5" => given.first().and_then(|v| v.parse::<i64>().ok()).filter(|v| (1..=5).contains(v)).map(Value::from),
            "yes_no" => match given.first().map(String::as_str) {
                Some("yes") => Some(Value::Bool(true)),
                Some("no") => Some(Value::Bool(false)),
                _ => None,
            },
            _ => given
                .first()
                .filter(|v| !v.is_empty())
                .map(|v| Value::String(v.chars().take(MAX_TEXT).collect())),
        };
        match answer {
            Some(answer) => {
                answers.insert(id.to_string(), answer);
            }
            None if !optional(q) && missing.is_none() => {
                missing = Some(format!("Please answer question: {}", q["text"].as_str().unwrap_or(id)));
            }
            None => {}
        }
    }
    match missing {
        Some(message) => Err((answers, message)),
        None => Ok(answers),
    }
}

async fn survey_page(
    State(state): State<Arc<ApiState>>,
    Path(survey_id): Path<String>,
    Query(query): Query<TokenQuery>,
) -> Response {
    let user_id = match token_user(&query, &survey_id) {
        Ok(user_id) => user_id,
        Err(page) => return page,
    };
    let survey = match load_survey(&state, &survey_id).await {
        Ok(Some(survey)) => survey,
        Ok(None) => return page(StatusCode::NOT_FOUND, "Survey not found", "<p>This survey does not exist.</p>"),
        Err(error) => {
            tracing::error!("survey page: {}", error);
            return page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "<p>Please try the link again.</p>");
        }
    };
    let (title, questions, status) = survey;
    if status != "open" {
        return page(StatusCode::OK, &title, "<p>This survey is not taking answers right now. Thank you for looking.</p>");
    }
    let previous: Value = sqlx::query_as::<_, (Value,)>("SELECT answers FROM survey_responses WHERE survey_id = $1 AND user_id = $2")
        .bind(&survey_id)
        .bind(&user_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .map(|(a,)| a)
        .unwrap_or_else(|| json!({}));
    // Verified, so the token holds only base64url and '.'.
    let token = query.t.as_deref().unwrap_or_default().trim();
    let intro = format!("<p class=\"muted\">{} questions, about 2 minutes. Your answers go to the Allternit team only.</p>", questions.len());
    page(StatusCode::OK, &title, &format!("{intro}{}", render_form(&survey_id, token, &questions, &previous, None)))
}

async fn submit_survey(
    State(state): State<Arc<ApiState>>,
    Path(survey_id): Path<String>,
    Query(query): Query<TokenQuery>,
    body: Bytes,
) -> Response {
    let user_id = match token_user(&query, &survey_id) {
        Ok(user_id) => user_id,
        Err(page) => return page,
    };
    let (title, questions, status) = match load_survey(&state, &survey_id).await {
        Ok(Some(survey)) => survey,
        Ok(None) => return page(StatusCode::NOT_FOUND, "Survey not found", "<p>This survey does not exist.</p>"),
        Err(error) => {
            tracing::error!("survey submit: {}", error);
            return page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "<p>Please try again.</p>");
        }
    };
    if status != "open" {
        return page(StatusCode::CONFLICT, &title, "<p>This survey is not taking answers right now.</p>");
    }
    let answers = match parse_answers(&questions, &body) {
        Ok(answers) => answers,
        Err((partial, message)) => {
            let token = query.t.as_deref().unwrap_or_default().trim();
            let form = render_form(&survey_id, token, &questions, &Value::Object(partial), Some(&message));
            return page(StatusCode::BAD_REQUEST, &title, &form);
        }
    };
    let stored = sqlx::query(
        "INSERT INTO survey_responses (survey_id, user_id, answers) VALUES ($1, $2, $3) \
         ON CONFLICT (survey_id, user_id) DO UPDATE SET answers = EXCLUDED.answers, created_at = now()",
    )
    .bind(&survey_id)
    .bind(&user_id)
    .bind(Value::Object(answers))
    .execute(&state.db)
    .await;
    match stored {
        Ok(_) => page(
            StatusCode::OK,
            "Thank you",
            "<p>We got your answers. You can open the link again to change them.</p>",
        ),
        Err(error) => {
            tracing::error!("survey submit: {}", error);
            page(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "<p>Please try again.</p>")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const SECRET: &str = "test-survey-secret";

    async fn setup() -> Arc<ApiState> {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS customer_emails (id bigserial PRIMARY KEY, user_id text NOT NULL, kind text NOT NULL, ref text NOT NULL DEFAULT '', status text NOT NULL)")
            .execute(&state.db)
            .await
            .unwrap();
        for sql in [
            include_str!("../../migrations_pg/176_product_activity.sql"),
            include_str!("../../migrations_pg/177_thanks_survey_seed.sql"),
        ] {
            sqlx::raw_sql(&sql.replace("public.", "")).execute(&state.db).await.expect("migration");
        }
        sqlx::query("UPDATE surveys SET status = 'open' WHERE id = 'thanks-2026-12'").execute(&state.db).await.unwrap();
        state
    }

    async fn send(state: &Arc<ApiState>, method: &str, survey: &str, token: &str, form: &str) -> (StatusCode, String) {
        let req = axum::http::Request::builder()
            .method(method)
            .uri(format!("/api/v1/survey/{survey}?t={token}"))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from(form.to_string()))
            .unwrap();
        let res = routes().with_state(state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        (status, String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
    }

    async fn stored(state: &Arc<ApiState>, user: &str) -> Option<Value> {
        sqlx::query_as::<_, (Value,)>("SELECT answers FROM survey_responses WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&state.db)
            .await
            .unwrap()
            .map(|(a,)| a)
    }

    const FULL: &str = "q_signed_up_to=coding+with+Gizzi&q_signed_up_to=a+cloud+computer&q_signed_up_to=%3Cscript%3E\
        &q_how_its_going=4&q_in_the_way=&q_build_next=Linux+app&q_may_email=yes";

    #[tokio::test]
    #[serial_test::serial]
    async fn a_token_for_another_person_survey_or_secret_is_refused() {
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, SECRET);
        let state = setup().await;
        let other_survey = activity::survey_token(SECRET, "u_s", "some-other-survey");
        let forged = activity::survey_token("not-the-secret", "u_s", "thanks-2026-12");
        let unsubscribe = activity::unsubscribe_token(SECRET, "u_s");
        for token in [other_survey, forged, unsubscribe, "garbage".to_string()] {
            let (status, _) = send(&state, "POST", "thanks-2026-12", &token, FULL).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
        assert_eq!(stored(&state, "u_s").await, None);
        std::env::remove_var(activity::UNSUBSCRIBE_SECRET_ENV);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn answers_are_stored_once_per_person_and_a_second_post_updates() {
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, SECRET);
        let state = setup().await;
        let token = activity::survey_token(SECRET, "u_s", "thanks-2026-12");

        let (status, html) = send(&state, "GET", "thanks-2026-12", &token, "").await;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("What did you sign up to do?") && html.contains("type=\"checkbox\""));

        let (status, _) = send(&state, "POST", "thanks-2026-12", &token, FULL).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            stored(&state, "u_s").await.unwrap(),
            json!({ "signed_up_to": ["coding with Gizzi", "a cloud computer"], "how_its_going": 4,
                    "build_next": "Linux app", "may_email": true })
        );

        // A required question left out: 400 with the form again, nothing changed.
        let (status, html) = send(&state, "POST", "thanks-2026-12", &token, "q_how_its_going=2").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(html.contains("Please answer question: What did you sign up to do?"));
        assert_eq!(stored(&state, "u_s").await.unwrap()["how_its_going"], 4);

        let (status, _) = send(&state, "POST", "thanks-2026-12", &token, &FULL.replace("q_how_its_going=4", "q_how_its_going=5")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stored(&state, "u_s").await.unwrap()["how_its_going"], 5);
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*)::bigint FROM survey_responses").fetch_one(&state.db).await.unwrap();
        assert_eq!(n, 1);

        // The form shows earlier answers, escaped.
        let (_, html) = send(&state, "GET", "thanks-2026-12", &token, "").await;
        assert!(html.contains("value=\"5\" checked"));
        assert!(!html.contains("<script>"));
        std::env::remove_var(activity::UNSUBSCRIBE_SECRET_ENV);
    }
}
