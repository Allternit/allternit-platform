//! Answer pages: the pages the answer-me-with-html tool (`am`) builds on this
//! computer (plans, reviews, picks), listed for the app's Artifacts view.
//!
//! The artifacts site (https://artifacts.allternit.com) has no public index on
//! purpose: pages are unlisted. The list lives on the user's computer, so this
//! runtime reads it from the `am` home (`$AM_HOME`, else
//! `~/.answer-me-with-html`):
//!
//! - `artifacts-manifest.json`: every published page, an array of
//!   `{ title, file, publishedAt, updatedAt?, kind?, lead?, unlisted? }`.
//!   The published copy is `published/<file>` and its public URL is
//!   `https://artifacts.allternit.com/<file>`.
//! - `pages/*.html` (and `plans/*.html`): every page `am render` wrote, named
//!   `<slug>-YYYYMMDD-HHMMSS.html`. A page whose slug matches a published
//!   entry is that entry's source and is not listed twice; of the rest, the
//!   newest render per slug is listed as a local page (no URL).
//!
//! Routes (under `/api/v1`):
//! - `GET /answer-pages?limit&cursor&q`: newest first, `{ pages, nextCursor, total }`.
//! - `GET /answer-pages/:id/html`: the page HTML. `id` must name a listed
//!   page; it is never joined onto a path as given (path-traversal safe).

use axum::{
    extract::{Path as AxPath, Query},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::AppState;

/// Where published pages are served.
pub const ARTIFACTS_ORIGIN: &str = "https://artifacts.allternit.com";
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
/// Largest page the html route returns (the biggest real page is ~22 MB).
const MAX_HTML_BYTES: u64 = 32 * 1024 * 1024;
/// Bytes read from a local page to find its `<title>` (it sits near byte 160).
const TITLE_SCAN_BYTES: usize = 8 * 1024;

/// One page in the list.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnswerPage {
    /// The file name without `.html`; the key for the html route.
    pub id: String,
    pub title: String,
    pub file: String,
    /// When it was published; `None` for a local page.
    pub published_at: Option<String>,
    /// Last change: the manifest's `updatedAt` (else `publishedAt`), or the file's mtime for a local page.
    pub updated_at: Option<String>,
    /// The public URL, only for published pages.
    pub url: Option<String>,
    /// True when the page is only on this computer (never published).
    pub local: bool,
    /// Published under an unguessable name and left out of the site's own lists.
    pub unlisted: bool,
    /// `am`'s page kind when known (`plan`, `review`, ...).
    pub kind: Option<String>,
    /// One-line summary when the manifest has one.
    pub lead: Option<String>,
    /// File size in bytes, so a client can skip a heavy live preview.
    pub size: Option<u64>,
    #[serde(skip)]
    path: PathBuf,
}

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    title: Option<String>,
    file: Option<String>,
    #[serde(rename = "publishedAt")]
    published_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    kind: Option<String>,
    lead: Option<String>,
    #[serde(default)]
    unlisted: bool,
}

/// The `am` home: `$AM_HOME` when set, else `~/.answer-me-with-html` (the tool's own rule).
pub fn am_home() -> Option<PathBuf> {
    match std::env::var("AM_HOME") {
        Ok(v) if !v.trim().is_empty() => Some(PathBuf::from(v)),
        _ => dirs::home_dir().map(|h| h.join(".answer-me-with-html")),
    }
}

/// A bare page file name: no separators, no parent hops, no hidden files.
fn plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && !name.contains("..")
}

