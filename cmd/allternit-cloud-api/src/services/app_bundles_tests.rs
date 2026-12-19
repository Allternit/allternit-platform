//! Bundle store against a real test schema (migrations 042, 085, 201). Only R2 is
//! faked: it keeps the uploaded bytes and reports their real size and SHA-256.

use super::*;
use crate::routes::test_support::{test_state, MockGateway};
use async_trait::async_trait;
use serial_test::serial;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Fake {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    presigned_puts: Mutex<u32>,
}

impl Fake {
    /// What a client does with a `put_url`: the bytes land under the blob key.
    fn upload(&self, bytes: &[u8]) {
        self.objects.lock().unwrap().insert(blob_key(&sha256_hex(bytes)), bytes.to_vec());
    }
    fn holds(&self, sha: &str) -> bool {
        self.objects.lock().unwrap().contains_key(&blob_key(sha))
    }
}

#[async_trait]
impl ObjectStore for Fake {
    fn presign_get(&self, b: &str, k: &str, _t: Duration) -> Result<String, R2Error> {
        Ok(format!("https://r2.test/{b}/{k}?get"))
    }
    fn presign_put(&self, b: &str, k: &str, _t: Duration, _c: &str, _len: Option<u64>) -> Result<String, R2Error> {
        *self.presigned_puts.lock().unwrap() += 1;
        Ok(format!("https://r2.test/{b}/{k}?put"))
    }
    async fn head(&self, _b: &str, k: &str) -> Result<Option<u64>, R2Error> {
        Ok(self.objects.lock().unwrap().get(k).map(|v| v.len() as u64))
    }
    async fn head_sha256(&self, _b: &str, k: &str) -> Result<Option<(u64, Option<String>)>, R2Error> {
        Ok(self.objects.lock().unwrap().get(k).map(|v| (v.len() as u64, Some(sha256_hex(v)))))
    }
    async fn put(&self, _b: &str, k: &str, bytes: Vec<u8>, _c: &str) -> Result<(), R2Error> {
        self.objects.lock().unwrap().insert(k.to_string(), bytes);
        Ok(())
    }
    async fn delete(&self, _b: &str, k: &str) -> Result<(), R2Error> {
        self.objects.lock().unwrap().remove(k);
        Ok(())
    }
    async fn get(&self, _b: &str, k: &str) -> Result<Option<Vec<u8>>, R2Error> {
        Ok(self.objects.lock().unwrap().get(k).cloned())
    }
}

async fn db() -> Arc<crate::ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    for sql in [
        include_str!("../../migrations_pg/042_user_files.sql"),
        include_str!("../../migrations_pg/085_artifacts_v2.sql"),
        include_str!("../../migrations_pg/201_app_bundles.sql"),
    ] {
        sqlx::raw_sql(&sql.replace("public.", ""))
            .execute(&state.db)
            .await
            .expect("migration applies");
    }
    state
}

const HTML: &[u8] = b"<!doctype html><script src=a.js></script>";
const JS: &[u8] = b"console.log('hi')";

fn decl(path: &str, bytes: &[u8]) -> FileDecl {
    FileDecl {
        path: path.into(),
        sha256: sha256_hex(bytes),
        size: bytes.len() as u64,
        mime: mime_for_path(path).into(),
    }
}

fn req(files: Vec<FileDecl>) -> BeginRequest {
    BeginRequest {
        entry: "index.html".into(),
        files,
        staff: false,
    }
}

fn manifest(files: &[FileDecl]) -> Value {
    json!({
        "schema": "allternit-app-bundle/1",
        "name": "Demo",
        "version": "1.0.0",
        "entry": "index.html",
        "tier": "browser",
        "files": files.iter().map(|f| json!({ "path": f.path, "sha256": f.sha256, "size": f.size, "mime": f.mime })).collect::<Vec<_>>(),
    })
}

