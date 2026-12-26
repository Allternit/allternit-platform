//! Content-addressed app bundles (Allternit Apps, contract `allternit-apps-contract/1`
//! §2.1, §3.2, §4.1-§4.4; step B1). Migration 201.
//!
//! * Blobs are keyed by sha256 in R2 (`allternit-user-files`, `bundles/sha256/<hash>`)
//!   and shared across owners. `app_blob_owners` records who uploaded a blob; only
//!   those rows count toward an owner's storage, together with Files bytes.
//! * [`begin`] validates the file list against §4.2 before it signs anything, records
//!   the open bundle and its file rows, and returns a presigned PUT for each blob the
//!   platform does not hold yet. Each PUT is signed for the exact size and for
//!   `x-amz-checksum-sha256`, so R2 refuses bytes that do not match the hash.
//! * [`commit`] checks the manifest (§4.1 schema plus the server rules), confirms
//!   every new blob in R2 (size and stored SHA-256), records the uploader's quota
//!   rows, stores the canonical manifest as a blob and marks the bundle committed.
//!   The manifest blob is referenced by `app_bundles.manifest_sha256` (not by a file
//!   row): an orphan sweep must keep blobs referenced either way.
//! * [`copy_for_install`] copies a committed bundle's rows for another owner (C1's
//!   install). No bytes move and no quota rows are added.

use crate::error::ApiError;
use crate::services::r2::{ObjectStore, R2Error};
use crate::services::user_files;
use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

pub const BUCKET: &str = user_files::BUCKET;
const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;
pub const MAX_FILES: usize = 20_000;
pub const MAX_BUNDLE_BYTES: u64 = 2 * GB;
pub const MAX_PATH_BYTES: usize = 512;
pub const OPEN_TTL_HOURS: i64 = 24;
/// `artifact_versions.body_format` of a bundle app version (body = manifest JSON).
pub const MANIFEST_BODY_FORMAT: &str = "application/vnd.allternit.bundle+json";
/// Content type every blob PUT is signed with; the served type comes from [`mime_for_path`].
pub const BLOB_CONTENT_TYPE: &str = "application/octet-stream";
const HEAD_CONCURRENCY: usize = 16;

// ----------------------------------------------------------------- errors

/// A refusal the route turns into `{ error, message, ...extra }` (contract §1, §9).
#[derive(Debug)]
pub struct Refusal {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub extra: Value,
}

#[derive(Debug)]
pub enum Failure {
    Refused(Refusal),
    Api(ApiError),
}
impl From<sqlx::Error> for Failure {
    fn from(e: sqlx::Error) -> Self {
        Failure::Api(e.into())
    }
}
impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        Failure::Api(e)
    }
}

fn refuse(status: u16, code: &'static str, message: impl Into<String>) -> Failure {
    refuse_with(status, code, message, json!({}))
}

fn refuse_with(status: u16, code: &'static str, message: impl Into<String>, extra: Value) -> Failure {
    Failure::Refused(Refusal {
        status,
        code,
        message: message.into(),
        extra,
    })
}

fn not_found() -> Failure {
    refuse(404, "not_found", "We couldn't find that.")
}

fn bad_request(errors: Vec<Value>) -> Failure {
    refuse_with(400, "bad_request", "That request wasn't valid.", json!({ "errors": errors }))
}

fn r2_failure(e: R2Error) -> Failure {
    if !matches!(e, R2Error::Unavailable) {
        tracing::warn!(error = %e, "app bundles: R2 call failed");
    }
    refuse(503, "unavailable", "File storage is not available right now. Try again.")
}

fn issue(path: impl Into<String>, message: impl Into<String>) -> Value {
    json!({ "path": path.into(), "message": message.into() })
}

// ----------------------------------------------------------------- names, paths, types

/// A bundle host label: exactly 32 lowercase hex characters (§4.5). Slugs and
/// hosted-site subdomains must never take this form (§0.2.1).
pub fn is_bundle_host_label(label: &str) -> bool {
    label.len() == 32 && label.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 'bnd_' + 16 hex.
pub fn new_bundle_id() -> String {
    format!("bnd_{}", hex::encode(rand::random::<[u8; 8]>()))
}

/// A fresh host id: 128 random bits as 32 lowercase hex, never derived from an id.
pub fn mint_host_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

pub fn blob_key(sha256: &str) -> String {
    format!("bundles/sha256/{sha256}")
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// §4.2 path rule: at most 512 bytes, relative, `/` separators, no `..` segment,
/// no backslash or NUL. Case-sensitive.
pub fn check_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        return Err("A path can't be empty.");
    }
    if path.len() > MAX_PATH_BYTES {
        return Err("A path is at most 512 bytes.");
    }
    if path.starts_with('/') {
        return Err("A path can't start with '/'.");
    }
    if path.contains('\\') || path.contains('\0') {
        return Err("A path can't contain a backslash or NUL.");
    }
    if path.split('/').any(|seg| seg == "..") {
        return Err("A path can't contain '..'.");
    }
    Ok(())
}