fn is_html(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

fn stem(file: &str) -> &str {
    file.strip_suffix(".html").or_else(|| file.strip_suffix(".htm")).unwrap_or(file)
}

/// `<slug>-YYYYMMDD-HHMMSS` → `<slug>` (am render's file name); other stems unchanged.
fn render_slug(stem: &str) -> &str {
    let b = stem.as_bytes();
    if b.len() > 16 {
        let tail = &b[b.len() - 16..];
        let digits = |r: std::ops::Range<usize>| tail[r].iter().all(u8::is_ascii_digit);
        if tail[0] == b'-' && digits(1..9) && tail[9] == b'-' && digits(10..16) {
            return &stem[..stem.len() - 16];
        }
    }
    stem
}

/// `path` resolved inside `dir` (symlinks followed), or `None` when it leaves `dir`.
fn inside(dir: &Path, path: &Path) -> Option<PathBuf> {
    let root = dir.canonicalize().ok()?;
    let real = path.canonicalize().ok()?;
    (real.starts_with(&root) && real.is_file()).then_some(real)
}

fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The page's `<title>`, read from its first few KB.
fn title_of(path: &Path) -> Option<String> {
    let mut buf = vec![0u8; TITLE_SCAN_BYTES];
    let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
    let head = String::from_utf8_lossy(&buf[..n]);
    let lower = head.to_ascii_lowercase();
    let start = lower.find("<title>")? + "<title>".len();
    let end = start + lower[start..].find("</title>")?;
    let t = decode_entities(head[start..end].trim());
    (!t.is_empty()).then_some(t)
}

fn rfc3339(t: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn sort_key(p: &AnswerPage) -> i64 {
    p.updated_at
        .as_deref()
        .or(p.published_at.as_deref())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp_millis())
        .unwrap_or(0)
}

/// Every page under `home`, newest first. Missing files and folders mean fewer pages, never an error.
pub fn scan(home: &Path) -> Vec<AnswerPage> {
    let published_dir = home.join("published");
    let mut pages: Vec<AnswerPage> = Vec::new();
    let mut published_slugs: HashSet<String> = HashSet::new();

    // Published pages: the manifest, newest entry per file, only when the published copy exists
    // (am leaves an entry without one out of the deploy, so its URL would 404).
    let manifest: Vec<ManifestEntry> = std::fs::read_to_string(home.join("artifacts-manifest.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .map(|v| v.into_iter().filter_map(|e| serde_json::from_value(e).ok()).collect())
        .unwrap_or_default();
    let mut by_file: HashMap<String, usize> = HashMap::new();
    for e in manifest {
        let Some(file) = e.file.filter(|f| plain_file_name(f) && is_html(f)) else { continue };
        let Some(path) = inside(&published_dir, &published_dir.join(&file)) else { continue };
        let id = stem(&file).to_string();
        let page = AnswerPage {
            title: e.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| id.replace('-', " ")),
            url: Some(format!("{ARTIFACTS_ORIGIN}/{}", urlencoding::encode(&file))),
            updated_at: e.updated_at.clone().or_else(|| e.published_at.clone()),
            published_at: e.published_at,
            local: false,
            unlisted: e.unlisted,
            kind: e.kind,
            lead: e.lead.filter(|l| !l.trim().is_empty()),
            size: std::fs::metadata(&path).ok().map(|m| m.len()),
            id,
            file,
            path,
        };
        published_slugs.insert(page.id.clone());
        match by_file.get(&page.file) {
            Some(&i) => pages[i] = page, // later entries replace earlier ones, as in am publish
            None => {
                by_file.insert(page.file.clone(), pages.len());
                pages.push(page);
            }
        }
    }

    // Local pages: the newest render per slug that was never published.
    let mut local: HashMap<String, (std::time::SystemTime, AnswerPage)> = HashMap::new();
    for sub in ["pages", "plans"] {
        let dir = home.join(sub);
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if !plain_file_name(&file) || !is_html(&file) {
                continue;
            }
            let slug = render_slug(stem(&file)).to_string();
            if published_slugs.contains(&slug) {
                continue;
            }
            let Some(path) = inside(&dir, &entry.path()) else { continue };
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            if local.get(&slug).is_some_and(|(t, _)| *t >= mtime) {
                continue;
            }
            let id = stem(&file).to_string();
            let kind = slug.starts_with("plan-").then(|| "plan".to_string());
            let page = AnswerPage {
                title: title_of(&path).unwrap_or_else(|| slug.replace('-', " ")),
                published_at: None,
                updated_at: Some(rfc3339(mtime)),
                url: None,
                local: true,
                unlisted: false,
                kind,
                lead: None,
                size: Some(meta.len()),
                id,
                file,
                path,
            };
            local.insert(slug, (mtime, page));
        }
    }
    pages.extend(local.into_values().map(|(_, p)| p));
    pages.sort_by(|a, b| sort_key(b).cmp(&sort_key(a)).then_with(|| a.title.cmp(&b.title)));
    pages
}

/// One page of the list: `q` matches title or file (case-insensitive); `cursor` is an offset.
pub fn page_of(all: Vec<AnswerPage>, q: Option<&str>, limit: Option<usize>, cursor: Option<&str>) -> Value {
    let needle = q.map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let matched: Vec<AnswerPage> = match needle {
        Some(n) => all
            .into_iter()
            .filter(|p| p.title.to_lowercase().contains(&n) || p.file.to_lowercase().contains(&n))
            .collect(),
        None => all,
    };
    let total = matched.len();
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0).min(total);
    let end = (start + limit).min(total);
    let next = (end < total).then(|| end.to_string());
    json!({ "pages": matched[start..end], "nextCursor": next, "total": total })
}

/// The listed page with this id, if any. The id is only compared, never joined onto a path.
pub fn find(home: &Path, id: &str) -> Option<AnswerPage> {
    if !plain_file_name(id) {
        return None;
    }
    scan(home).into_iter().find(|p| p.id == id)
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    limit: Option<usize>,
    cursor: Option<String>,
    q: Option<String>,
}