fn refusal<T: std::fmt::Debug>(r: Result<T, Failure>) -> (u16, &'static str, Value) {
    match r {
        Err(Failure::Refused(r)) => (r.status, r.code, r.extra),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn bundle_id(v: &Value) -> String {
    v["bundle_id"].as_str().unwrap().to_string()
}

#[tokio::test]
#[serial]
async fn upload_commit_and_install_copy_never_reupload_bytes() {
    let state = db().await;
    let store = Fake::default();
    let files = vec![decl("index.html", HTML), decl("a.js", JS)];

    // First owner: both blobs are missing and get a signed PUT each.
    let b = begin(&state.db, &store, "alice", "free", false, req(files.clone()), Utc::now())
        .await
        .unwrap();
    assert_eq!((b["have"].as_u64(), b["missing"].as_array().unwrap().len()), (Some(0), 2));
    let sum = b["missing"][0]["headers"]["x-amz-checksum-sha256"].as_str().unwrap();
    assert_eq!(sum.len(), 44, "base64 of a 32-byte digest");
    store.upload(HTML);
    store.upload(JS);
    let c = commit(&state.db, &store, "alice", "free", &bundle_id(&b), manifest(&files), Utc::now())
        .await
        .unwrap();
    assert_eq!(
        (c["file_count"].as_u64(), c["total_bytes"].as_u64()),
        (Some(2), Some((HTML.len() + JS.len()) as u64))
    );
    assert_eq!(bundle_used_bytes(&state.db, "alice").await.unwrap(), (HTML.len() + JS.len()) as u64);
    // Committing again with the same manifest is the same answer.
    let again = commit(&state.db, &store, "alice", "free", &bundle_id(&b), manifest(&files), Utc::now())
        .await
        .unwrap();
    assert_eq!(again, c);
    // The owner reads the manifest back.
    let row = find_owned(&state.db, "alice", &bundle_id(&b), Utc::now()).await.unwrap();
    let got = describe(&store, &row).await.unwrap();
    assert_eq!(
        (got["state"].as_str(), got["manifest"]["name"].as_str()),
        (Some("committed"), Some("Demo"))
    );

    // Second owner, same files: nothing to upload and nothing counted against them.
    let puts_before = *store.presigned_puts.lock().unwrap();
    let b2 = begin(&state.db, &store, "bob", "free", false, req(files.clone()), Utc::now())
        .await
        .unwrap();
    assert_eq!((b2["have"].as_u64(), b2["missing"].as_array().unwrap().len()), (Some(2), 0));
    commit(&state.db, &store, "bob", "free", &bundle_id(&b2), manifest(&files), Utc::now())
        .await
        .unwrap();
    assert_eq!(*store.presigned_puts.lock().unwrap(), puts_before);
    assert_eq!(bundle_used_bytes(&state.db, "bob").await.unwrap(), 0);

    // Install copy: new rows for the new owner, same blobs, no bytes, no quota.
    let objects_before = store.objects.lock().unwrap().len();
    let mut conn = state.db.acquire().await.unwrap();
    let copy = copy_for_install(&mut *conn, &bundle_id(&b), "carol", Utc::now()).await.unwrap();
    drop(conn);
    assert_ne!(copy.bundle_id, bundle_id(&b));
    assert_eq!(
        (copy.file_count, copy.manifest_sha256.as_str()),
        (2, c["manifest_sha256"].as_str().unwrap())
    );
    assert_eq!(store.objects.lock().unwrap().len(), objects_before);
    assert_eq!(*store.presigned_puts.lock().unwrap(), puts_before);
    assert_eq!(bundle_used_bytes(&state.db, "carol").await.unwrap(), 0);
    let copied = find_owned(&state.db, "carol", &copy.bundle_id, Utc::now()).await.unwrap();
    assert_eq!(
        (copied.state.as_str(), copied.source_bundle_id.as_deref(), copied.staff),
        ("committed", Some(bundle_id(&b).as_str()), false)
    );
    assert_eq!(
        bundle_files(&state.db, &copy.bundle_id).await.unwrap(),
        bundle_files(&state.db, &bundle_id(&b)).await.unwrap()
    );
    let read = describe(&store, &copied).await.unwrap();
    assert_eq!(read["manifest"], got["manifest"]);

    // Bundles are private to their owner: another account gets 404.
    assert_eq!(refusal(find_owned(&state.db, "bob", &copy.bundle_id, Utc::now()).await).0, 404);
    assert_eq!(
        refusal(commit(&state.db, &store, "bob", "free", &bundle_id(&b), manifest(&files), Utc::now()).await).1,
        "not_found"
    );
}

#[tokio::test]
#[serial]
async fn commit_fails_until_every_blob_is_uploaded_with_matching_bytes() {
    let state = db().await;
    let store = Fake::default();
    let files = vec![decl("index.html", HTML), decl("a.js", JS)];
    let b = begin(&state.db, &store, "alice", "free", false, req(files.clone()), Utc::now())
        .await
        .unwrap();
    let id = bundle_id(&b);

    // Nothing uploaded for a.js: 409 with the missing hash, nothing committed or counted.
    store.upload(HTML);
    let (status, code, extra) = refusal(commit(&state.db, &store, "alice", "free", &id, manifest(&files), Utc::now()).await);
    assert_eq!((status, code), (409, "bundle_incomplete"));
    assert_eq!(extra["missing"], json!([sha256_hex(JS)]));
    assert_eq!(find_owned(&state.db, "alice", &id, Utc::now()).await.unwrap().state, "open");
    assert_eq!(bundle_used_bytes(&state.db, "alice").await.unwrap(), 0);

    // Other bytes under a.js's hash: refused without deleting a shared key.
    store
        .objects
        .lock()
        .unwrap()
        .insert(blob_key(&sha256_hex(JS)), b"console.log('no')".to_vec());
    let (status, code, _) = refusal(commit(&state.db, &store, "alice", "free", &id, manifest(&files), Utc::now()).await);
    assert_eq!((status, code), (422, "hash_mismatch"));
    assert!(store.holds(&sha256_hex(JS)));

    // A repeat begin with the same list is the same open bundle with fresh URLs. A blob
    // is verified only by a successful commit, so both are still listed.
    let again = begin(&state.db, &store, "alice", "free", false, req(files.clone()), Utc::now())
        .await
        .unwrap();
    assert_eq!(bundle_id(&again), id);
    assert_eq!(again["missing"].as_array().unwrap().len(), 2);
    store.upload(JS);
    commit(&state.db, &store, "alice", "free", &id, manifest(&files), Utc::now())
        .await
        .unwrap();
}

#[tokio::test]
#[serial]
async fn limits_are_checked_before_any_url_is_signed() {
    let state = db().await;
    let store = Fake::default();
    let big = FileDecl {
        path: "index.html".into(),
        sha256: "a".repeat(64),
        size: 10 * MB + 1,
        mime: "text/html".into(),
    };
    // Free: 10 MB per file.
    let (s, c, _) = refusal(begin(&state.db, &store, "u1", "free", false, req(vec![big.clone()]), Utc::now()).await);
    assert_eq!((s, c), (413, "too_large"));
    // A staff catalog upload is exempt from the per-file cap, but only for staff.
    let staff = BeginRequest {
        staff: true,
        ..req(vec![big.clone()])
    };
    assert_eq!(
        refusal(begin(&state.db, &store, "u1", "free", false, staff.clone(), Utc::now()).await).0,
        403
    );
    assert!(begin(&state.db, &store, "staff1", "free", true, staff, Utc::now()).await.is_ok());
    // More than 20,000 files.
    let many: Vec<FileDecl> = (0..=MAX_FILES)
        .map(|i| FileDecl {
            path: format!("f{i}.js"),
            sha256: "b".repeat(64),
            size: 1,
            mime: String::new(),
        })
        .collect();
    assert_eq!(
        refusal(begin(&state.db, &store, "u1", "plus", false, req(many), Utc::now()).await).1,
        "too_large"
    );
    // Over 2 GB in total (ultra allows 500 MB files).
    let huge: Vec<FileDecl> = (0..5)
        .map(|i| FileDecl {
            path: if i == 0 { "index.html".into() } else { format!("v{i}.mp4") },
            sha256: format!("{i}").repeat(64),
            size: 500 * MB,
            mime: String::new(),
        })
        .collect();
    assert_eq!(
        refusal(begin(&state.db, &store, "u1", "ultra", false, req(huge), Utc::now()).await).1,
        "too_large"
    );
    // Bad paths, duplicate paths and a non-HTML entry.
    for bad in ["../x.js", "/abs.js", "a\\b.js", "a/../b.js", "", &"p".repeat(513)] {
        let files = vec![
            decl("index.html", HTML),
            FileDecl {
                path: bad.to_string(),
                ..decl("x.js", JS)
            },
        ];
        assert_eq!(
            refusal(begin(&state.db, &store, "u1", "free", false, req(files), Utc::now()).await).1,
            "bad_request",
            "{bad:?}"
        );
    }
    let dup = vec![decl("index.html", HTML), decl("index.html", JS)];
    assert_eq!(
        refusal(begin(&state.db, &store, "u1", "free", false, req(dup), Utc::now()).await).1,
        "bad_request"
    );
    let not_html = BeginRequest {
        entry: "a.js".into(),
        ..req(vec![decl("a.js", JS)])
    };
    assert_eq!(
        refusal(begin(&state.db, &store, "u1", "free", false, not_html, Utc::now()).await).1,
        "bad_request"
    );
    // Plan total counts Files bytes too: 95 MB of Files leaves no room for 6 MB of new blobs.
    sqlx::query(
        "INSERT INTO user_files (id, user_id, key, name, content_type, bytes, created_at) VALUES ($1, 'u2', 'k', 'n', 't', $2, now())",
    )
    .bind(uuid::Uuid::new_v4())
    .bind((95 * MB) as i64)
    .execute(&state.db)
    .await
    .unwrap();
    let six = vec![
        decl("index.html", HTML),
        FileDecl {
            path: "v.mp4".into(),
            sha256: "c".repeat(64),
            size: 6 * MB,
            mime: String::new(),
        },
    ];
    assert_eq!(
        refusal(begin(&state.db, &store, "u2", "free", false, req(six), Utc::now()).await).1,
        "quota_exceeded"
    );
    assert_eq!(*store.presigned_puts.lock().unwrap(), 1, "only the staff begin signed a URL");
}

#[tokio::test]
#[serial]
async fn manifest_must_match_the_upload_and_the_server_rules() {
    let state = db().await;
    let store = Fake::default();
    let files = vec![decl("index.html", HTML), decl("a.js", JS)];
    let b = begin(&state.db, &store, "alice", "free", false, req(files.clone()), Utc::now())
        .await
        .unwrap();
    store.upload(HTML);
    store.upload(JS);
    let id = bundle_id(&b);
    let invalid = |m: Value| {
        let (db, store, id) = (&state.db, &store, id.clone());
        async move { refusal(commit(db, store, "alice", "free", &id, m, Utc::now()).await) }
    };
    // A file the upload did not list.
    let (s, c, extra) = invalid(manifest(&[files[0].clone()])).await;
    assert_eq!((s, c), (422, "manifest_invalid"));
    assert_eq!(extra["errors"][0]["path"], "/files");
    // Schema failures carry the instance path.
    let mut m = manifest(&files);
    m["tier"] = json!("root");
    assert_eq!(invalid(m).await.2["errors"][0]["path"], "/tier");
    // host_view is for catalog (staff) releases only.
    let mut m = manifest(&files);
    m["host_view"] = json!("interpret");
    assert_eq!(invalid(m).await.2["errors"][0]["path"], "/host_view");
    // A session tool can't be looser than its job, and paper_only needs a write or order job.
    let mut m = manifest(&files);
    m["jobs"] = json!([{ "name": "trade.place", "kind": "computer", "effect": "order", "args_schema": {}, "consent": "Places orders.", "entry": "a.js" },
                       { "name": "trade.quote", "kind": "computer", "effect": "read", "args_schema": {}, "consent": "Reads quotes.", "entry": "a.js", "paper_only": true }]);
    m["session"] = json!({ "tools": [{ "name": "place", "kind": "job", "effect": "read", "description": "d", "input_schema": {}, "job": "trade.place" }], "modes": ["ask"], "default_mode": "ask" });
    let paths: Vec<Value> = invalid(m).await.2["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].clone())
        .collect();
    assert!(
        paths.contains(&json!("/session/tools/0/effect")) && paths.contains(&json!("/jobs/1/paper_only")),
        "{paths:?}"
    );
    // Still open; the valid manifest commits.
    commit(&state.db, &store, "alice", "free", &id, manifest(&files), Utc::now())
        .await
        .unwrap();
}

#[test]
fn host_labels_paths_types_and_canonical_json() {
    let host = mint_host_id();
    assert!(is_bundle_host_label(&host));
    assert_ne!(host, mint_host_id());
    assert!(!is_bundle_host_label(&"A".repeat(32)) && !is_bundle_host_label(&"a".repeat(31)) && !is_bundle_host_label(&"g".repeat(32)));
    // Link names (share links, hosted sites) can't take the bundle host form.
    assert_eq!(
        crate::routes::share_links::check_subdomain(&"0123456789abcdef".repeat(2)).map_err(|e| e.0),
        Err("reserved_subdomain")
    );
    assert!(crate::routes::share_links::check_subdomain("my-demo").is_ok());
    let id = new_bundle_id();
    assert!(id.starts_with("bnd_") && id.len() == 20);
    assert_eq!(mime_for_path("Game/Assets/Intro.MP3"), "audio/mpeg");
    assert_eq!(mime_for_path("index.html"), "text/html");
    assert_eq!(mime_for_path("noext"), "application/octet-stream");
    assert_eq!(
        canonical_json(&json!({ "b": [1, { "z": 1, "a": "x" }], "a": null })),
        r#"{"a":null,"b":[1,{"a":"x","z":1}]}"#
    );
    // The §4.1 schema compiles (it uses lookahead patterns).
    let _ = manifest_validator();
}

#[tokio::test]
#[serial]
async fn retries_survive_other_uploads_and_files_share_the_quota() {
    let state = db().await;
    let store = Fake::default();
    let files = vec![decl("index.html", HTML)];
    let start = |files| begin(&state.db, &store, "alice", "free", false, req(files), Utc::now());
    let (a, b) = tokio::join!(start(files.clone()), start(files.clone()));
    let id = bundle_id(&a.unwrap());
    assert_eq!(id, bundle_id(&b.unwrap()));
    for n in 0..4 {
        let mut bytes = HTML.to_vec();
        bytes[0] = n;
        start(vec![decl("index.html", &bytes)]).await.unwrap();
    }
    assert_eq!(id, bundle_id(&start(files.clone()).await.unwrap()));
    store.upload(HTML);
    commit(&state.db, &store, "alice", "free", &id, manifest(&files), Utc::now())
        .await
        .unwrap();
    assert_eq!(user_files::used_bytes(&state.db, "alice").await.unwrap(), HTML.len() as u64);
    sqlx::query("INSERT INTO user_files (id,user_id,key,name,content_type,bytes,created_at) VALUES ($1,'alice','k','f','t',$2,now())")
        .bind(uuid::Uuid::new_v4())
        .bind((100 * MB - HTML.len() as u64) as i64)
        .execute(&state.db)
        .await
        .unwrap();
    assert!(
        matches!(user_files::begin_upload(&state.db, &store, "alice", "free", "f", "text/plain", 1).await,
        Err(user_files::Failure::Refused(r)) if r.code == "storage-quota-exceeded")
    );
}

#[tokio::test]
#[serial]
async fn verification_by_another_account_cannot_hide_a_bad_size() {
    let state = db().await;
    let store = Fake::default();
    let good = vec![decl("index.html", HTML)];
    let mut bad = good.clone();
    bad[0].size += 1;
    let a = begin(&state.db, &store, "alice", "free", false, req(bad.clone()), Utc::now())
        .await
        .unwrap();
    let b = begin(&state.db, &store, "bob", "free", false, req(good.clone()), Utc::now())
        .await
        .unwrap();
    store.upload(HTML);
    commit(&state.db, &store, "bob", "free", &bundle_id(&b), manifest(&good), Utc::now())
        .await
        .unwrap();
    assert_eq!(
        refusal(commit(&state.db, &store, "alice", "free", &bundle_id(&a), manifest(&bad), Utc::now()).await).1,
        "hash_mismatch"
    );
    assert!(store.holds(&sha256_hex(HTML)));
    assert_eq!(bundle_used_bytes(&state.db, "alice").await.unwrap(), 0);
}