/// The served type for a path, by extension (§4.2). Bare type, no parameters:
/// the server adds `charset=utf-8` to text types when it serves them.
pub fn mime_for_path(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() || name.starts_with('.') => ext.to_ascii_lowercase(),
        _ => String::new(),
    };
    match ext.as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" | "cjs" => "text/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "wasm" => "application/wasm",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Canonical JSON for hashing (§4.1): keys sorted, UTF-8, no insignificant whitespace.
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            out.push('{');
            for (i, (k, val)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                write_canonical(val, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

// ----------------------------------------------------------------- manifest schema (§4.1)

const MANIFEST_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://api.allternit.com/schemas/allternit-app-bundle-1.json",
  "title": "Allternit app bundle manifest",
  "type": "object",
  "additionalProperties": false,
  "required": ["schema", "name", "version", "entry", "files", "tier"],
  "properties": {
    "schema": { "const": "allternit-app-bundle/1" },
    "name": { "type": "string", "minLength": 1, "maxLength": 80 },
    "version": { "type": "string", "pattern": "^[0-9]+\\.[0-9]+\\.[0-9]+$" },
    "entry": { "$ref": "#/$defs/path" },
    "files": {
      "type": "array", "minItems": 1, "maxItems": 20000,
      "items": {
        "type": "object", "additionalProperties": false,
        "required": ["path", "sha256", "size", "mime"],
        "properties": {
          "path": { "$ref": "#/$defs/path" },
          "sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
          "size": { "type": "integer", "minimum": 0 },
          "mime": { "type": "string", "pattern": "^[a-z0-9.+-]+/[a-z0-9.+-]+$" }
        }
      }
    },
    "tier": { "enum": ["browser", "app", "full"] },
    "capabilities": {
      "type": "object", "additionalProperties": false,
      "properties": {
        "storage": { "type": "boolean" },
        "ai": { "type": "boolean" },
        "tasks": { "type": "boolean" },
        "events": { "type": "boolean" },
        "connectors": {
          "type": "array",
          "items": { "type": "object", "additionalProperties": false, "required": ["connector", "tools"],
            "properties": { "connector": { "type": "string" }, "tools": { "type": "array", "items": { "type": "string" } },
                            "optional": { "type": "boolean", "default": false } } }
        },
        "computer": { "type": "boolean", "description": "true when jobs[] has any kind=computer job" },
        "speech": { "type": "object", "additionalProperties": false, "properties": { "interpret": { "type": "boolean" } } },
        "context": { "type": "boolean" },
        "session": { "type": "boolean" }
      }
    },
    "jobs": {
      "type": "array", "maxItems": 64,
      "items": {
        "type": "object", "additionalProperties": false,
        "required": ["name", "kind", "effect", "args_schema", "consent"],
        "properties": {
          "name": { "type": "string", "pattern": "^[a-z][a-z0-9_]*(\\.[a-z][a-z0-9_]*){1,4}$" },
          "kind": { "enum": ["computer", "connector"] },
          "effect": { "enum": ["read", "write", "order"] },
          "args_schema": { "type": "object", "description": "JSON Schema (draft 2020-12) of the args object" },
          "result_schema": { "type": "object" },
          "entry": { "$ref": "#/$defs/path", "description": "computer jobs: the script under jobs/" },
          "connector": { "type": "string", "description": "connector jobs: connector id" },
          "tool": { "type": "string", "description": "connector jobs: tool name" },
          "timeout_ms": { "type": "integer", "minimum": 1000, "maximum": 600000, "default": 30000 },
          "consent": { "type": "string", "maxLength": 240, "description": "plain-English line shown once per job" },
          "paper_only": { "type": "boolean", "default": false },
          "idempotent": { "type": "boolean", "default": false }
        },
        "allOf": [
          { "if": { "properties": { "kind": { "const": "computer" } } }, "then": { "required": ["entry"] } },
          { "if": { "properties": { "kind": { "const": "connector" } } }, "then": { "required": ["connector", "tool"] } }
        ]
      }
    },
    "saves": {
      "type": "object", "additionalProperties": false,
      "properties": { "localStorage": { "type": "array", "maxItems": 32, "items": { "type": "string", "maxLength": 120, "description": "key glob; * only, no regex" } } }
    },
    "frame_allow": { "type": "array", "uniqueItems": true, "items": { "enum": ["fullscreen", "gamepad", "autoplay", "clipboard-write"] } },
    "csp_connect": { "type": "array", "maxItems": 16, "items": { "type": "string", "pattern": "^https://[a-z0-9.*-]+(:[0-9]+)?$" }, "description": "extra origins the bundle may connect to; default is its own origin only" },
    "icons": {
      "type": "object", "additionalProperties": false,
      "properties": { "svg": { "$ref": "#/$defs/path" },
        "png": { "type": "object", "additionalProperties": false, "properties": { "1x": { "$ref": "#/$defs/path" }, "2x": { "$ref": "#/$defs/path" }, "3x": { "$ref": "#/$defs/path" } } } }
    },
    "widget": { "type": "object", "additionalProperties": false, "required": ["path"], "properties": { "path": { "$ref": "#/$defs/path" } } },
    "session": { "$ref": "#/$defs/session" },
    "host_view": { "enum": ["interpret"], "description": "catalog releases only; the server refuses it on any other upload" },
    "$defs": { "type": "object", "description": "shared sub-schemas that jobs[].args_schema may $ref; inlined by the packing tool before commit" },
    "consent": {
      "type": "object", "additionalProperties": false,
      "properties": { "summary": { "type": "string", "maxLength": 400 },
        "extra": { "type": "array", "maxItems": 8, "items": { "type": "object", "required": ["id", "text"], "properties": { "id": { "type": "string" }, "text": { "type": "string", "maxLength": 240 } } } } }
    }
  },
  "$defs": {
    "path": { "type": "string", "maxLength": 512, "pattern": "^(?!/)(?!.*(^|/)\\.\\.(/|$))[^\\\\\\u0000]+$" },
    "session": {
      "type": "object", "additionalProperties": false, "required": ["tools", "modes", "default_mode"],
      "properties": {
        "tools": { "type": "array", "minItems": 1, "maxItems": 32, "items": { "$ref": "#/$defs/sessionTool" } },
        "modes": { "type": "array", "items": { "enum": ["watch", "ask", "auto"] }, "minItems": 1, "uniqueItems": true },
        "default_mode": { "enum": ["watch", "ask", "auto"] },
        "auto_requires": { "enum": ["none", "paper"], "default": "none" },
        "dock": { "enum": ["right", "bottom"], "default": "right" },
        "instructions": { "$ref": "#/$defs/path", "description": "markdown file the agent reads as the app's rules" }
      }
    },
    "sessionTool": {
      "type": "object", "additionalProperties": false, "required": ["name", "kind", "effect", "description", "input_schema"],
      "properties": {
        "name": { "type": "string", "pattern": "^[a-z][a-z0-9_]{1,48}$" },
        "kind": { "enum": ["job", "page"] },
        "effect": { "enum": ["read", "write", "order"] },
        "description": { "type": "string", "maxLength": 300 },
        "input_schema": { "type": "object" },
        "job": { "type": "string", "description": "kind=job: a name from jobs[]" },
        "page_method": { "type": "string", "description": "kind=page: the method the page registers with session.onTool" },
        "timeout_ms": { "type": "integer", "minimum": 500, "maximum": 120000, "default": 15000 }
      },
      "allOf": [
        { "if": { "properties": { "kind": { "const": "job" } } }, "then": { "required": ["job"] } },
        { "if": { "properties": { "kind": { "const": "page" } } }, "then": { "required": ["page_method"] } }
      ]
    }
  }
}"##;

fn manifest_validator() -> &'static jsonschema::Validator {
    static V: OnceLock<jsonschema::Validator> = OnceLock::new();
    V.get_or_init(|| {
        let schema: Value = serde_json::from_str(MANIFEST_SCHEMA).expect("manifest schema is JSON");
        jsonschema::validator_for(&schema).expect("manifest schema compiles")
    })
}

