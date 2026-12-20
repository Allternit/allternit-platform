//! Signed model pack manifest (plan step 154, decision D13). Pure logic: parse, signature,
//! digest, model selection, the disk rule and the slot registry schema. No I/O except what the
//! caller hands in, so all of it is unit tested.
//!
//! # Format
//!
//! The manifest is a TOML file (`os/model/pack/base.toml`), signed byte for byte with the same
//! scheme and key as the system update manifest (os/init `manifest.rs`, step 31): a raw 64-byte
//! Ed25519 signature in `<manifest>.sig`, verified against the raw 32-byte public key at
//! `/etc/allternit/update-pub.key`. TEST keys sign CI images, the production key signs release
//! images (os/provenance). Nothing in an unsigned or changed manifest is believed: the signature
//! is checked before the TOML is parsed.
//!
//! ```toml
//! schema = 1
//! name = "base"            # [a-z0-9._-]
//! version = 1              # monotonic integer; a lower version than the active slot is refused
//!
//! [[model]]
//! name = "qwen3.5-2b"      # unique, [a-z0-9._-]
//! roles = ["router", "judge"]   # each role names exactly one file across the pack
//! file = "qwen3.5-2b-q4_k_m.gguf" # file name inside the slot directory
//! licence = "Apache-2.0"
//! gated = false            # true: licence terms must be accepted (--accept-gated)
//! source = "https://..."   # https only (http only with allternit.ci=1)
//! sha256 = "<64 hex>"
//! size = 1400000000        # bytes, exact
//! resident = true          # the model service keeps it loaded; false = on demand
//! optional = false         # true: only with --optional (ASR/TTS)
//! verified = true          # false: placeholder values (step 153 fills them); never installed
//! ```
//!
//! With `verified = false` the `source`, `sha256` and `licence` fields may hold the placeholder
//! `UNVERIFIED`; such a model is listed by `verify` but refused by `plan`, `fetch` and `install`.
//!
//! The pack's identity is the SHA-256 of the manifest bytes (`digest`). os/authority admits an
//! install of exactly that manifest: action `os.pack.install:<digest>`.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use toml::{Table, Value as Toml};

pub const SCHEMA: i64 = 1;
pub const REGISTRY_SCHEMA: u64 = 1;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_MODELS: usize = 64;
/// No single model file is bigger than this (the largest 32 GB-machine coder is about 20 GB).
pub const MAX_FILE_BYTES: u64 = 64 << 30;
/// The authority action prefix; the action is this plus the manifest digest.
pub const ACTION_PREFIX: &str = "os.pack.install:";
/// The marker for a value step 153 has not filled yet.
pub const PLACEHOLDER: &str = "UNVERIFIED";
/// Free space kept on /state after a download: the larger of 1 GiB and 10 % of the bytes still
/// to fetch (llama.cpp, logs, receipts and the desktop store live on the same partition).
pub const MARGIN_MIN_BYTES: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub roles: Vec<String>,
    pub file: String,
    pub licence: String,
    pub gated: bool,
    pub source: String,
    pub sha256: String,
    pub size: u64,
    pub resident: bool,
    pub optional: bool,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    pub name: String,
    pub version: u64,
    pub models: Vec<Model>,
    /// SHA-256 (lowercase hex) of the exact manifest bytes.
    pub digest: String,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of the manifest bytes: the pack's identity.
pub fn digest(manifest: &[u8]) -> String {
    hex(&Sha256::digest(manifest))
}

/// The os/authority action that admits installing the manifest with this digest.
pub fn action(digest: &str) -> String {
    format!("{ACTION_PREFIX}{digest}")
}

/// 64 lowercase hex digits.
pub fn valid_digest(d: &str) -> bool {
    d.len() == 64 && d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `[a-z0-9._-]`, 1..=max bytes, not starting with `.` or `-`.
pub fn ident(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with('.')
        && !s.starts_with('-')
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_' || b == b'-')
}

/// A file name inside a slot directory: an ident that is not one of the slot's own files and
/// not a download in progress.
pub fn valid_file(s: &str) -> bool {
    ident(s, 128) && !s.ends_with(".part") && !RESERVED.contains(&s)
}

/// Names the slot directory uses for itself.
pub const RESERVED: [&str; 4] = ["pack.toml", "pack.toml.sig", "complete.json", "fetching.json"];

fn field<'a>(t: &'a Table, key: &str, ctx: &str) -> Result<&'a Toml, String> {
    t.get(key).ok_or_else(|| format!("{ctx} has no \"{key}\""))
}

