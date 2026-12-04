//! Customer lifecycle emails, sent from our own mail server.
//!
//! Three emails, wording approved by Eoj (2026-10-01):
//! - **welcome** when someone signs up (Clerk `user.created` webhook),
//! - **plan_started** when a Stripe subscription first turns active,
//! - **computer_ready** when their paid cloud computer first pairs.
//!
//! cloud-api runs on the mail host, so mail goes through the local Postfix
//! (`/usr/sbin/sendmail`), whose amavis DKIM-signs `news.allternit.com`.
//! Every email is claimed first in `customer_emails` (UNIQUE user, kind,
//! ref), so webhook redeliveries never send twice; the row also feeds the
//! admin Customers page and the daily summary.
//!
//! Sending is on when `ALLTERNIT_CUSTOMER_EMAILS=1`. The team notes (new
//! sign-up, new paying customer) go out through [`super::ops_alert`] either way.
//!
//! Platform spend alerts ([`spend_alert_email`]) go to an org's
//! `spend_alert_email` (console Security page) when a project crosses 50, 80
//! or 100% of its monthly cap. They need `ALLTERNIT_CUSTOMER_EMAILS=1` AND
//! `PLATFORM_SPEND_ALERT_EMAILS=1` (both Eoj gates); otherwise the alert is
//! only recorded (`platform_spend_alerts`, the `usage.threshold` webhook).
//! They are not claimed in `customer_emails` (whose rows are per Clerk user):
//! the `platform_spend_alerts` insert already makes each one fire once.
//!
//! Credit computer notices ([`notify_credit`]: about a day / 2 hours of
//! runway left, stopped at $0, deletion coming) are recorded in
//! `customer_emails` with status `queued` and not sent, unless
//! `ALLTERNIT_CREDIT_COMPUTER_EMAILS=1` and [`enabled`]. Their copy is a
//! draft in Register 1 that Eoj has not approved yet.

use std::process::Stdio;

use sqlx::PgPool;
use tokio::io::AsyncWriteExt;

const ENV_ENABLED: &str = "ALLTERNIT_CUSTOMER_EMAILS";
const ENV_FROM: &str = "ALLTERNIT_EMAIL_FROM";
const ENV_REPLY_TO: &str = "ALLTERNIT_EMAIL_REPLY_TO";
const ENV_SENDMAIL: &str = "ALLTERNIT_SENDMAIL";
const DEFAULT_FROM_NAME: &str = "Allternit";
const DEFAULT_FROM_ADDRESS: &str = "hello@news.allternit.com";
const DEFAULT_REPLY_TO: &str = "hello@allternit.com";
const DEFAULT_SENDMAIL: &str = "/usr/sbin/sendmail";

pub fn enabled() -> bool {
    matches!(std::env::var(ENV_ENABLED).as_deref(), Ok("1") | Ok("true"))
}

const ENV_SPEND_ALERTS: &str = "PLATFORM_SPEND_ALERT_EMAILS";

/// Spend alert emails need this switch and [`enabled`].
pub fn spend_alert_emails_enabled() -> bool {
    enabled() && matches!(std::env::var(ENV_SPEND_ALERTS).as_deref(), Ok("1") | Ok("true"))
}

/// Who an email goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub email: String,
    pub first_name: Option<String>,
}

/// A rendered email: plain text plus the branded HTML version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    pub subject: String,
    pub body: String,
    pub html: String,
}

const ENV_ASSETS: &str = "ALLTERNIT_EMAIL_ASSETS";
const DEFAULT_ASSETS: &str = "https://allternit.com/email";
const INK: &str = "#1A1A1A";
const CORAL: &str = "#E07A5F";
const CREAM: &str = "#FDF8F3";
const CARD: &str = "#F3ECE3";
const MUTED: &str = "#6B6560";
const FONT: &str = "-apple-system,BlinkMacSystemFont,'Segoe UI',Helvetica,Arial,sans-serif";

fn assets() -> String {
    std::env::var(ENV_ASSETS).unwrap_or_else(|_| DEFAULT_ASSETS.to_string()).trim_end_matches('/').to_string()
}

fn first_name(recipient: &Recipient) -> Option<&str> {
    recipient.first_name.as_deref().map(str::trim).filter(|name| !name.is_empty())
}