fn effect_rank(effect: &str) -> u8 {
    match effect {
        "read" => 0,
        "write" => 1,
        _ => 2,
    }
}

/// §4.1 schema plus the server rules. `files` is the begin list (path -> (sha256, size));
/// `entry` the bundle's entry. Returns every problem as `{path, message}`.
pub fn validate_manifest(manifest: &Value, files: &BTreeMap<String, (String, u64)>, entry: &str, staff: bool) -> Vec<Value> {
    let mut errors: Vec<Value> = manifest_validator()
        .iter_errors(manifest)
        .map(|e| issue(e.instance_path().to_string(), e.to_string()))
        .collect();
    if !errors.is_empty() {
        return errors;
    }

    // Files: exactly the begin list (path, sha256, size), unique paths.
    let mut seen: BTreeMap<String, (String, u64)> = BTreeMap::new();
    for (i, f) in manifest["files"].as_array().into_iter().flatten().enumerate() {
        let path = f["path"].as_str().unwrap_or_default().to_string();
        if f["mime"].as_str() != Some(mime_for_path(&path)) {
            errors.push(issue(format!("/files/{i}/mime"), "The file type must match its extension."));
        }
        let sha = f["sha256"].as_str().unwrap_or_default().to_string();
        let size = f["size"].as_u64().unwrap_or_default();
        if seen.insert(path.clone(), (sha, size)).is_some() {
            errors.push(issue(format!("/files/{i}/path"), "This path is listed twice."));
        }
    }
    if &seen != files {
        let changed = seen.iter().filter(|(p, v)| files.get(*p) != Some(*v)).map(|(p, _)| p.clone());
        let dropped = files.keys().filter(|p| !seen.contains_key(*p)).cloned();
        let list: Vec<String> = changed.chain(dropped).take(20).collect();
        errors.push(issue(
            "/files",
            format!("Files don't match the upload that started this bundle: {}", list.join(", ")),
        ));
    }

    let entry_field = manifest["entry"].as_str().unwrap_or_default();
    if entry_field != entry {
        errors.push(issue("/entry", "The entry doesn't match the upload that started this bundle."));
    }
    if !files.contains_key(entry_field) {
        errors.push(issue("/entry", "The entry isn't one of the files."));
    } else if mime_for_path(entry_field) != "text/html" {
        errors.push(issue("/entry", "The entry must be an HTML file."));
    }

    let mut need_file = |ptr: &str, v: &Value| {
        if let Some(p) = v.as_str() {
            if !files.contains_key(p) {
                errors.push(issue(ptr, format!("{p} isn't one of the files.")));
            }
        }
    };
    need_file("/icons/svg", &manifest["icons"]["svg"]);
    for k in ["1x", "2x", "3x"] {
        need_file(&format!("/icons/png/{k}"), &manifest["icons"]["png"][k]);
    }
    need_file("/widget/path", &manifest["widget"]["path"]);
    need_file("/session/instructions", &manifest["session"]["instructions"]);

    let mut jobs: HashMap<&str, &str> = HashMap::new();
    for (i, job) in manifest["jobs"].as_array().into_iter().flatten().enumerate() {
        let name = job["name"].as_str().unwrap_or_default();
        let effect = job["effect"].as_str().unwrap_or_default();
        if jobs.insert(name, effect).is_some() {
            errors.push(issue(format!("/jobs/{i}/name"), "Two jobs have this name."));
        }
        if let Some(p) = job["entry"].as_str() {
            if !files.contains_key(p) {
                errors.push(issue(format!("/jobs/{i}/entry"), format!("{p} isn't one of the files.")));
            }
        }
        if job["paper_only"].as_bool() == Some(true) && effect == "read" {
            errors.push(issue(
                format!("/jobs/{i}/paper_only"),
                "paper_only is only allowed on write or order jobs.",
            ));
        }
    }
    for (i, tool) in manifest["session"]["tools"].as_array().into_iter().flatten().enumerate() {
        if tool["kind"] != "job" {
            continue;
        }
        let job = tool["job"].as_str().unwrap_or_default();
        match jobs.get(job) {
            None => errors.push(issue(format!("/session/tools/{i}/job"), format!("{job} isn't a declared job."))),
            Some(job_effect) => {
                if effect_rank(tool["effect"].as_str().unwrap_or_default()) < effect_rank(job_effect) {
                    errors.push(issue(
                        format!("/session/tools/{i}/effect"),
                        "A tool's effect can't be looser than its job's effect.",
                    ));
                }
            }
        }
    }

    if !staff {
        if manifest.get("host_view").is_some() {
            errors.push(issue("/host_view", "host_view is only allowed on catalog releases."));
        }
        if manifest["capabilities"].get("speech").is_some() {
            errors.push(issue("/capabilities/speech", "speech is only allowed on catalog releases."));
        }
    }
    errors
}