async fn list(Query(q): Query<ListQuery>) -> Json<Value> {
    let pages = tokio::task::spawn_blocking(|| am_home().map(|h| scan(&h)).unwrap_or_default())
        .await
        .unwrap_or_default();
    Json(page_of(pages, q.q.as_deref(), q.limit, q.cursor.as_deref()))
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

async fn html(AxPath(id): AxPath<String>) -> Response {
    let found = tokio::task::spawn_blocking(move || {
        let page = am_home().and_then(|h| find(&h, &id))?;
        let size = std::fs::metadata(&page.path).ok()?.len();
        if size > MAX_HTML_BYTES {
            return Some(Err(size));
        }
        std::fs::read(&page.path).ok().map(Ok)
    })
    .await
    .ok()
    .flatten();
    match found {
        None => error(StatusCode::NOT_FOUND, "not_found", "No answer page with that id on this computer."),
        Some(Err(_)) => error(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "This page is too large to show here. Open it in the browser."),
        Some(Ok(bytes)) => {
            let mut res = bytes.into_response();
            let h = res.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            // Opened directly on the runtime's origin, the page runs sandboxed (opaque origin),
            // never with this API's origin.
            h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox allow-scripts allow-popups"));
            res
        }
    }
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/answer-pages", get(list))
        .route("/answer-pages/:id/html", get(html))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn page(title: &str) -> String {
        format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>x</body></html>")
    }

    fn home() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let h = t.path();
        fs::create_dir_all(h.join("published")).unwrap();
        fs::create_dir_all(h.join("pages")).unwrap();
        fs::write(h.join("published/Shipped-plan.html"), page("Shipped plan")).unwrap();
        fs::write(h.join("pages/Shipped-plan-20261101-090000.html"), page("Shipped plan")).unwrap();
        fs::write(h.join("pages/Draft-review-20261102-090000.html"), page("Draft review &amp; notes")).unwrap();
        fs::write(h.join("pages/plan-Next-step-20261103-090000.html"), page("plan: Next step")).unwrap();
        fs::write(h.join("secret.html"), page("outside")).unwrap();
        fs::write(
            h.join("artifacts-manifest.json"),
            r#"[
              {"title":"Shipped plan","file":"Shipped-plan.html","publishedAt":"2026-11-01T10:00:00.000Z","kind":"plan","lead":"What shipped"},
              {"title":"Gone","file":"Gone.html","publishedAt":"2026-11-05T10:00:00.000Z"},
              {"title":"Escape","file":"../secret.html","publishedAt":"2026-11-06T10:00:00.000Z"}
            ]"#,
        )
        .unwrap();
        t
    }

    #[test]
    fn lists_published_and_unpublished_pages_once() {
        let t = home();
        let pages = scan(t.path());
        let ids: Vec<&str> = pages.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"Shipped-plan"));
        assert!(ids.contains(&"Draft-review-20261102-090000"));
        assert!(!ids.iter().any(|i| i.starts_with("Shipped-plan-")), "source of a published page listed twice");
        assert!(!ids.contains(&"Gone"), "entry with no published copy");
        assert!(!pages.iter().any(|p| p.file.contains("..")));
        let shipped = pages.iter().find(|p| p.id == "Shipped-plan").unwrap();
        assert_eq!(shipped.url.as_deref(), Some("https://artifacts.allternit.com/Shipped-plan.html"));
        assert!(!shipped.local);
        let draft = pages.iter().find(|p| p.id.starts_with("Draft-review")).unwrap();
        assert!(draft.local && draft.url.is_none());
        assert_eq!(draft.title, "Draft review & notes");
        let plan = pages.iter().find(|p| p.id.starts_with("plan-")).unwrap();
        assert_eq!(plan.kind.as_deref(), Some("plan"));
    }

    #[test]
    fn find_rejects_traversal_and_unknown_ids() {
        let t = home();
        assert!(find(t.path(), "../secret").is_none());
        assert!(find(t.path(), "..%2Fsecret").is_none());
        assert!(find(t.path(), "secret").is_none());
        assert!(find(t.path(), "Shipped-plan").is_some());
    }

    #[test]
    fn pages_and_filters() {
        let t = home();
        let v = page_of(scan(t.path()), None, Some(2), None);
        assert_eq!(v["pages"].as_array().unwrap().len(), 2);
        assert_eq!(v["nextCursor"], "2");
        let v = page_of(scan(t.path()), None, Some(2), Some("2"));
        assert_eq!(v["nextCursor"], Value::Null);
        let v = page_of(scan(t.path()), Some("DRAFT"), None, None);
        assert_eq!(v["total"], 1);
    }

    #[test]
    fn render_slug_strips_only_the_stamp() {
        assert_eq!(render_slug("A-page-20261119-160919"), "A-page");
        assert_eq!(render_slug("A-page"), "A-page");
        assert_eq!(render_slug("20261119-160919"), "20261119-160919");
    }
}