fn greeting(recipient: &Recipient) -> String {
    match first_name(recipient) {
        Some(name) => format!("Hi {name},"),
        None => "Hi,".to_string(),
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// HTML building blocks. All text passed in is plain text and gets escaped.
mod html {
    use super::*;

    pub fn heading(text: &str) -> String {
        format!(
            r#"<tr><td style="padding:8px 0 4px;font-family:{FONT};font-size:26px;line-height:32px;font-weight:700;color:{INK};">{}</td></tr>"#,
            escape(text)
        )
    }

    pub fn paragraph(text: &str) -> String {
        format!(
            r#"<tr><td style="padding:10px 0;font-family:{FONT};font-size:16px;line-height:24px;color:{INK};">{}</td></tr>"#,
            escape(text)
        )
    }

    pub fn bullets(items: &[&str]) -> String {
        let rows: String = items
            .iter()
            .map(|item| {
                format!(
                    r#"<tr><td width="18" valign="top" style="padding:4px 0;"><div style="width:8px;height:8px;margin-top:8px;background:{CORAL};border-radius:2px;"></div></td><td style="padding:4px 0;font-family:{FONT};font-size:16px;line-height:24px;color:{INK};">{}</td></tr>"#,
                    escape(item)
                )
            })
            .collect();
        format!(r#"<tr><td style="padding:6px 0;"><table role="presentation" cellpadding="0" cellspacing="0" border="0">{rows}</table></td></tr>"#)
    }

    pub fn button(label: &str, href: &str) -> String {
        format!(
            r#"<tr><td style="padding:18px 0 8px;"><a href="{}" style="display:inline-block;background:{INK};color:{CREAM};font-family:{FONT};font-size:15px;font-weight:600;text-decoration:none;padding:13px 22px;border-radius:8px;">{}</a></td></tr>"#,
            escape(href),
            escape(label)
        )
    }

    /// A paragraph whose inner HTML is already escaped (Markdown output).
    pub fn paragraph_html(inner: &str) -> String {
        format!(r#"<tr><td style="padding:10px 0;font-family:{FONT};font-size:16px;line-height:24px;color:{INK};">{inner}</td></tr>"#)
    }

    /// [`bullets`] whose items are already escaped HTML (Markdown output).
    pub fn bullets_html(items: &[String]) -> String {
        let rows: String = items
            .iter()
            .map(|item| {
                format!(
                    r#"<tr><td width="18" valign="top" style="padding:4px 0;"><div style="width:8px;height:8px;margin-top:8px;background:{CORAL};border-radius:2px;"></div></td><td style="padding:4px 0;font-family:{FONT};font-size:16px;line-height:24px;color:{INK};">{item}</td></tr>"#
                )
            })
            .collect();
        format!(r#"<tr><td style="padding:6px 0;"><table role="presentation" cellpadding="0" cellspacing="0" border="0">{rows}</table></td></tr>"#)
    }

    /// The tips/newsletter footer line with the one-click unsubscribe link
    /// (contract §6).
    pub fn unsubscribe_footer(reason: &str, unsubscribe_url: &str) -> String {
        format!(
            r#"<tr><td style="padding:18px 0 4px;font-family:{FONT};font-size:12px;line-height:18px;color:{MUTED};">{} <a href="{}" style="color:{MUTED};">Unsubscribe</a></td></tr>"#,
            escape(reason),
            escape(unsubscribe_url)
        )
    }

    /// A beige card with rows of label/value.
    pub fn facts_card(title: &str, rows: &[(&str, String)]) -> String {
        let body: String = rows
            .iter()
            .map(|(label, value)| {
                format!(
                    r#"<tr><td style="padding:7px 0;font-family:{FONT};font-size:14px;color:{MUTED};">{}</td><td align="right" style="padding:7px 0;font-family:{FONT};font-size:14px;font-weight:600;color:{INK};">{}</td></tr>"#,
                    escape(label),
                    escape(value)
                )
            })
            .collect();
        format!(
            r#"<tr><td style="padding:14px 0;"><table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="background:{CARD};border-radius:12px;"><tr><td style="padding:18px 20px;"><div style="font-family:{FONT};font-size:11px;letter-spacing:1.6px;font-weight:700;color:{CORAL};text-transform:uppercase;padding-bottom:6px;">{}</div><table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0">{body}</table></td></tr></table></td></tr>"#,
            escape(title)
        )
    }

    /// A clickable image card with a caption.
    pub fn image_card(image: &str, alt: &str, href: &str, title: &str, caption: &str) -> String {
        format!(
            r#"<tr><td style="padding:14px 0;"><table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="background:{CARD};border-radius:12px;overflow:hidden;"><tr><td><a href="{href}"><img src="{image}" width="520" alt="{alt}" style="display:block;width:100%;max-width:520px;height:auto;border:0;border-radius:12px 12px 0 0;"></a></td></tr><tr><td style="padding:14px 20px 18px;"><div style="font-family:{FONT};font-size:16px;font-weight:700;color:{INK};">{title}</div><div style="padding-top:4px;font-family:{FONT};font-size:14px;line-height:21px;color:{MUTED};">{caption}</div></td></tr></table></td></tr>"#,
            href = escape(href),
            image = escape(image),
            alt = escape(alt),
            title = escape(title),
            caption = escape(caption),
        )
    }

    pub fn layout(preheader: &str, rows: &[String]) -> String {
        let assets = assets();
        format!(
            r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light"><title>Allternit</title></head><body style="margin:0;padding:0;background:{CREAM};"><div style="display:none;max-height:0;overflow:hidden;opacity:0;">{preheader}</div><table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="background:{CREAM};"><tr><td align="center" style="padding:28px 16px;"><table role="presentation" width="100%" cellpadding="0" cellspacing="0" border="0" style="max-width:520px;"><tr><td style="padding:4px 0 22px;"><a href="https://allternit.com"><img src="{assets}/wordmark.png" width="200" alt="A://TERNIT" style="display:block;width:200px;height:auto;border:0;"></a></td></tr>{rows}<tr><td style="padding:28px 0 0;border-top:1px solid #E6DDD2;font-family:{FONT};font-size:13px;line-height:20px;color:{MUTED};">Questions? Reply to this email and a person will answer.<br><a href="https://allternit.com" style="color:{MUTED};">allternit.com</a> &middot; <a href="https://ai.allternit.com" style="color:{MUTED};">ai.allternit.com</a> &middot; <a href="https://allternit.com/download" style="color:{MUTED};">Download</a></td></tr></table></td></tr></table></body></html>"#,
            preheader = escape(preheader),
            rows = rows.concat(),
        )
    }

    /// This month's featured film (see [`feature_for`]).
    pub fn feature_card(now: chrono::DateTime<chrono::Utc>) -> String {
        let feature = feature_for(now);
        image_card(
            &format!("{}/feature-{}.jpg", assets(), feature.id),
            &format!("Play: {}", feature.title),
            "https://allternit.com",
            feature.title,
            feature.caption,
        )
    }

    /// m.allternit.com on an iPhone; welcome email only.
    pub fn phone_card() -> String {
        image_card(
            &format!("{}/phone.jpg", assets()),
            "Allternit running on an iPhone, and Add to Home Screen",
            "https://m.allternit.com",
            "Use Allternit on your phone",
            "Open m.allternit.com in Safari, tap Share, then Add to Home Screen. On a computer, get the Desktop app at allternit.com/download.",
        )
    }
}

/// A film featured in the emails; one per month, in this order.
pub struct Feature {
    pub id: &'static str,
    pub title: &'static str,
    pub caption: &'static str,
}

/// Captions are the allternit.com film blurbs. Images are
/// `{assets}/feature-{id}.jpg` (the film poster with a play button).
pub const FEATURES: &[Feature] = &[
    Feature { id: "montage", title: "See what Allternit does", caption: "A short look at chat, agents, artifacts and code in Allternit." },
    Feature { id: "artifacts", title: "Artifacts", caption: "Ask for a site or a deck and open what comes back." },
    Feature { id: "gizzi-code", title: "Gizzi Code", caption: "The coding agent in your terminal." },
    Feature { id: "mcp-apps", title: "MCP Apps", caption: "Connect the services your agents work in." },
    Feature { id: "bots-threads", title: "Bots and Threads", caption: "Bot Mode became threads. Here is what changed." },
    Feature { id: "agency-kernel", title: "Agency Kernel", caption: "Rules, contracts and decisions for a team of agents." },
];

/// The feature for `now`'s month: October 2026 is the first, then one a month.
pub fn feature_for(now: chrono::DateTime<chrono::Utc>) -> &'static Feature {
    use chrono::Datelike;
    let months = i64::from(now.year()) * 12 + i64::from(now.month0()) - (2026 * 12 + 9);
    &FEATURES[months.rem_euclid(FEATURES.len() as i64) as usize]
}

pub fn welcome_email(recipient: &Recipient) -> Email {
    let body = format!(
        "{}\n\n\
         Your Allternit account is set up. You can sign in at ai.allternit.com or in the Allternit Desktop app.\n\n\
         - Use your own models and computers for free.\n\
         - Plans and credit packs are in Settings → Billing if you want Allternit Cloud.\n\n\
         On your phone: open m.allternit.com in Safari, tap Share, then Add to Home Screen.\n\
         On a computer: download the Desktop app at allternit.com/download.\n\n\
         Questions? Reply to this email.\n\n\
         — Allternit\n",
        greeting(recipient)
    );
    let html = html::layout(
        "Your Allternit account is set up.",
        &[
            html::heading("Welcome to Allternit"),
            html::paragraph(&greeting(recipient)),
            html::paragraph("Your Allternit account is set up. You can sign in at ai.allternit.com or in the Allternit Desktop app."),
            html::bullets(&[
                "Use your own models and computers for free.",
                "Plans and credit packs are in Settings → Billing if you want Allternit Cloud.",
            ]),
            html::button("Open Allternit", "https://ai.allternit.com"),
            html::feature_card(chrono::Utc::now()),
            html::phone_card(),
        ],
    );
    Email { subject: "Welcome to Allternit".to_string(), body, html }
}

/// `plan_label` e.g. "Plus"; `monthly_credits_usd` e.g. 22.0; size from the plan.
pub fn plan_started_email(
    recipient: &Recipient,
    plan_label: &str,
    monthly_credits_usd: f64,
    cpu_cores: i64,
    memory_mb: i64,
) -> Email {
    let credits = format_usd(monthly_credits_usd);
    let memory_gb = memory_mb / 1024;
    let body = format!(
        "{}\n\n\
         Thanks for subscribing. Your plan includes ${credits} in Allternit Cloud credits each month and a cloud computer ({cpu_cores} vCPU, {memory_gb} GB).\n\n\
         We're setting up your cloud computer now. We'll email you when it's ready.\n\n\
         Manage your plan, card and invoices any time in Settings → Billing → Manage billing.\n\n\
         — Allternit\n",
        greeting(recipient),
    );
    let html = html::layout(
        &format!("Your {plan_label} plan is active. Your cloud computer is being set up."),
        &[
            html::heading(&format!("Your {plan_label} plan is active")),
            html::paragraph(&greeting(recipient)),
            html::paragraph("Thanks for subscribing. Here's what your plan includes."),
            html::facts_card(
                &format!("Allternit Cloud {plan_label}"),
                &[
                    ("Credits", format!("${credits} each month")),
                    ("Cloud computer", format!("{cpu_cores} vCPU · {memory_gb} GB")),
                    ("Status", "Setting up".to_string()),
                ],
            ),
            html::paragraph("We're setting up your cloud computer now. We'll email you when it's ready."),
            html::paragraph("Manage your plan, card and invoices any time in Settings → Billing → Manage billing."),
            html::button("Manage billing", "https://ai.allternit.com/settings/billing"),
            html::feature_card(chrono::Utc::now()),
        ],
    );
    Email { subject: format!("Your Allternit Cloud {plan_label} plan is active"), body, html }
}

pub fn computer_ready_email(recipient: &Recipient, cpu_cores: i64, memory_mb: i64) -> Email {
    let body = format!(
        "{}\n\n\
         Your Allternit cloud computer is on and signed in to your account. It shows under Computers in the app.\n\n\
         It stays on, so your agents and scheduled tasks keep running when your own computer is off.\n\n\
         — Allternit\n",
        greeting(recipient)
    );
    let html = html::layout(
        "Your Allternit cloud computer is on and signed in.",
        &[
            html::heading("Your cloud computer is ready"),
            html::paragraph(&greeting(recipient)),
            html::paragraph("Your Allternit cloud computer is on and signed in to your account. It shows under Computers in the app."),
            html::facts_card(
                "Your cloud computer",
                &[
                    ("Size", format!("{cpu_cores} vCPU · {} GB", memory_mb / 1024)),
                    ("Status", "On".to_string()),
                ],
            ),
            html::paragraph("It stays on, so your agents and scheduled tasks keep running when your own computer is off."),
            html::button("Open Allternit", "https://ai.allternit.com"),
            html::feature_card(chrono::Utc::now()),
        ],
    );
    Email { subject: "Your cloud computer is ready".to_string(), body, html }
}

/// Auto top-up could not charge the saved card; it is now off.
pub fn auto_topup_failed_email(recipient: &Recipient, amount_usd: f64, reason: &str) -> Email {
    let amount = format_usd(amount_usd);
    let body = format!(
        "{}\n\n\
         We tried to add ${amount} in Allternit Cloud credits with auto top-up, and the payment did not go through.\n\n\
         Reason: {reason}\n\n\
         Auto top-up is now off, so we won't try again. Your card was not charged for this attempt. To turn it back on, check your card and open Settings → Billing → Auto top-up.\n\n\
         — Allternit\n",
        greeting(recipient),
    );
    let html = html::layout(
        &format!("Auto top-up couldn't add ${amount} in credits and is now off."),
        &[
            html::heading("Auto top-up failed"),
            html::paragraph(&greeting(recipient)),
            html::paragraph(&format!(
                "We tried to add ${amount} in Allternit Cloud credits with auto top-up, and the payment did not go through."
            )),
            html::facts_card(
                "Auto top-up",
                &[
                    ("Amount", format!("${amount}")),
                    ("Reason", reason.to_string()),
                    ("Status", "Off".to_string()),
                ],
            ),
            html::paragraph("Auto top-up is now off, so we won't try again. Your card was not charged for this attempt. To turn it back on, check your card and open Settings → Billing → Auto top-up."),
            html::button("Open billing", "https://ai.allternit.com/settings/billing"),
        ],
    );
    Email { subject: "Auto top-up failed and is now off".to_string(), body, html }
}

const ENV_CREDIT_COMPUTER_EMAILS: &str = "ALLTERNIT_CREDIT_COMPUTER_EMAILS";

/// Credit computer notices are sent only with this switch and [`enabled`].
pub fn credit_computer_emails_enabled() -> bool {
    enabled() && matches!(std::env::var(ENV_CREDIT_COMPUTER_EMAILS).as_deref(), Ok("1") | Ok("true"))
}

/// A credit computer event worth telling the owner about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditNotice {
    /// About 24 hours of running time left on the credits.
    Low24h,
    /// About 2 hours left.
    Low2h,
    /// The credits reached $0 and the computer stopped; deleted at `delete_after`.
    Stopped { delete_after: chrono::DateTime<chrono::Utc> },
    /// Reminder that the stopped computer is deleted at `delete_after`.
    DeleteWarning { delete_after: chrono::DateTime<chrono::Utc> },
    /// A plan computer past its included hours stopped at $0. Nothing is
    /// deleted; it can run again at `resumes_at` (next month) or with credits.
    PlanHoursStopped { resumes_at: chrono::DateTime<chrono::Utc> },
}

impl CreditNotice {
    /// `customer_emails.kind` (migration 133).
    pub fn kind(&self) -> &'static str {
        match self {
            CreditNotice::Low24h => "credit_low_24h",
            CreditNotice::Low2h => "credit_low_2h",
            CreditNotice::Stopped { .. } => "credit_stopped",
            CreditNotice::DeleteWarning { .. } => "credit_delete_warning",
            CreditNotice::PlanHoursStopped { .. } => "plan_hours_stopped",
        }
    }
}

/// Credit computer notice email. DRAFT copy (Register 1), pending Eoj's
/// approval; the first lines reuse the contract's in-app strings.
pub fn credit_notice_email(recipient: &Recipient, notice: CreditNotice) -> Email {
    let date = |at: chrono::DateTime<chrono::Utc>| at.format("%B %-d, %Y").to_string();
    let (subject, lead, follow) = match notice {
        CreditNotice::Low24h => (
            "About a day of computer time left".to_string(),
            "About a day of computer time left on your credits.".to_string(),
            "Add credits to keep your hosted computer running. When the credits reach $0 the computer stops.".to_string(),
        ),
        CreditNotice::Low2h => (
            "About 2 hours of computer time left".to_string(),
            "About 2 hours of computer time left on your credits.".to_string(),
            "Add credits to keep your hosted computer running. When the credits reach $0 the computer stops.".to_string(),
        ),
        CreditNotice::Stopped { delete_after } => (
            "Your hosted computer stopped".to_string(),
            "Your credits ran out and the computer stopped. Add credits to start it again.".to_string(),
            format!("We keep its disk until {}. After that the computer is deleted.", date(delete_after)),
        ),
        CreditNotice::DeleteWarning { delete_after } => (
            "Your stopped computer will be deleted soon".to_string(),
            format!("Your stopped hosted computer will be deleted on {}.", date(delete_after)),
            "Add credits and start it before then to keep it.".to_string(),
        ),
        CreditNotice::PlanHoursStopped { resumes_at } => (
            "Your hosted computer stopped".to_string(),
            "Your plan's computer hours for this month are used and your credits ran out, so the computer stopped. Add credits to start it again.".to_string(),
            format!("Nothing is deleted. It can run again on {} when the new month starts.", date(resumes_at)),
        ),
    };
    let body = format!("{}\n\n{lead}\n\n{follow}\n\n— Allternit\n", greeting(recipient));
    let html = html::layout(
        &lead,
        &[
            html::heading(&subject),
            html::paragraph(&greeting(recipient)),
            html::paragraph(&lead),
            html::paragraph(&follow),
            html::button("Add credits", "https://ai.allternit.com/settings/billing"),
        ],
    );
    Email { subject, body, html }
}

/// Record a credit computer notice for `user_id`, once per `reference`.
/// Queued (not sent) unless [`credit_computer_emails_enabled`]; when it is
/// on, the email is claimed and sent in the background.
pub async fn notify_credit(db: &PgPool, user_id: &str, notice: CreditNotice, reference: &str) {
    if credit_computer_emails_enabled() {
        let db = db.clone();
        let user_id = user_id.to_string();
        let reference = reference.to_string();
        tokio::spawn(async move {
            let Some(recipient) = fetch_recipient(&user_id).await else {
                tracing::warn!(%user_id, kind = notice.kind(), "credit notice: no email from Clerk; not sent");
                return;
            };
            let email = credit_notice_email(&recipient, notice);
            deliver(&db, &user_id, notice.kind(), &reference, &recipient, &email).await;
        });
        return;
    }
    if let Err(error) = queue_credit_notice(db, user_id, notice, reference).await {
        tracing::warn!(%user_id, kind = notice.kind(), %error, "credit notice: could not record");
    }
}

/// Insert the notice as `queued`. `false` = this (user, kind, ref) was
/// already recorded.
pub async fn queue_credit_notice(
    db: &PgPool,
    user_id: &str,
    notice: CreditNotice,
    reference: &str,
) -> Result<bool, sqlx::Error> {
    let inserted = sqlx::query(
        r#"
        INSERT INTO customer_emails (user_id, kind, ref, status)
        VALUES ($1, $2, $3, 'queued')
        ON CONFLICT (user_id, kind, ref) DO NOTHING
        "#,
    )
    .bind(user_id)
    .bind(notice.kind())
    .bind(reference)
    .execute(db)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

/// A platform project crossed `percent` of its monthly spend cap.
#[allow(clippy::too_many_arguments)]
pub fn spend_alert_email(
    recipient: &Recipient,
    project_name: &str,
    project_id: &str,
    percent: i64,
    spent_usd: f64,
    cap_usd: f64,
    period: &str,
    console_url: &str,
) -> Email {
    let (spent, cap) = (format_usd(spent_usd), format_usd(cap_usd));
    let name = one_line(project_name);
    let reached = percent >= 100;
    let subject = if reached {
        format!("{name} reached its monthly spend cap")
    } else {
        format!("{name} has used {percent}% of its monthly spend cap")
    };
    let lead = format!(
        "The Allternit Platform project \"{name}\" ({project_id}) has used ${spent} of its ${cap} spend cap for {period} ({percent}%)."
    );
    let next = if reached {
        "Calls that cost money are now refused for this project until the cap is raised or the month ends. The cap resets on the 1st (UTC). You can raise it on the project's billing page in the console."
    } else {
        "At 100% the project's calls that cost money are refused until the cap is raised or the month ends. You can change the cap on the project's billing page in the console."
    };
    let body = format!("{}\n\n{lead}\n\n{next}\n\n{console_url}\n\n— Allternit\n", greeting(recipient));
    let html = html::layout(
        &lead,
        &[
            html::heading(if reached { "Spend cap reached" } else { "Spend alert" }),
            html::paragraph(&greeting(recipient)),
            html::paragraph(&lead),
            html::facts_card(
                "Spend this month",
                &[
                    ("Project", name.clone()),
                    ("Used", format!("${spent}")),
                    ("Cap", format!("${cap}")),
                    ("Period", period.to_string()),
                ],
            ),
            html::paragraph(next),
            html::button("Open billing", console_url),
        ],
    );
    Email { subject, body, html }
}

/// Send without a `customer_emails` claim, for callers that already make the
/// send happen once (spend alerts: the `platform_spend_alerts` insert).
pub async fn send_unclaimed(recipient: &Recipient, email: &Email) -> Result<(), String> {
    sendmail(recipient, email).await
}

fn format_usd(value: f64) -> String {
    if (value - value.round()).abs() < 0.005 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.2}")
    }
}

/// Header-safe: one line, no CR/LF.
fn one_line(value: &str) -> String {
    value.replace(['\r', '\n'], " ").trim().to_string()
}

/// The RFC 5322 message handed to sendmail: multipart/alternative, plain
/// text first, branded HTML second.
pub fn render_message(recipient: &Recipient, email: &Email, now: chrono::DateTime<chrono::Utc>) -> String {
    render_message_with_headers(recipient, email, &[], now)
}

/// [`render_message`] plus extra headers (e.g. `List-Unsubscribe`). Header
/// names are ours; values are folded to one line so nothing can inject a
/// header.
pub fn render_message_with_headers(
    recipient: &Recipient,
    email: &Email,
    extra_headers: &[(&str, String)],
    now: chrono::DateTime<chrono::Utc>,
) -> String {
    let from_address = std::env::var(ENV_FROM).unwrap_or_else(|_| DEFAULT_FROM_ADDRESS.to_string());
    let reply_to = std::env::var(ENV_REPLY_TO).unwrap_or_else(|_| DEFAULT_REPLY_TO.to_string());
    let domain = from_address.rsplit('@').next().unwrap_or("news.allternit.com").to_string();
    let boundary = format!("allternit-{}", uuid::Uuid::new_v4().simple());
    [
        format!("From: {DEFAULT_FROM_NAME} <{}>", one_line(&from_address)),
        format!("Reply-To: {}", one_line(&reply_to)),
        format!("To: {}", one_line(&recipient.email)),
        format!("Subject: {}", encode_subject(&one_line(&email.subject))),
        format!("Date: {}", now.to_rfc2822()),
        format!("Message-ID: <{}@{}>", uuid::Uuid::new_v4().simple(), one_line(&domain)),
    ]
    .into_iter()
    .chain(extra_headers.iter().map(|(name, value)| format!("{name}: {}", one_line(value))))
    .chain([
        "MIME-Version: 1.0".to_string(),
        format!("Content-Type: multipart/alternative; boundary=\"{boundary}\""),
        String::new(),
        format!("--{boundary}"),
        "Content-Type: text/plain; charset=utf-8".to_string(),
        "Content-Transfer-Encoding: base64".to_string(),
        String::new(),
        base64_lines(&email.body.replace('\n', "\r\n")),
        format!("--{boundary}"),
        "Content-Type: text/html; charset=utf-8".to_string(),
        "Content-Transfer-Encoding: base64".to_string(),
        String::new(),
        base64_lines(&email.html),
        format!("--{boundary}--"),
        String::new(),
    ])
    .collect::<Vec<_>>()
    .join("\r\n")
}

/// RFC 2047 for non-ASCII subjects (e.g. "→").
fn encode_subject(subject: &str) -> String {
    if subject.is_ascii() {
        subject.to_string()
    } else {
        use base64::Engine as _;
        format!("=?UTF-8?B?{}?=", base64::engine::general_purpose::STANDARD.encode(subject))
    }
}

/// Base64 body wrapped at 76 characters (RFC 2045).
fn base64_lines(text: &str) -> String {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    encoded
        .as_bytes()
        .chunks(76)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("\r\n")
}

async fn sendmail(recipient: &Recipient, email: &Email) -> Result<(), String> {
    sendmail_with_headers(recipient, email, &[]).await
}

/// Hand one message to sendmail (`ALLTERNIT_SENDMAIL`, default
/// `/usr/sbin/sendmail`) with extra headers. Does not claim or record
/// anything: the caller owns the `customer_emails` row.
pub async fn sendmail_with_headers(
    recipient: &Recipient,
    email: &Email,
    extra_headers: &[(&str, String)],
) -> Result<(), String> {
    if !recipient.email.contains('@') || recipient.email.contains(['\r', '\n', ' ', '<', '>']) {
        return Err(format!("not a sendable address: {:?}", recipient.email));
    }
    let program = std::env::var(ENV_SENDMAIL).unwrap_or_else(|_| DEFAULT_SENDMAIL.to_string());
    let from_address = std::env::var(ENV_FROM).unwrap_or_else(|_| DEFAULT_FROM_ADDRESS.to_string());
    let message = render_message_with_headers(recipient, email, extra_headers, chrono::Utc::now());
    // -i: a lone "." line is not end of input; envelope recipient given
    // explicitly instead of trusting headers (-t).
    let mut child = tokio::process::Command::new(&program)
        .args(["-i", "-f", one_line(&from_address).as_str(), "--", recipient.email.as_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(message.as_bytes())
            .await
            .map_err(|error| format!("{program} stdin: {error}"))?;
    }
    let output = child
        .wait_with_output()
        .await
        .map_err(|error| format!("{program}: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Claim the (user, kind, ref) slot. `false` = already handled.
async fn claim(db: &PgPool, user_id: &str, kind: &str, reference: &str, email: &str) -> Result<bool, sqlx::Error> {
    let claimed = sqlx::query(
        r#"
        INSERT INTO customer_emails (user_id, kind, ref, email, status)
        VALUES ($1, $2, $3, $4, 'sent')
        ON CONFLICT (user_id, kind, ref) DO NOTHING
        "#,
    )
    .bind(user_id)
    .bind(kind)
    .bind(reference)
    .bind(email)
    .execute(db)
    .await?;
    Ok(claimed.rows_affected() == 1)
}

/// Claim, then send. Returns whether this call sent (or tried to send) it.
pub async fn deliver(
    db: &PgPool,
    user_id: &str,
    kind: &str,
    reference: &str,
    recipient: &Recipient,
    email: &Email,
) -> bool {
    match claim(db, user_id, kind, reference, &recipient.email).await {
        Ok(true) => {}
        Ok(false) => return false,
        Err(error) => {
            tracing::error!(%user_id, kind, %error, "customer email: could not record; not sending");
            return false;
        }
    }
    if let Err(error) = sendmail(recipient, email).await {
        tracing::error!(%user_id, kind, %error, "customer email failed");
        let _ = sqlx::query(
            "UPDATE customer_emails SET status = 'failed', error = $4 WHERE user_id = $1 AND kind = $2 AND ref = $3",
        )
        .bind(user_id)
        .bind(kind)
        .bind(reference)
        .bind(&error)
        .execute(db)
        .await;
    } else {
        tracing::info!(%user_id, kind, "customer email sent");
    }
    true
}

/// The user's primary email and first name from Clerk.
pub async fn fetch_recipient(user_id: &str) -> Option<Recipient> {
    let config = super::user_trust::TrustConfig::from_env();
    let secret = config.clerk_secret_key.as_deref()?;
    let url = format!("{}/v1/users/{}", config.clerk_api_base.trim_end_matches('/'), user_id);
    let user: serde_json::Value = crate::net_client::client()
        .get(url)
        .bearer_auth(secret)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    recipient_from_clerk_user(&user)
}

/// Primary email + first name out of a Clerk user object (API or webhook `data`).
pub fn recipient_from_clerk_user(user: &serde_json::Value) -> Option<Recipient> {
    let addresses = user["email_addresses"].as_array()?;
    let primary_id = user["primary_email_address_id"].as_str();
    let email = addresses
        .iter()
        .find(|address| primary_id.is_some() && address["id"].as_str() == primary_id)
        .or_else(|| addresses.first())?["email_address"]
        .as_str()?
        .trim()
        .to_string();
    Some(Recipient {
        email,
        first_name: user["first_name"].as_str().map(str::to_string),
    })
}

/// Clerk `user.created`: note to the team, welcome email to the person.
pub async fn on_user_created(db: &PgPool, user: &serde_json::Value) {
    let Some(user_id) = user["id"].as_str() else { return };
    let Some(recipient) = recipient_from_clerk_user(user) else {
        tracing::warn!(%user_id, "user.created without an email address; no welcome email");
        return;
    };
    super::ops_alert::send_once(
        &format!("signup:{user_id}"),
        format!("New sign-up: {}", recipient.email),
        format!(
            "{} signed up for Allternit.\n\nUser: {user_id}\nName: {}\n\nAll customers: https://platform.allternit.com/admin/customers",
            recipient.email,
            recipient.first_name.as_deref().unwrap_or("(none)"),
        ),
    );
    if enabled() {
        deliver(db, user_id, "welcome", "", &recipient, &welcome_email(&recipient)).await;
    }
}

/// A subscription's first active grant: note to the team, plan email to the
/// customer. Idempotent per subscription.
pub fn spawn_plan_started(
    db: PgPool,
    user_id: String,
    subscription_id: String,
    plan: &'static crate::routes::billing_subscriptions::SubscriptionPlan,
) {
    tokio::spawn(async move {
        // Already handled (redelivery, renewal, or existed before go-live)?
        let handled: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM customer_emails WHERE user_id = $1 AND kind = 'plan_started' AND ref = $2",
        )
        .bind(&user_id)
        .bind(&subscription_id)
        .fetch_optional(&db)
        .await
        .ok()
        .flatten();
        if handled.is_some() {
            return;
        }
        let recipient = fetch_recipient(&user_id).await;
        let email = recipient.as_ref().map(|r| r.email.clone()).unwrap_or_else(|| "(unknown email)".to_string());
        super::ops_alert::send_once(
            &format!("paid:{subscription_id}"),
            format!("New paying customer: {email} ({} ${}/mo)", plan.label, format_usd(plan.price_usd)),
            format!(
                "{email} subscribed to Allternit Cloud {}.\n\nUser: {user_id}\nSubscription: https://dashboard.stripe.com/subscriptions/{subscription_id}\n\nAll customers: https://platform.allternit.com/admin/customers",
                plan.label
            ),
        );
        let Some(recipient) = recipient else {
            tracing::warn!(%user_id, "plan started: no email from Clerk; no plan email");
            return;
        };
        if !enabled() {
            return;
        }
        let size: Option<(Option<i32>, Option<i64>)> = sqlx::query_as(
            "SELECT computer_base_vcpu, computer_base_memory_mb FROM plan_tiers WHERE id = $1",
        )
        .bind(plan.id)
        .fetch_optional(&db)
        .await
        .ok()
        .flatten();
        let Some((Some(cpu_cores), Some(memory_mb))) = size else {
            tracing::warn!(plan = plan.id, "plan started: plan has no computer size; no plan email");
            return;
        };
        let message = plan_started_email(&recipient, plan.label, plan.monthly_credits_usd, i64::from(cpu_cores), memory_mb);
        deliver(&db, &user_id, "plan_started", &subscription_id, &recipient, &message).await;
    });
}

/// A paid cloud computer paired: "ready" email, once per computer.
pub fn spawn_computer_ready(db: PgPool, user_id: String, instance_id: String) {
    if !enabled() {
        return;
    }
    tokio::spawn(async move {
        let row: Option<(String, i32, i64)> =
            sqlx::query_as("SELECT tier, cpu_cores, memory_mb FROM provisioned_instances WHERE id = $1")
                .bind(&instance_id)
                .fetch_optional(&db)
                .await
                .ok()
                .flatten();
        let Some((tier, cpu_cores, memory_mb)) = row else { return };
        if tier != "paid" {
            return;
        }
        let Some(recipient) = fetch_recipient(&user_id).await else {
            tracing::warn!(%user_id, "computer ready: no email from Clerk; no email");
            return;
        };
        deliver(&db, &user_id, "computer_ready", &instance_id, &recipient, &computer_ready_email(&recipient, i64::from(cpu_cores), memory_mb)).await;
    });
}

/// What the meeting recap email says (Allternit Meetings step 2.9).
pub struct MeetingRecap<'a> {
    pub title: &'a str,
    /// Plain text date, e.g. "Friday, November 13, 2026".
    pub date: &'a str,
    pub summary: &'a str,
    pub decisions: &'a [String],
    /// `(text, owner)`.
    pub action_items: &'a [(String, Option<String>)],
    pub page_url: &'a str,
}

/// The recap email: title, date, summary, decisions, action items with owners, link to the meeting page.
pub fn meeting_recap_email(recipient: &Recipient, recap: &MeetingRecap<'_>) -> Email {
    let title = if recap.title.trim().is_empty() { "your meeting" } else { recap.title.trim() };
    let items: Vec<String> = recap
        .action_items
        .iter()
        .map(|(text, owner)| match owner.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
            Some(owner) => format!("{text} ({owner})"),
            None => text.clone(),
        })
        .collect();
    let mut body = format!("{}\n\nGizzi's recap of {title}, {}.\n\n{}\n", greeting(recipient), recap.date, recap.summary);
    if !recap.decisions.is_empty() {
        body.push_str("\nDecisions\n");
        for d in recap.decisions {
            body.push_str(&format!("- {d}\n"));
        }
    }
    if !items.is_empty() {
        body.push_str("\nAction items\n");
        for i in &items {
            body.push_str(&format!("- {i}\n"));
        }
    }
    body.push_str(&format!("\nOpen the meeting page: {}\n\n— Allternit\n", recap.page_url));
    let mut rows = vec![
        html::heading(&format!("Recap: {title}")),
        html::paragraph(&format!("{} · {}", recap.date, "Gizzi was in the call")),
        html::paragraph(recap.summary),
    ];
    if !recap.decisions.is_empty() {
        rows.push(html::paragraph("Decisions"));
        rows.push(html::bullets(&recap.decisions.iter().map(String::as_str).collect::<Vec<_>>()));
    }
    if !items.is_empty() {
        rows.push(html::paragraph("Action items"));
        rows.push(html::bullets(&items.iter().map(String::as_str).collect::<Vec<_>>()));
    }
    rows.push(html::button("Open the meeting page", recap.page_url));
    let html = html::layout(&format!("Recap of {title}"), &rows);
    Email { subject: format!("Recap: {title}"), body, html }
}

// ---------------------------------------------------------------------------
// Gift, recap, thank-you and newsletter emails (contract §6, §10).
//
// The segment job (services::activity_segments) and the admin broadcast only
// queue rows; routes::admin_emails sends one when Eoj approves it, and only
// when ALLTERNIT_CUSTOMER_EMAILS=1 AND ALLTERNIT_GIFT_EMAILS=1. Every one of
// these carries the unsubscribe footer and the RFC 8058 headers
// ([`list_unsubscribe_headers`]). Copy: Register 1 drafts from the answer
// page (Emails tab) and contract §10; Eoj approves on the admin Emails page.
// ---------------------------------------------------------------------------

const ENV_GIFT_EMAILS: &str = "ALLTERNIT_GIFT_EMAILS";

/// The second gate for gift / recap / broadcast / newsletter sends.
pub fn gift_emails_enabled() -> bool {
    matches!(std::env::var(ENV_GIFT_EMAILS).as_deref(), Ok("1") | Ok("true"))
}

/// `Err(reason)` unless both send gates are on (contract §6: the reason is
/// the 409 body).
pub fn gift_send_gates() -> Result<(), String> {
    let mut missing = Vec::new();
    if !enabled() {
        missing.push("ALLTERNIT_CUSTOMER_EMAILS=1");
    }
    if !gift_emails_enabled() {
        missing.push("ALLTERNIT_GIFT_EMAILS=1");
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("Sending is off: set {} on cloud-api to send these emails.", missing.join(" and ")))
    }
}

/// Deep link to bot templates (contract §5); several ids comma-separated.
pub fn template_link(ids: &[&str]) -> String {
    format!("https://ai.allternit.com/?allternit_template={}", ids.join(","))
}

/// Deep link to a connector's connect step (contract §5).
pub fn connect_link(connector_id: &str) -> String {
    format!("https://ai.allternit.com/?allternit_connect={connector_id}")
}

/// `List-Unsubscribe` + `List-Unsubscribe-Post` (RFC 8058 one-click) for
/// the footer link.
pub fn list_unsubscribe_headers(unsubscribe_url: &str) -> Vec<(&'static str, String)> {
    vec![
        ("List-Unsubscribe", format!("<{unsubscribe_url}>")),
        ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click".to_string()),
    ]
}

const TIPS_REASON: &str = "You get this because you use Allternit and tips by email are on.";
const NEWSLETTER_REASON: &str = "You get this because you asked for the monthly Allternit update.";

fn text_footer(reason: &str, unsubscribe_url: &str) -> String {
    format!("\n\n--\n{reason}\nUnsubscribe: {unsubscribe_url}\n")
}

/// One gift email from its parts: heading, intro, bullets, button.
#[allow(clippy::too_many_arguments)]
fn gift_email(
    recipient: &Recipient,
    subject: &str,
    head: &str,
    intro: &str,
    bullets: &[&str],
    facts: Option<(&str, &[(&str, String)])>,
    button: (&str, &str),
    unsubscribe_url: &str,
) -> Email {
    let mut body = format!("{}\n\n{intro}\n", greeting(recipient));
    if !bullets.is_empty() {
        body.push('\n');
        for item in bullets {
            body.push_str(&format!("- {item}\n"));
        }
    }
    if let Some((title, rows)) = facts {
        body.push_str(&format!("\n{title}\n"));
        for (label, value) in rows {
            body.push_str(&format!("{label}: {value}\n"));
        }
    }
    body.push_str(&format!("\n{}: {}\n\nQuestions? Reply to this email.\n\n— Allternit", button.0, button.1));
    body.push_str(&text_footer(TIPS_REASON, unsubscribe_url));

    let mut rows = vec![html::heading(head), html::paragraph(&greeting(recipient)), html::paragraph(intro)];
    if !bullets.is_empty() {
        rows.push(html::bullets(bullets));
    }
    if let Some((title, facts)) = facts {
        rows.push(html::facts_card(title, facts));
    }
    rows.push(html::button(button.0, button.1));
    rows.push(html::unsubscribe_footer(TIPS_REASON, unsubscribe_url));
    Email { subject: subject.to_string(), body, html: html::layout(intro, &rows) }
}

/// `gift_first_bot` (segment `no_first_chat_48h`): Inbox Triage, set up.
pub fn gift_first_bot_email(recipient: &Recipient, unsubscribe_url: &str) -> Email {
    gift_email(
        recipient,
        "Your first bot is ready",
        "Inbox Triage is set up for you",
        "You signed up a few days ago but have not started yet. We set up Inbox Triage, one of our starter bots. Connect your email and it sorts what needs you from what can wait.",
        &["Flags mail that needs a reply today", "Drafts replies for you to approve", "Never sends without your OK"],
        None,
        ("Start Inbox Triage", &template_link(&["inbox-triage"])),
        unsubscribe_url,
    )
}

/// `gift_code_reviewer` (segment `heavy_coder`): Code Reviewer + Code Health
/// Engineer. `sessions_7d` = code sessions in the last 7 days.
pub fn gift_code_reviewer_email(recipient: &Recipient, sessions_7d: i64, unsubscribe_url: &str) -> Email {
    let intro = format!(
        "You ran {sessions_7d} code sessions this week. Code Reviewer reads each change before you merge it. Code Health Engineer looks for slow tests and old dependencies once a week."
    );
    gift_email(
        recipient,
        "A code reviewer for your repo",
        "You code a lot here. Add a reviewer.",
        &intro,
        &["Works in Desktop and in Gizzi Code", "Comments on the pull request, you decide"],
        None,
        ("Add both bots", &template_link(&["code-reviewer", "code-health-engineer"])),
        unsubscribe_url,
    )
}

/// `gift_connect_inbox` (segment `sales_bot_no_inbox`): one-step Gmail connect.
pub fn gift_connect_inbox_email(recipient: &Recipient, unsubscribe_url: &str) -> Email {
    gift_email(
        recipient,
        "Lead Qualifier is waiting for leads",
        "Connect one inbox and Lead Qualifier starts",
        "You made a Lead Qualifier bot, but it has nothing to read yet. Connect Gmail or Outlook and it sorts new leads by fit each morning.",
        &["Takes about one minute", "You can disconnect at any time"],
        None,
        ("Connect an inbox", &connect_link("gmail")),
        unsubscribe_url,
    )
}

/// `gift_idle_computer` (segment `idle_computer_7d`): three ready jobs.
pub fn gift_idle_computer_email(recipient: &Recipient, unsubscribe_url: &str) -> Email {
    gift_email(
        recipient,
        "Your cloud computer was idle this week",
        "3 jobs your computer can run tonight",
        "Your plan includes a cloud computer, and it was idle for 7 days. Pick one job and it runs while you sleep.",
        &[
            "Site Monitor: checks your website every hour",
            "Research Analyst: a morning brief on a topic you pick",
            "Bookkeeper: sorts this month's receipts",
        ],
        None,
        ("Pick a job", &template_link(&["site-monitor", "research-analyst", "bookkeeper"])),
        unsubscribe_url,
    )
}

/// Totals for one ISO week (`weekly_recap`). Counts only, never content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WeeklyRecap {
    pub bot_runs: i64,
    pub approvals: i64,
    pub computer_tasks: i64,
}