// ----------------------------------------------------------------- begin

#[derive(Debug, Clone, Deserialize)]
pub struct FileDecl {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub mime: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BeginRequest {
    pub entry: String,
    pub files: Vec<FileDecl>,
    #[serde(default)]
    pub staff: bool,
}

/// Bytes the owner uploaded to bundles (unique blobs, `app_blob_owners`).
pub async fn bundle_used_bytes(db: &PgPool, owner: &str) -> Result<u64, sqlx::Error> {
    let n: Option<i64> = sqlx::query_scalar("SELECT SUM(size_bytes)::bigint FROM app_blob_owners WHERE owner_id = $1")
        .bind(owner)
        .fetch_one(db)
        .await?;
    Ok(n.unwrap_or(0).max(0) as u64)
}

/// Files bytes plus bundle bytes: the plan total covers both (§4.2).
pub async fn account_used_bytes(db: &PgPool, owner: &str) -> Result<u64, sqlx::Error> {
    user_files::used_bytes(db, owner).await
}

fn quota_exceeded(total: u64) -> Failure {
    refuse_with(
        413,
        "quota_exceeded",
        "You're out of storage for this plan.",
        json!({ "limit_bytes": total }),
    )
}

/// Validated begin list: path -> (sha256, size), plus the unique blobs.
struct Checked {
    files: BTreeMap<String, (String, u64)>,
    blobs: BTreeMap<String, u64>,
    total: u64,
}

fn check_begin(req: &BeginRequest, file_cap: Option<u64>) -> Result<Checked, Failure> {
    if req.files.is_empty() {
        return Err(bad_request(vec![issue("/files", "A bundle needs at least one file.")]));
    }
    if req.files.len() > MAX_FILES {
        return Err(refuse_with(
            413,
            "too_large",
            format!("A bundle holds at most {MAX_FILES} files."),
            json!({ "limit_files": MAX_FILES }),
        ));
    }
    let mut errors = Vec::new();
    let mut files = BTreeMap::new();
    let mut blobs: BTreeMap<String, u64> = BTreeMap::new();
    let mut total: u64 = 0;
    for (i, f) in req.files.iter().enumerate() {
        if let Err(m) = check_path(&f.path) {
            errors.push(issue(format!("/files/{i}/path"), m));
        }
        if !f.mime.is_empty() && f.mime != mime_for_path(&f.path) {
            errors.push(issue(format!("/files/{i}/mime"), "The file type must match its extension."));
        }
        if !is_sha256(&f.sha256) {
            errors.push(issue(format!("/files/{i}/sha256"), "sha256 is 64 lowercase hex characters."));
        }
        if files.insert(f.path.clone(), (f.sha256.clone(), f.size)).is_some() {
            errors.push(issue(format!("/files/{i}/path"), "This path is listed twice."));
        }
        if blobs.get(&f.sha256).is_some_and(|size| *size != f.size) {
            errors.push(issue(format!("/files/{i}/size"), "The same sha256 is listed with two sizes."));
        } else {
            blobs.insert(f.sha256.clone(), f.size);
        }
        if let Some(cap) = file_cap {
            if f.size > cap {
                return Err(refuse_with(
                    413,
                    "too_large",
                    format!("That file is too big for your plan. Files can be up to {} MB.", cap / MB),
                    json!({ "path": f.path, "limit_bytes": cap }),
                ));
            }
        }
        total = total.saturating_add(f.size);
    }
    if !files.contains_key(&req.entry) {
        errors.push(issue("/entry", "The entry isn't one of the files."));
    } else if mime_for_path(&req.entry) != "text/html" {
        errors.push(issue("/entry", "The entry must be an HTML file."));
    }
    if !errors.is_empty() {
        return Err(bad_request(errors));
    }
    if total > MAX_BUNDLE_BYTES {
        return Err(refuse_with(
            413,
            "too_large",
            "A bundle can be at most 2 GB.",
            json!({ "limit_bytes": MAX_BUNDLE_BYTES }),
        ));
    }
    Ok(Checked { files, blobs, total })
}

async fn bundle_files(db: &PgPool, id: &str) -> Result<BTreeMap<String, (String, u64)>, sqlx::Error> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as("SELECT path, sha256, size_bytes FROM app_bundle_files WHERE bundle_id = $1")
        .bind(id)
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().map(|(p, s, z)| (p, (s, z.max(0) as u64))).collect())
}