fn text(t: &Table, key: &str, ctx: &str) -> Result<String, String> {
    match field(t, key, ctx)?.as_str() {
        Some(s) if !s.is_empty() && !s.contains('\n') && s.len() <= 512 => Ok(s.to_string()),
        _ => Err(format!("{ctx} \"{key}\" is not a one-line string")),
    }
}

fn flag(t: &Table, key: &str, ctx: &str, default: Option<bool>) -> Result<bool, String> {
    match (t.get(key), default) {
        (None, Some(d)) => Ok(d),
        (None, None) => Err(format!("{ctx} has no \"{key}\"")),
        (Some(v), _) => v.as_bool().ok_or_else(|| format!("{ctx} \"{key}\" is not true or false")),
    }
}

fn positive(t: &Table, key: &str, ctx: &str) -> Result<u64, String> {
    match field(t, key, ctx)?.as_integer() {
        Some(n) if n > 0 => Ok(n as u64),
        _ => Err(format!("{ctx} \"{key}\" is not a positive integer")),
    }
}

fn parse_model(t: &Table, i: usize) -> Result<Model, String> {
    let ctx = format!("model {i}");
    let name = text(t, "name", &ctx)?;
    if !ident(&name, 64) {
        return Err(format!("{ctx}: name \"{name}\" must be [a-z0-9._-]"));
    }
    let ctx = format!("model \"{name}\"");
    let roles = field(t, "roles", &ctx)?.as_array().ok_or_else(|| format!("{ctx} \"roles\" is not a list"))?;
    if roles.is_empty() || roles.len() > 8 {
        return Err(format!("{ctx} lists {} roles, want 1..=8", roles.len()));
    }
    let mut role_names = Vec::new();
    for r in roles {
        match r.as_str() {
            Some(r) if ident(r, 32) && !role_names.iter().any(|x| x == r) => role_names.push(r.to_string()),
            _ => return Err(format!("{ctx}: a role is not a unique [a-z0-9._-] name")),
        }
    }
    let file = text(t, "file", &ctx)?;
    if !valid_file(&file) {
        return Err(format!("{ctx}: file \"{file}\" must be a plain [a-z0-9._-] name"));
    }
    let size = positive(t, "size", &ctx)?;
    if size > MAX_FILE_BYTES {
        return Err(format!("{ctx}: size {size} is over the {MAX_FILE_BYTES}-byte limit"));
    }
    let verified = flag(t, "verified", &ctx, None)?;
    let licence = text(t, "licence", &ctx)?;
    let source = text(t, "source", &ctx)?;
    let sha256 = text(t, "sha256", &ctx)?.to_ascii_lowercase();
    if verified {
        // A verified model carries real values: no placeholder anywhere, a real hash, https.
        if licence.contains(PLACEHOLDER) || source.contains(PLACEHOLDER) {
            return Err(format!("{ctx} says verified = true but still has {PLACEHOLDER} values"));
        }
        if !valid_digest(&sha256) {
            return Err(format!("{ctx} \"sha256\" is not 64 hex digits"));
        }
        if !(source.starts_with("https://") || source.starts_with("http://")) {
            return Err(format!("{ctx} \"source\" is not an http(s) URL"));
        }
    } else if !(sha256 == PLACEHOLDER.to_ascii_lowercase() || valid_digest(&sha256)) {
        return Err(format!("{ctx} \"sha256\" is neither 64 hex digits nor {PLACEHOLDER}"));
    }
    Ok(Model {
        name,
        roles: role_names,
        file,
        licence,
        gated: flag(t, "gated", &ctx, None)?,
        source,
        sha256,
        size,
        resident: flag(t, "resident", &ctx, None)?,
        optional: flag(t, "optional", &ctx, Some(false))?,
        verified,
    })
}