/// `weekly_recap` (segment `weekly_recap`); `week` e.g. `2026-W49`.
pub fn weekly_recap_email(recipient: &Recipient, week: &str, recap: WeeklyRecap, unsubscribe_url: &str) -> Email {
    let facts = [
        ("Bot runs", recap.bot_runs.to_string()),
        ("Approvals you gave", recap.approvals.to_string()),
        ("Computer tasks", recap.computer_tasks.to_string()),
    ];
    gift_email(
        recipient,
        "Your week with Allternit",
        "What your bots did this week",
        "A short count of the work your bots finished. No message content, only totals.",
        &[],
        Some((week, &facts[..])),
        ("See this week", "https://ai.allternit.com"),
        unsubscribe_url,
    )
}

/// `thanks_survey` (contract §10): thanks, the survey link, the newsletter
/// opt-in link.
pub fn thanks_survey_email(recipient: &Recipient, survey_url: &str, newsletter_url: &str, unsubscribe_url: &str) -> Email {
    let thanks = "Thank you for signing up for Allternit. It helps us a lot.";
    let survey = "Tell us how it's going: 5 questions, about 2 minutes.";
    let newsletter = "Want a short monthly update on what's new?";
    let body = format!(
        "{}\n\n{thanks}\n\n{survey}\nTake the survey: {survey_url}\n\n{newsletter}\nSend me the monthly update: {newsletter_url}\n\nQuestions? Reply to this email.\n\n— Allternit{}",
        greeting(recipient),
        text_footer(TIPS_REASON, unsubscribe_url)
    );
    let html = html::layout(
        thanks,
        &[
            html::heading("Thanks for signing up"),
            html::paragraph(&greeting(recipient)),
            html::paragraph(thanks),
            html::paragraph(survey),
            html::button("Take the survey", survey_url),
            html::paragraph(newsletter),
            html::button("Send me the monthly update", newsletter_url),
            html::unsubscribe_footer(TIPS_REASON, unsubscribe_url),
        ],
    );
    Email { subject: "Thanks for signing up for Allternit".to_string(), body, html }
}