/// `POST /api/v1/app-bundles/begin`. `is_staff` is the caller's staff gate; a
/// `staff: true` request from anyone else is refused.
pub async fn begin(
    db: &PgPool,
    store: &dyn ObjectStore,
    owner: &str,
    plan_id: &str,
    is_staff: bool,
    req: BeginRequest,
    now: DateTime<Utc>,
) -> Result<Value, Failure> {
    if req.staff && !is_staff {
        return Err(refuse(403, "not_entitled", "Not available on your account yet."));
    }
    let caps = user_files::caps_for_plan(plan_id);
    let checked = check_begin(&req, (!req.staff).then_some(caps.file_bytes))?;

    // Blobs already held (verified) are not uploaded again. A known hash with
    // another size means the request is wrong.
    let shas: Vec<String> = checked.blobs.keys().cloned().collect();
    let known: Vec<(String, i64)> =
        sqlx::query_as("SELECT sha256, size_bytes FROM app_blobs WHERE sha256 = ANY($1) AND verified_at IS NOT NULL")
            .bind(&shas)
            .fetch_all(db)
            .await?;
    let known: HashMap<String, u64> = known.into_iter().map(|(s, z)| (s, z.max(0) as u64)).collect();
    let mut errors = Vec::new();
    for (sha, size) in &checked.blobs {
        if known.get(sha).is_some_and(|k| k != size) {
            errors.push(issue("/files", format!("{sha} is stored with a different size.")));
        }
    }
    if !errors.is_empty() {
        return Err(bad_request(errors));
    }
    let missing: Vec<(String, u64)> = checked
        .blobs
        .iter()
        .filter(|(s, _)| !known.contains_key(*s))
        .map(|(s, z)| (s.clone(), *z))
        .collect();
    let new_bytes: u64 = missing.iter().map(|(_, z)| *z).sum();

    if !req.staff && account_used_bytes(db, owner).await?.saturating_add(new_bytes) > caps.total_bytes {
        return Err(quota_exceeded(caps.total_bytes));
    }
    if new_bytes > 0 {
        if let Some(total) = user_files::global_usage(store).await {
            if total.saturating_add(new_bytes) > user_files::GLOBAL_R2_CEILING_BYTES {
                return Err(refuse(413, "quota_exceeded", "Storage is full right now. Try again later."));
            }
        }
    }

    // Sign before writing, so a storage outage leaves no rows.
    let put_expires = now + ChronoDuration::seconds(user_files::PUT_TTL.as_secs() as i64);
    let mut missing_out = Vec::with_capacity(missing.len());
    for (sha, size) in &missing {
        let url = store
            .presign_put_sha256(BUCKET, &blob_key(sha), user_files::PUT_TTL, BLOB_CONTENT_TYPE, *size, sha)
            .map_err(r2_failure)?;
        let checksum = crate::services::r2::sha256_hex_to_b64(sha).unwrap_or_default();
        missing_out.push(json!({
            "sha256": sha,
            "size": size,
            "put_url": url,
            "headers": { "Content-Type": BLOB_CONTENT_TYPE, "x-amz-checksum-sha256": checksum },
            "expires_at": rfc3339(put_expires),
        }));
    }

    // Serialize identical begins, including retries after many other uploads.
    let fingerprint = sha256_hex(
        serde_json::to_vec(&(&req.entry, req.staff, &checked.files))
            .expect("string keys")
            .as_slice(),
    );
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 202))")
        .bind(format!("{owner}:{fingerprint}"))
        .execute(&mut *tx)
        .await?;
    let existing: Option<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, expires_at FROM app_bundles WHERE owner_id = $1 AND upload_fingerprint = $2 AND state = 'open' AND expires_at > $3 FOR UPDATE")
        .bind(owner).bind(&fingerprint).bind(now).fetch_optional(&mut *tx).await?;
    let (bundle_id, expires_at) = match existing {
        Some(pair) => pair,
        None => {
            let id = new_bundle_id();
            let exp = now + ChronoDuration::hours(OPEN_TTL_HOURS);
            sqlx::query(
                "INSERT INTO app_bundles (id, owner_id, state, entry, total_bytes, file_count, staff, expires_at, created_at, upload_fingerprint) \
                 VALUES ($1, $2, 'open', $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(&id)
            .bind(owner)
            .bind(&req.entry)
            .bind(checked.total as i64)
            .bind(checked.files.len() as i32)
            .bind(req.staff)
            .bind(exp)
            .bind(now)
            .bind(&fingerprint)
            .execute(&mut *tx)
            .await?;
            let (b_sha, b_size, b_key): (Vec<String>, Vec<i64>, Vec<String>) = checked
                .blobs
                .iter()
                .map(|(s, z)| (s.clone(), *z as i64, blob_key(s)))
                .fold((vec![], vec![], vec![]), |mut acc, (s, z, k)| {
                    acc.0.push(s);
                    acc.1.push(z);
                    acc.2.push(k);
                    acc
                });
            // An unverified row takes the latest declared size; a verified one never changes.
            sqlx::query(
                "INSERT INTO app_blobs (sha256, size_bytes, r2_key) \
                 SELECT s, z, k FROM UNNEST($1::text[], $2::bigint[], $3::text[]) AS t(s, z, k) \
                 ON CONFLICT (sha256) DO UPDATE SET size_bytes = EXCLUDED.size_bytes WHERE app_blobs.verified_at IS NULL",
            )
            .bind(&b_sha)
            .bind(&b_size)
            .bind(&b_key)
            .execute(&mut *tx)
            .await?;
            let mut f_path = Vec::with_capacity(checked.files.len());
            let mut f_sha = Vec::with_capacity(checked.files.len());
            let mut f_size = Vec::with_capacity(checked.files.len());
            let mut f_mime = Vec::with_capacity(checked.files.len());
            for (p, (s, z)) in &checked.files {
                f_path.push(p.clone());
                f_sha.push(s.clone());
                f_size.push(*z as i64);
                f_mime.push(mime_for_path(p).to_string());
            }
            sqlx::query(
                "INSERT INTO app_bundle_files (bundle_id, path, sha256, size_bytes, mime) \
                 SELECT $1, p, s, z, m FROM UNNEST($2::text[], $3::text[], $4::bigint[], $5::text[]) AS t(p, s, z, m)",
            )
            .bind(&id)
            .bind(&f_path)
            .bind(&f_sha)
            .bind(&f_size)
            .bind(&f_mime)
            .execute(&mut *tx)
            .await?;
            (id, exp)
        }
    };

    tx.commit().await?;
    Ok(json!({
        "bundle_id": bundle_id,
        "expires_at": rfc3339(expires_at),
        "have": checked.blobs.len() - missing.len(),
        "missing": missing_out,
    }))
}