/// Parse the manifest. Does not check the signature: use [`verified`].
pub fn parse(manifest: &[u8]) -> Result<Pack, String> {
    if manifest.len() > MAX_MANIFEST_BYTES {
        return Err(format!("pack manifest is over {MAX_MANIFEST_BYTES} bytes"));
    }
    let text_ = std::str::from_utf8(manifest).map_err(|_| "pack manifest is not UTF-8".to_string())?;
    let t: Table = toml::from_str(text_).map_err(|e| format!("pack manifest TOML: {e}"))?;
    if t.get("schema").and_then(Toml::as_integer) != Some(SCHEMA) {
        return Err(format!("pack manifest schema is not {SCHEMA}"));
    }
    let name = text(&t, "name", "pack manifest")?;
    if !ident(&name, 64) {
        return Err(format!("pack name \"{name}\" must be [a-z0-9._-]"));
    }
    let version = positive(&t, "version", "pack manifest")?;
    let list = field(&t, "model", "pack manifest")?.as_array().ok_or("pack manifest \"model\" is not a [[model]] list")?;
    if list.is_empty() || list.len() > MAX_MODELS {
        return Err(format!("pack manifest lists {} models, want 1..={MAX_MODELS}", list.len()));
    }
    let mut models: Vec<Model> = Vec::new();
    for (i, v) in list.iter().enumerate() {
        let m = parse_model(v.as_table().ok_or_else(|| format!("model {i} is not a table"))?, i)?;
        if models.iter().any(|o| o.name == m.name) {
            return Err(format!("model name \"{}\" appears twice", m.name));
        }
        if models.iter().any(|o| o.file == m.file) {
            return Err(format!("file \"{}\" appears twice", m.file));
        }
        if let Some(r) = m.roles.iter().find(|r| models.iter().any(|o| o.roles.contains(*r))) {
            return Err(format!("role \"{r}\" is claimed by two models"));
        }
        models.push(m);
    }
    Ok(Pack { name, version, models, digest: digest(manifest) })
}

/// Signature first, then the contents. A missing or empty signature is refused as unsigned.
pub fn verified(manifest: &[u8], sig: Option<&[u8]>, pubkey: &[u8]) -> Result<Pack, String> {
    let sig = sig.filter(|s| !s.is_empty()).ok_or("refusing an unsigned pack manifest (no signature)")?;
    allternit_init::manifest::verify_signature(manifest, sig, pubkey).map_err(|e| format!("refusing the pack manifest: {e}"))?;
    parse(manifest)
}

/// Role `r` is picked by `want` when it is `want` or a sub-role of it (`vision` picks
/// `vision.mmproj`, `router` picks `router.fast`).
fn role_picked(r: &str, want: &str) -> bool {
    r == want || (r.starts_with(want) && r.as_bytes().get(want.len()) == Some(&b'.'))
}

impl Pack {
    /// The models to install: with `only` empty every model that is not optional (plus the
    /// optional ones with `optional`); with `only`, the models holding one of those roles.
    pub fn select(&self, only: &[String], optional: bool) -> Result<Vec<&Model>, String> {
        let sel: Vec<&Model> = self
            .models
            .iter()
            .filter(|m| {
                if only.is_empty() {
                    !m.optional || optional
                } else {
                    m.roles.iter().any(|r| only.iter().any(|w| role_picked(r, w)))
                }
            })
            .collect();
        if let Some(w) = only.iter().find(|w| !self.models.iter().any(|m| m.roles.iter().any(|r| role_picked(r, w)))) {
            return Err(format!("no model in pack \"{}\" has role \"{w}\"", self.name));
        }
        if sel.is_empty() {
            return Err("no models selected".into());
        }
        Ok(sel)
    }

    pub fn by_name(&self, name: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.name == name)
    }
}

/// Every selected model must carry verified values, and a gated licence must be accepted.
pub fn check_installable(sel: &[&Model], accept_gated: bool) -> Result<(), String> {
    if let Some(m) = sel.iter().find(|m| !m.verified) {
        return Err(format!(
            "model \"{}\" has verified = false (placeholder source/sha256/licence, step 153 fills them): refusing to install",
            m.name
        ));
    }
    if let Some(m) = sel.iter().find(|m| m.gated && !accept_gated) {
        return Err(format!(
            "model \"{}\" is gated ({}): the person must accept its terms first (--accept-gated)",
            m.name, m.licence
        ));
    }
    Ok(())
}

pub fn total_bytes(sel: &[&Model]) -> u64 {
    sel.iter().map(|m| m.size).sum()
}