/// `newsletter`: one issue, body from `newsletter_issues.body_md`.
pub fn newsletter_email(recipient: &Recipient, subject: &str, body_md: &str, unsubscribe_url: &str) -> Email {
    let blocks = markdown::blocks(body_md);
    let mut rows = vec![html::paragraph(&greeting(recipient))];
    rows.extend(blocks.iter().map(markdown::Block::html_row));
    rows.push(html::unsubscribe_footer(NEWSLETTER_REASON, unsubscribe_url));
    let text: Vec<String> = blocks.iter().map(markdown::Block::text).collect();
    let body = format!(
        "{}\n\n{}\n\n— Allternit{}",
        greeting(recipient),
        text.join("\n\n"),
        text_footer(NEWSLETTER_REASON, unsubscribe_url)
    );
    let preheader = blocks.first().map(markdown::Block::text).unwrap_or_default();
    Email { subject: subject.to_string(), body, html: html::layout(&preheader, &rows) }
}

/// A small, safe Markdown subset for newsletter issues: paragraphs (blank
/// line between), `#`/`##` headings, `- ` / `* ` bullet lists, `**bold**`
/// and `[text](https://…)` links (http, https and mailto only). Everything
/// else is escaped and shown as text; there is no raw HTML.
pub mod markdown {
    use super::{escape, html};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Block {
        Heading(String),
        Paragraph(String),
        Bullets(Vec<String>),
    }