// ----------------------------------------------------------------- bundle rows

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BundleRow {
    pub id: String,
    pub owner_id: String,
    pub state: String,
    pub entry: String,
    pub total_bytes: i64,
    pub file_count: i32,
    pub manifest_sha256: Option<String>,
    pub source_bundle_id: Option<String>,
    pub staff: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

const BUNDLE_COLS: &str = "id, owner_id, state, entry, total_bytes, file_count, manifest_sha256, source_bundle_id, staff, expires_at";

/// The caller's own bundle; another account's, a deleted one or an expired open
/// one answers 404 (§1 ownership rule).
pub async fn find_owned(db: &PgPool, owner: &str, id: &str, now: DateTime<Utc>) -> Result<BundleRow, Failure> {
    let row: Option<BundleRow> = sqlx::query_as(&format!(
        "SELECT {BUNDLE_COLS} FROM app_bundles WHERE id = $1 AND owner_id = $2 AND state <> 'deleted'"
    ))
    .bind(id)
    .bind(owner)
    .fetch_optional(db)
    .await?;
    match row {
        Some(r) if r.state == "open" && r.expires_at.is_some_and(|e| e <= now) => Err(not_found()),
        Some(r) => Ok(r),
        None => Err(not_found()),
    }
}

/// The canonical manifest of a committed bundle, read back from its blob.
pub async fn read_manifest(store: &dyn ObjectStore, manifest_sha256: &str) -> Result<Value, Failure> {
    let raw = store.get(BUCKET, &blob_key(manifest_sha256)).await.map_err(r2_failure)?;
    let raw = raw.ok_or_else(|| {
        tracing::warn!(sha256 = manifest_sha256, "app bundles: manifest blob is missing");
        refuse(503, "unavailable", "This app's package can't be read right now. Try again.")
    })?;
    if sha256_hex(&raw) != manifest_sha256 {
        tracing::warn!(sha256 = manifest_sha256, "app bundles: manifest blob does not match its hash");
        return Err(refuse(503, "unavailable", "This app's package can't be read right now. Try again."));
    }
    serde_json::from_slice(&raw).map_err(|_| refuse(503, "unavailable", "This app's package can't be read right now. Try again."))
}

/// `GET /api/v1/app-bundles/:id` for a row the caller owns (see [`find_owned`]).
pub async fn describe(store: &dyn ObjectStore, row: &BundleRow) -> Result<Value, Failure> {
    let manifest = match (&row.state[..], &row.manifest_sha256) {
        ("committed", Some(sha)) => read_manifest(store, sha).await?,
        _ => Value::Null,
    };
    Ok(json!({
        "id": row.id,
        "state": row.state,
        "entry": row.entry,
        "total_bytes": row.total_bytes,
        "file_count": row.file_count,
        "manifest": manifest,
    }))
}

// ----------------------------------------------------------------- commit

fn commit_reply(row_id: &str, total: i64, count: i32, sha: &str) -> Value {
    json!({ "bundle_id": row_id, "total_bytes": total, "file_count": count, "manifest_sha256": sha })
}

/// `POST /api/v1/app-bundles/:id/commit`.
pub async fn commit(
    db: &PgPool,
    store: &dyn ObjectStore,
    owner: &str,
    plan_id: &str,
    id: &str,
    manifest: Value,
    now: DateTime<Utc>,
) -> Result<Value, Failure> {
    let row = find_owned(db, owner, id, now).await?;
    let canonical = canonical_json(&manifest);
    let manifest_sha = sha256_hex(canonical.as_bytes());
    if row.state == "committed" {
        return match &row.manifest_sha256 {
            Some(s) if *s == manifest_sha => Ok(commit_reply(&row.id, row.total_bytes, row.file_count, s)),
            _ => Err(refuse(409, "already_done", "That already finished.")),
        };
    }

    let files = bundle_files(db, &row.id).await?;
    let errors = validate_manifest(&manifest, &files, &row.entry, row.staff);
    if !errors.is_empty() {
        return Err(refuse_with(
            422,
            "manifest_invalid",
            "This app's package isn't valid.",
            json!({ "errors": errors }),
        ));
    }

    // Confirm every blob not yet verified: present, declared size, matching SHA-256.
    let blobs: BTreeMap<String, u64> = files.values().map(|(s, z)| (s.clone(), *z)).collect();
    let shas: Vec<String> = blobs.keys().cloned().collect();
    let verified: BTreeSet<String> =
        sqlx::query_scalar::<_, String>("SELECT sha256 FROM app_blobs WHERE sha256 = ANY($1) AND verified_at IS NOT NULL")
            .bind(&shas)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    let to_check: Vec<(String, u64)> = blobs
        .iter()
        .filter(|(s, _)| !verified.contains(*s))
        .map(|(s, z)| (s.clone(), *z))
        .collect();
    let results: Vec<(String, u64, Result<Option<(u64, Option<String>)>, R2Error>)> = futures_util::stream::iter(to_check.iter().cloned())
        .map(|(sha, size)| async move {
            let r = store.head_sha256(BUCKET, &blob_key(&sha)).await;
            (sha, size, r)
        })
        .buffer_unordered(HEAD_CONCURRENCY)
        .collect()
        .await;
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for (sha, size, r) in results {
        match r.map_err(r2_failure)? {
            None => missing.push(sha),
            Some((actual, sum)) if actual != size || sum.as_deref() != Some(sha.as_str()) => mismatched.push(sha),
            Some(_) => {}
        }
    }
    if !mismatched.is_empty() {
        // A bad declaration is not authority to delete a shared object.
        mismatched.sort();
        return Err(refuse_with(
            422,
            "hash_mismatch",
            "A file didn't match its fingerprint. Upload it again.",
            json!({ "sha256": mismatched }),
        ));
    }
    if !missing.is_empty() {
        missing.sort();
        return Err(refuse_with(
            409,
            "bundle_incomplete",
            "Some files didn't finish uploading. Try again.",
            json!({ "missing": missing }),
        ));
    }

    // The canonical manifest is stored as its own content-addressed blob.
    let manifest_known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM app_blobs WHERE sha256 = $1 AND verified_at IS NOT NULL)")
        .bind(&manifest_sha)
        .fetch_one(db)
        .await?;
    if !manifest_known {
        store
            .put(BUCKET, &blob_key(&manifest_sha), canonical.as_bytes().to_vec(), "application/json")
            .await
            .map_err(r2_failure)?;
    }

    let total: i64 = files.values().map(|(_, z)| *z as i64).sum();
    let count = files.len() as i32;
    let mut tx = db.begin().await?;
    let used = user_files::locked_usage(&mut tx, owner).await?;
    // Another upload may have verified a shared hash since begin or HEAD.
    let locked: Vec<(String, i64, bool)> = sqlx::query_as(
        "SELECT sha256, size_bytes, verified_at IS NOT NULL FROM app_blobs WHERE sha256 = ANY($1) ORDER BY sha256 FOR UPDATE",
    )
    .bind(&shas)
    .fetch_all(&mut *tx)
    .await?;
    let mut newly = Vec::new();
    for (sha, size, known) in locked {
        let declared = blobs[&sha];
        if known && size as u64 != declared {
            return Err(refuse_with(422, "hash_mismatch", "A file size changed.", json!({"sha256": [sha]})));
        }
        if !known {
            newly.push((sha, declared));
        }
    }
    if !row.staff {
        let caps = user_files::caps_for_plan(plan_id);
        let adding: u64 = newly.iter().map(|(_, size)| *size).sum();
        if adding > 0 && used.saturating_add(adding) > caps.total_bytes {
            return Err(quota_exceeded(caps.total_bytes));
        }
    }
    sqlx::query(
        "INSERT INTO app_blobs (sha256, size_bytes, r2_key, verified_at) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (sha256) DO UPDATE SET verified_at = COALESCE(app_blobs.verified_at, EXCLUDED.verified_at), \
           size_bytes = CASE WHEN app_blobs.verified_at IS NULL THEN EXCLUDED.size_bytes ELSE app_blobs.size_bytes END, \
           orphaned_at = NULL",
    )
    .bind(&manifest_sha)
    .bind(canonical.len() as i64)
    .bind(blob_key(&manifest_sha))
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let n_sha: Vec<String> = newly.iter().map(|(s, _)| s.clone()).collect();
    let n_size: Vec<i64> = newly.iter().map(|(_, z)| *z as i64).collect();
    sqlx::query(
        "UPDATE app_blobs b SET verified_at = $3, size_bytes = t.z FROM UNNEST($1::text[], $2::bigint[]) AS t(s, z) \
         WHERE b.sha256 = t.s AND b.verified_at IS NULL",
    )
    .bind(&n_sha)
    .bind(&n_size)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE app_blobs SET orphaned_at = NULL WHERE sha256 = ANY($1) AND orphaned_at IS NOT NULL")
        .bind(&shas)
        .execute(&mut *tx)
        .await?;
    if !row.staff && !newly.is_empty() {
        // The committer uploaded these bytes: they count against this owner only.
        sqlx::query(
            "INSERT INTO app_blob_owners (sha256, owner_id, size_bytes, created_at) \
             SELECT s, $3, z, $4 FROM UNNEST($1::text[], $2::bigint[]) AS t(s, z) ON CONFLICT DO NOTHING",
        )
        .bind(&n_sha)
        .bind(&n_size)
        .bind(owner)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    let done = sqlx::query(
        "UPDATE app_bundles SET state = 'committed', total_bytes = $2, file_count = $3, manifest_sha256 = $4, \
           committed_at = $5, expires_at = NULL WHERE id = $1 AND state = 'open'",
    )
    .bind(&row.id)
    .bind(total)
    .bind(count)
    .bind(&manifest_sha)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() != 1 {
        // A concurrent commit won; answer as the idempotent repeat would.
        tx.rollback().await?;
        let again = find_owned(db, owner, id, now).await?;
        return match &again.manifest_sha256 {
            Some(s) if *s == manifest_sha && again.state == "committed" => {
                Ok(commit_reply(&again.id, again.total_bytes, again.file_count, s))
            }
            _ => Err(refuse(409, "already_done", "That already finished.")),
        };
    }
    tx.commit().await?;
    Ok(commit_reply(&row.id, total, count, &manifest_sha))
}

// ----------------------------------------------------------------- install copy (§4.4)

#[derive(Debug, Clone, PartialEq)]
pub struct CopiedBundle {
    pub bundle_id: String,
    pub source_bundle_id: String,
    pub manifest_sha256: String,
    pub entry: String,
    pub total_bytes: u64,
    pub file_count: u32,
}

/// Copies a committed bundle's rows for `new_owner` (C1's install, inside the
/// caller's transaction). The copy reuses the same blobs: no bytes move, no
/// quota rows are added, `staff` is false and `source_bundle_id` names the source.
/// Entitlement is the caller's check; an unknown or uncommitted source is 404.
pub async fn copy_for_install(
    conn: &mut PgConnection,
    source_id: &str,
    new_owner: &str,
    now: DateTime<Utc>,
) -> Result<CopiedBundle, Failure> {
    let src: Option<(String, i64, i32, Option<String>)> =
        sqlx::query_as("SELECT entry, total_bytes, file_count, manifest_sha256 FROM app_bundles WHERE id = $1 AND state = 'committed'")
            .bind(source_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((entry, total, count, Some(manifest_sha))) = src else {
        return Err(not_found());
    };
    let id = new_bundle_id();
    sqlx::query(
        "INSERT INTO app_bundles (id, owner_id, state, entry, total_bytes, file_count, manifest_sha256, source_bundle_id, staff, created_at, committed_at) \
         VALUES ($1, $2, 'committed', $3, $4, $5, $6, $7, false, $8, $8)",
    )
    .bind(&id)
    .bind(new_owner)
    .bind(&entry)
    .bind(total)
    .bind(count)
    .bind(&manifest_sha)
    .bind(source_id)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO app_bundle_files (bundle_id, path, sha256, size_bytes, mime) \
         SELECT $1, path, sha256, size_bytes, mime FROM app_bundle_files WHERE bundle_id = $2",
    )
    .bind(&id)
    .bind(source_id)
    .execute(&mut *conn)
    .await?;
    Ok(CopiedBundle {
        bundle_id: id,
        source_bundle_id: source_id.to_string(),
        manifest_sha256: manifest_sha,
        entry,
        total_bytes: total.max(0) as u64,
        file_count: count.max(0) as u32,
    })
}

#[cfg(test)]
#[path = "app_bundles_tests.rs"]
mod tests;