pub fn margin(needed: u64) -> u64 {
    MARGIN_MIN_BYTES.max(needed / 10)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskPlan {
    /// Bytes of every selected model.
    pub total: u64,
    /// Bytes already in the target slot (finished files and partial downloads).
    pub present: u64,
    /// Bytes still to download.
    pub needed: u64,
    /// Free bytes on the filesystem (after stale files of an older pack are removed).
    pub free: u64,
    pub margin: u64,
}

/// The disk rule: free space must hold what is still to download plus the margin, else refuse
/// before a single byte is fetched.
pub fn plan_disk(total: u64, present: u64, free: u64) -> Result<DiskPlan, String> {
    let needed = total.saturating_sub(present);
    let p = DiskPlan { total, present, needed, free, margin: margin(needed) };
    if free < needed.saturating_add(p.margin) {
        return Err(format!(
            "not enough disk: {needed} bytes to download + {} margin, {free} free: refusing",
            p.margin
        ));
    }
    Ok(p)
}

/// `a` <-> `b`.
pub fn other_slot(slot: &str) -> &'static str {
    if slot == "a" {
        "b"
    } else {
        "a"
    }
}

pub fn valid_slot(slot: &str) -> bool {
    slot == "a" || slot == "b"
}

/// The slot registry (`<root>/registry.json`) the model service reads (step 155):
///
/// ```json
/// { "schema": 1, "active": "a", "previous": "b" | null, "switched_at": 1800000000,
///   "pack": { "name": "base", "version": 1, "digest": "<64 hex>" },
///   "fallback": "/state/model/model.gguf",
///   "roles": { "router": { "model": "qwen3.5-2b", "path": "/state/models/a/qwen3.5-2b-q4_k_m.gguf",
///                          "resident": true, "sha256": "..", "size": 1, "licence": "Apache-2.0" },
///              "judge": { ... same path ... } } }
/// ```
///
/// Every role of every installed model has one entry; two roles of one model share the path.
/// A role that is missing (not installed, or `--only` left it out) falls back to `fallback`.
pub fn registry(root: &str, slot: &str, previous: Option<&str>, pack: &Pack, installed: &[&Model], fallback: &str, now: u64) -> Value {
    let mut roles = serde_json::Map::new();
    for m in installed {
        for r in &m.roles {
            roles.insert(
                r.clone(),
                json!({
                    "model": m.name,
                    "path": format!("{}/{slot}/{}", root.trim_end_matches('/'), m.file),
                    "resident": m.resident,
                    "sha256": m.sha256,
                    "size": m.size,
                    "licence": m.licence,
                }),
            );
        }
    }
    json!({
        "schema": REGISTRY_SCHEMA,
        "active": slot,
        "previous": previous,
        "switched_at": now,
        "pack": { "name": pack.name, "version": pack.version, "digest": pack.digest },
        "fallback": fallback,
        "roles": roles,
    })
}

/// Active slot and pack version from registry bytes; `None` for anything malformed.
pub fn registry_active(json: &[u8]) -> Option<(String, u64)> {
    let v: Value = serde_json::from_slice(json).ok()?;
    if v["schema"].as_u64() != Some(REGISTRY_SCHEMA) {
        return None;
    }
    let slot = v["active"].as_str().filter(|s| valid_slot(s))?.to_string();
    Some((slot, v["pack"]["version"].as_u64()?))
}