    impl Block {
        pub fn html_row(&self) -> String {
            match self {
                Block::Heading(text) => html::heading(&strip_inline(text)),
                Block::Paragraph(text) => html::paragraph_html(&inline_html(text)),
                Block::Bullets(items) => html::bullets_html(&items.iter().map(|i| inline_html(i)).collect::<Vec<_>>()),
            }
        }

        pub fn text(&self) -> String {
            match self {
                Block::Heading(text) | Block::Paragraph(text) => inline_text(text),
                Block::Bullets(items) => items.iter().map(|i| format!("- {}", inline_text(i))).collect::<Vec<_>>().join("\n"),
            }
        }
    }

    fn bullet(line: &str) -> Option<&str> {
        line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
    }

    pub fn blocks(md: &str) -> Vec<Block> {
        let mut out = Vec::new();
        let mut para: Vec<&str> = Vec::new();
        let mut list: Vec<String> = Vec::new();
        let flush = |out: &mut Vec<Block>, para: &mut Vec<&str>, list: &mut Vec<String>| {
            if !para.is_empty() {
                out.push(Block::Paragraph(para.join(" ")));
                para.clear();
            }
            if !list.is_empty() {
                out.push(Block::Bullets(std::mem::take(list)));
            }
        };
        for raw in md.lines() {
            let line = raw.trim();
            if line.is_empty() {
                flush(&mut out, &mut para, &mut list);
            } else if let Some(heading) = line.strip_prefix("## ").or_else(|| line.strip_prefix("# ")) {
                flush(&mut out, &mut para, &mut list);
                out.push(Block::Heading(heading.trim().to_string()));
            } else if let Some(item) = bullet(line) {
                if !para.is_empty() {
                    out.push(Block::Paragraph(para.join(" ")));
                    para.clear();
                }
                list.push(item.trim().to_string());
            } else {
                if !list.is_empty() {
                    out.push(Block::Bullets(std::mem::take(&mut list)));
                }
                para.push(line);
            }
        }
        flush(&mut out, &mut para, &mut list);
        out
    }