/// What the person is shown before they approve (D13: source, licence, size and hash), as JSON
/// for allternit-api (step 156a).
pub fn describe(pack: &Pack) -> Value {
    let models: Vec<Value> = pack
        .models
        .iter()
        .map(|m| {
            json!({
                "name": m.name, "roles": m.roles, "file": m.file, "licence": m.licence,
                "gated": m.gated, "source": m.source, "sha256": m.sha256, "size": m.size,
                "resident": m.resident, "optional": m.optional, "verified": m.verified,
            })
        })
        .collect();
    json!({
        "name": pack.name, "version": pack.version, "digest": pack.digest,
        "action": action(&pack.digest), "models": models,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};

    pub(crate) fn model_toml(name: &str, roles: &str, file: &str, sha: &str, size: u64, verified: bool) -> String {
        format!(
            "[[model]]\nname = \"{name}\"\nroles = [{roles}]\nfile = \"{file}\"\nlicence = \"Apache-2.0\"\ngated = false\n\
             source = \"https://example.invalid/{file}\"\nsha256 = \"{sha}\"\nsize = {size}\nresident = true\nverified = {verified}\n\n"
        )
    }

    pub(crate) fn pack_toml(version: u64, models: &str) -> String {
        format!("schema = 1\nname = \"base\"\nversion = {version}\n\n{models}")
    }

    pub(crate) fn keypair() -> KeyPair {
        KeyPair::from_seed(Seed::new([7u8; 32]))
    }

    pub(crate) fn sign(msg: &[u8]) -> Vec<u8> {
        keypair().sk.sign(msg, None)[..].to_vec()
    }

    fn two() -> String {
        let h = "ab".repeat(32);
        pack_toml(
            1,
            &(model_toml("router", "\"router\", \"judge\"", "router.gguf", &h, 10, true)
                + &model_toml("emb", "\"embedder\"", "emb.gguf", &h, 20, true)),
        )
    }

    #[test]
    fn a_signed_manifest_parses() {
        let msg = two();
        let pk = keypair().pk;
        let p = verified(msg.as_bytes(), Some(&sign(msg.as_bytes())), &pk[..]).unwrap();
        assert_eq!((p.name.as_str(), p.version, p.models.len()), ("base", 1, 2));
        assert_eq!(p.digest, digest(msg.as_bytes()));
        assert_eq!(action(&p.digest), format!("os.pack.install:{}", p.digest));
        assert!(valid_digest(&p.digest));
    }

    #[test]
    fn an_unsigned_manifest_is_refused() {
        let msg = two();
        let pk = keypair().pk;
        assert!(verified(msg.as_bytes(), None, &pk[..]).unwrap_err().contains("unsigned"));
        assert!(verified(msg.as_bytes(), Some(&[]), &pk[..]).unwrap_err().contains("unsigned"));
    }

    #[test]
    fn a_tampered_manifest_or_wrong_key_is_refused() {
        let msg = two();
        let sig = sign(msg.as_bytes());
        let pk = keypair().pk;
        let tampered = msg.replace("size = 10", "size = 11");
        assert!(verified(tampered.as_bytes(), Some(&sig), &pk[..]).unwrap_err().contains("signature does not match"));
        let swapped = msg.replace(&"ab".repeat(32), &"cd".repeat(32));
        assert!(verified(swapped.as_bytes(), Some(&sig), &pk[..]).is_err(), "a swapped hash");
        let other = KeyPair::from_seed(Seed::new([9u8; 32]));
        assert!(verified(msg.as_bytes(), Some(&sig), &other.pk[..]).is_err());
        assert!(verified(msg.as_bytes(), Some(&sig[..63]), &pk[..]).is_err());
    }

    #[test]
    fn bad_manifests_are_refused() {
        let h = "ab".repeat(32);
        let one = |m: String| pack_toml(1, &m);
        assert!(parse(b"schema = 2\nname=\"base\"\nversion=1\n").is_err());
        assert!(parse(one(model_toml("x", "\"router\"", "../etc/passwd", &h, 1, true)).as_bytes()).is_err(), "path in file");
        assert!(parse(one(model_toml("x", "\"router\"", "pack.toml", &h, 1, true)).as_bytes()).is_err(), "reserved file");
        assert!(parse(one(model_toml("x", "\"router\"", "x.gguf", "abc", 1, true)).as_bytes()).is_err(), "short hash");
        assert!(parse(one(model_toml("x", "\"router\"", "x.gguf", PLACEHOLDER, 1, true)).as_bytes()).is_err(), "placeholder when verified");
        assert!(parse(one(model_toml("x", "\"router\"", "x.gguf", &h, 0, true)).as_bytes()).is_err(), "size 0");
        let dup_role = model_toml("x", "\"router\"", "x.gguf", &h, 1, true) + &model_toml("y", "\"router\"", "y.gguf", &h, 1, true);
        assert!(parse(one(dup_role).as_bytes()).unwrap_err().contains("claimed by two"));
        let dup_file = model_toml("x", "\"a\"", "x.gguf", &h, 1, true) + &model_toml("y", "\"b\"", "x.gguf", &h, 1, true);
        assert!(parse(one(dup_file).as_bytes()).is_err());
        // An unverified placeholder parses but is never installable.
        let ph = one(model_toml("x", "\"router\"", "x.gguf", PLACEHOLDER, 5, false));
        let p = parse(ph.as_bytes()).unwrap();
        let sel = p.select(&[], false).unwrap();
        assert!(check_installable(&sel, true).unwrap_err().contains("verified = false"));
    }

    #[test]
    fn selection_by_role_and_optional() {
        let h = "ab".repeat(32);
        let mut opt = model_toml("asr", "\"asr\"", "asr.gguf", &h, 3, true);
        opt = opt.replace("verified = true", "optional = true\nverified = true");
        let m = model_toml("r", "\"router\", \"judge\"", "r.gguf", &h, 1, true)
            + &model_toml("rf", "\"router.fast\"", "rf.gguf", &h, 1, true)
            + &model_toml("v", "\"vision\"", "v.gguf", &h, 1, true)
            + &opt;
        let p = parse(pack_toml(1, &m).as_bytes()).unwrap();
        let names = |s: Vec<&Model>| s.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(p.select(&[], false).unwrap()), ["r", "rf", "v"]);
        assert_eq!(names(p.select(&[], true).unwrap()), ["r", "rf", "v", "asr"]);
        assert_eq!(names(p.select(&["router".into()], false).unwrap()), ["r", "rf"], "router picks router.fast");
        assert!(p.select(&["coder".into()], false).is_err());
    }

    #[test]
    fn insufficient_disk_is_refused() {
        let gib = 1u64 << 30;
        let p = plan_disk(9 * gib, 0, 20 * gib).unwrap();
        assert_eq!((p.needed, p.margin), (9 * gib, gib));
        assert!(plan_disk(9 * gib, 0, 9 * gib).unwrap_err().contains("not enough disk"), "no margin left");
        assert!(plan_disk(9 * gib, 0, 10 * gib - 1).is_err());
        assert!(plan_disk(9 * gib, 0, 10 * gib).is_ok());
        // Bytes already downloaded count toward the plan (resume after a cut).
        assert_eq!(plan_disk(9 * gib, 8 * gib, 2 * gib + 1).unwrap().needed, gib);
        // 10 % margin once that is more than 1 GiB.
        assert_eq!(margin(20 * gib), 2 * gib);
    }

    #[test]
    fn the_shipped_base_pack_parses_and_every_model_is_verified() {
        let p = parse(include_bytes!("../../model/pack/base.toml")).unwrap();
        assert_eq!(p.name, "base");
        for role in ["router", "router.fast", "judge", "embedder", "ocr", "ocr.mmproj", "vision", "vision.mmproj", "gui", "coder", "asr", "tts"] {
            assert!(p.models.iter().any(|m| m.roles.iter().any(|r| r == role)), "{role}");
        }
        // Step 153 filled real values (Eoj accepted the defaults 2026-12-20): a real hash and an
        // https source pinned to a revision for every model, none gated.
        for m in &p.models {
            assert!(m.verified && !m.gated, "{}", m.name);
            assert!(valid_digest(&m.sha256) && m.source.starts_with("https://") && !m.source.contains("/resolve/main/"), "{}", m.name);
            assert!(!m.licence.contains(PLACEHOLDER), "{}", m.name);
        }
        // The judge shares the router's file (the Evaluator rule in os/loops), and only ASR + TTS are optional.
        let router = p.models.iter().find(|m| m.roles.iter().any(|r| r == "router")).unwrap();
        assert!(router.roles.iter().any(|r| r == "judge"));
        assert!(p.models.iter().filter(|m| m.optional).all(|m| m.roles == ["asr"] || m.roles == ["tts"]));
        // The CI subset (D13): router + embedder, all resident, and installable now.
        let ci = p.select(&["router".into(), "embedder".into()], false).unwrap();
        assert!(ci.iter().all(|m| m.resident));
        assert_eq!(ci.len(), 3);
        assert!(check_installable(&ci, false).is_ok());
        // Default pack (no optional) and the optional extras, exact bytes from PACK-SOURCES-153.
        assert_eq!(total_bytes(&p.select(&[], false).unwrap()), 10_749_791_648);
        assert_eq!(total_bytes(&p.select(&["asr".into(), "tts".into()], true).unwrap()), 170_504_412);
    }

    #[test]
    fn registry_maps_every_role_and_reads_back() {
        let msg = two();
        let p = parse(msg.as_bytes()).unwrap();
        let sel = p.select(&[], false).unwrap();
        let r = registry("/state/models/", "b", Some("a"), &p, &sel, "/state/model/model.gguf", 5);
        assert_eq!(r["roles"]["router"]["path"], "/state/models/b/router.gguf");
        assert_eq!(r["roles"]["judge"]["path"], r["roles"]["router"]["path"], "one model, two roles");
        assert_eq!(r["roles"]["embedder"]["resident"], true);
        assert_eq!(r["previous"], "a");
        assert_eq!(registry_active(r.to_string().as_bytes()), Some(("b".into(), 1)));
        assert_eq!(registry_active(b"{}"), None);
        assert_eq!(describe(&p)["action"], action(&p.digest));
    }
}