    enum Piece<'a> {
        Text(&'a str),
        Bold(&'a str),
        Link(&'a str, &'a str),
    }

    fn safe_href(href: &str) -> bool {
        let lower = href.to_ascii_lowercase();
        (lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:"))
            && !href.chars().any(|c| c.is_whitespace() || c.is_control())
    }

    /// Splits a line into text, `**bold**` and `[text](href)` pieces. A
    /// marker without its closing half, or a link with an unsafe href, stays
    /// plain text.
    fn pieces(line: &str) -> Vec<Piece<'_>> {
        let mut out = Vec::new();
        let mut text_start = 0usize;
        let mut i = 0usize;
        let bytes = line.as_bytes();
        while i < bytes.len() {
            if line[i..].starts_with("**") {
                if let Some(end) = line[i + 2..].find("**") {
                    let inner = &line[i + 2..i + 2 + end];
                    if !inner.is_empty() {
                        if text_start < i {
                            out.push(Piece::Text(&line[text_start..i]));
                        }
                        out.push(Piece::Bold(inner));
                        i += 2 + end + 2;
                        text_start = i;
                        continue;
                    }
                }
            } else if bytes[i] == b'[' {
                if let Some(close) = line[i + 1..].find("](") {
                    let label = &line[i + 1..i + 1 + close];
                    let after = i + 1 + close + 2;
                    if let Some(end) = line[after..].find(')') {
                        let href = &line[after..after + end];
                        if !label.is_empty() && safe_href(href) {
                            if text_start < i {
                                out.push(Piece::Text(&line[text_start..i]));
                            }
                            out.push(Piece::Link(label, href));
                            i = after + end + 1;
                            text_start = i;
                            continue;
                        }
                    }
                }
            }
            i += line[i..].chars().next().map_or(1, char::len_utf8);
        }
        if text_start < line.len() {
            out.push(Piece::Text(&line[text_start..]));
        }
        out
    }

    pub fn inline_html(line: &str) -> String {
        pieces(line)
            .into_iter()
            .map(|piece| match piece {
                Piece::Text(t) => escape(t),
                Piece::Bold(t) => format!("<strong>{}</strong>", escape(t)),
                Piece::Link(label, href) => {
                    format!(r#"<a href="{}" style="color:{};">{}</a>"#, escape(href), super::INK, escape(label))
                }
            })
            .collect()
    }

    pub fn inline_text(line: &str) -> String {
        pieces(line)
            .into_iter()
            .map(|piece| match piece {
                Piece::Text(t) | Piece::Bold(t) => t.to_string(),
                Piece::Link(label, href) => format!("{label} ({href})"),
            })
            .collect()
    }

    fn strip_inline(line: &str) -> String {
        inline_text(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eoj() -> Recipient {
        Recipient { email: "a@example.com".into(), first_name: Some("Sam".into()) }
    }

    #[test]
    fn emails_use_the_approved_wording() {
        let welcome = welcome_email(&eoj());
        assert_eq!(welcome.subject, "Welcome to Allternit");
        assert!(welcome.body.starts_with("Hi Sam,\n\nYour Allternit account is set up."));
        let plan = plan_started_email(&eoj(), "Plus", 22.0, 2, 4096);
        assert_eq!(plan.subject, "Your Allternit Cloud Plus plan is active");
        assert!(plan.body.contains("includes $22 in Allternit Cloud credits each month and a cloud computer (2 vCPU, 4 GB)."));
        let ready = computer_ready_email(&Recipient { email: "a@example.com".into(), first_name: None }, 2, 4096);
        assert_eq!(ready.subject, "Your cloud computer is ready");
        assert!(ready.body.starts_with("Hi,\n\n"));
    }

    #[test]
    fn html_is_branded_and_escaped() {
        let sneaky = Recipient { email: "a@example.com".into(), first_name: Some("<b>Sam</b>".into()) };
        let email = welcome_email(&sneaky);
        assert!(email.html.contains("https://allternit.com/email/wordmark.png"));
        assert!(email.html.contains("https://allternit.com/email/phone.jpg"));
        assert!(email.html.contains("https://allternit.com/email/feature-"));
        // The phone card is in the welcome email only.
        assert!(!plan_started_email(&sneaky, "Plus", 22.0, 2, 4096).html.contains("/email/phone.jpg"));
        assert!(!computer_ready_email(&sneaky, 2, 4096).html.contains("/email/phone.jpg"));
        assert!(email.html.contains("Hi &lt;b&gt;Sam&lt;/b&gt;,"));
        assert!(!email.html.contains("<b>Sam</b>"));
        let message = render_message(&sneaky, &email, chrono::Utc::now());
        assert!(message.contains("Content-Type: multipart/alternative;"));
        assert!(message.contains("Content-Type: text/html; charset=utf-8"));
    }

    /// `EMAIL_PREVIEW_DIR=/tmp/x cargo test -p allternit-cloud-api write_email_previews -- --ignored`
    #[test]
    #[ignore]
    fn write_email_previews() {
        let dir = std::env::var("EMAIL_PREVIEW_DIR").expect("EMAIL_PREVIEW_DIR");
        let sam = eoj();
        for (name, email) in [
            ("welcome", welcome_email(&sam)),
            ("plan_started", plan_started_email(&sam, "Plus", 22.0, 2, 4096)),
            ("computer_ready", computer_ready_email(&sam, 2, 4096)),
        ] {
            std::fs::write(format!("{dir}/{name}.html"), &email.html).unwrap();
            std::fs::write(format!("{dir}/{name}.eml"), render_message(&Recipient { email: "allternitpbc@gmail.com".into(), first_name: Some("Eoj".into()) }, &email, chrono::Utc::now())).unwrap();
        }
    }

    #[test]
    fn the_featured_film_rotates_monthly() {
        use chrono::TimeZone;
        let at = |y, m| chrono::Utc.with_ymd_and_hms(y, m, 15, 12, 0, 0).unwrap();
        assert_eq!(feature_for(at(2026, 10)).id, "montage");
        assert_eq!(feature_for(at(2026, 11)).id, "artifacts");
        assert_eq!(feature_for(at(2027, 3)).id, "agency-kernel");
        assert_eq!(feature_for(at(2027, 4)).id, "montage");
        assert_eq!(feature_for(at(2026, 9)).id, "agency-kernel");
    }

    #[test]
    fn credit_notices_use_the_contract_lines_and_the_retention_date() {
        use chrono::TimeZone;
        let delete_after = chrono::Utc.with_ymd_and_hms(2026, 11, 27, 9, 0, 0).unwrap();
        let stopped = credit_notice_email(&eoj(), CreditNotice::Stopped { delete_after });
        assert!(stopped.body.contains("Your credits ran out and the computer stopped. Add credits to start it again."));
        assert!(stopped.body.contains("We keep its disk until November 27, 2026."));
        let low = credit_notice_email(&eoj(), CreditNotice::Low2h);
        assert!(low.body.contains("About 2 hours of computer time left on your credits."));
        assert_eq!(CreditNotice::DeleteWarning { delete_after }.kind(), "credit_delete_warning");
        let resumes_at = chrono::Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        let plan = credit_notice_email(&eoj(), CreditNotice::PlanHoursStopped { resumes_at });
        assert!(plan.body.contains("Nothing is deleted. It can run again on December 1, 2026"));
        assert!(!plan.body.contains("deleted on"), "a plan computer is never scheduled for deletion");
        assert_eq!(CreditNotice::PlanHoursStopped { resumes_at }.kind(), "plan_hours_stopped");
    }

    #[test]
    fn headers_cannot_be_injected() {
        let sneaky = Recipient { email: "a@example.com\r\nBcc: x@evil.test".into(), first_name: None };
        let message = render_message(&sneaky, &welcome_email(&sneaky), chrono::Utc::now());
        assert!(!message.contains("\r\nBcc:"));
    }

    #[test]
    fn primary_email_is_picked_from_a_clerk_user() {
        let user = serde_json::json!({
            "id": "user_1",
            "first_name": "Sam",
            "primary_email_address_id": "idn_2",
            "email_addresses": [
                { "id": "idn_1", "email_address": "old@example.com" },
                { "id": "idn_2", "email_address": "main@example.com" }
            ]
        });
        assert_eq!(
            recipient_from_clerk_user(&user),
            Some(Recipient { email: "main@example.com".into(), first_name: Some("Sam".into()) })
        );
    }

    #[test]
    fn newsletter_markdown_renders_the_safe_subset_and_escapes_the_rest() {
        let md = "## What's new\n\nWe shipped **voice** for <b>everyone</b>. See [the docs](https://docs.allternit.com/voice).\n\n\
                  - Faster bots\n- [bad](javascript:alert(1)) link\n\n<script>alert(1)</script> & **unclosed";
        let email = newsletter_email(&eoj(), "December update", md, "https://api.allternit.com/api/v1/email/unsubscribe?t=x.y");
        assert!(email.html.contains("<strong>voice</strong>"));
        assert!(email.html.contains(r#"<a href="https://docs.allternit.com/voice""#));
        assert!(email.html.contains("&lt;b&gt;everyone&lt;/b&gt;"));
        assert!(email.html.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; **unclosed"));
        assert!(!email.html.contains(r#"href="javascript"#), "unsafe link schemes stay text");
        assert!(email.html.contains("What&#39;s new"), "headings are escaped too");
        assert!(email.html.contains("Faster bots"));
        assert!(email.body.contains("See the docs (https://docs.allternit.com/voice)."));
        assert!(email.body.contains("- Faster bots"));
        assert!(email.body.contains("Unsubscribe: https://api.allternit.com/api/v1/email/unsubscribe?t=x.y"));
        assert!(email.html.contains("Unsubscribe</a>"));
    }

    #[test]
    fn gift_emails_carry_their_deep_link_and_the_unsubscribe_footer() {
        let unsub = "https://api.allternit.com/api/v1/email/unsubscribe?t=a.b";
        for (email, link) in [
            (gift_first_bot_email(&eoj(), unsub), "?allternit_template=inbox-triage"),
            (gift_code_reviewer_email(&eoj(), 14, unsub), "?allternit_template=code-reviewer,code-health-engineer"),
            (gift_connect_inbox_email(&eoj(), unsub), "?allternit_connect=gmail"),
            (gift_idle_computer_email(&eoj(), unsub), "?allternit_template=site-monitor,research-analyst,bookkeeper"),
            (weekly_recap_email(&eoj(), "2026-W48", WeeklyRecap { bot_runs: 42, approvals: 9, computer_tasks: 3 }, unsub), "https://ai.allternit.com"),
        ] {
            assert!(email.html.contains(link), "{}: {link}", email.subject);
            assert!(email.body.contains(link), "{}: text has the link", email.subject);
            assert!(email.html.contains(unsub) && email.body.contains(unsub), "{}: unsubscribe", email.subject);
        }
        assert!(gift_code_reviewer_email(&eoj(), 14, unsub).body.contains("You ran 14 code sessions this week."));
        let headers = list_unsubscribe_headers(unsub);
        let message = render_message_with_headers(&eoj(), &gift_first_bot_email(&eoj(), unsub), &headers, chrono::Utc::now());
        assert!(message.contains(&format!("List-Unsubscribe: <{unsub}>\r\n")));
        assert!(message.contains("List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n"));
    }
}
