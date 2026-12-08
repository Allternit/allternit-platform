//! Frozen, server-resolved native file.write scopes (CONTRACT 4.2a D1–D3).
use std::path::{Component, Path, PathBuf};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use crate::db::DbHandle;

#[derive(Clone, Debug)]
pub struct ScopeRoot {
    pub root: PathBuf,
    pub source: String,
}

fn normalized(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() { return None; }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => { if !out.pop() { return None; } }
            Component::CurDir => (),
            c => out.push(c.as_os_str()),
        }
    }
    Some(out)
}

fn excluded(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git"))
        || super::redact::is_credential_path(&path.to_string_lossy())
}

fn project_root(path: &Path, data: &Path) -> Option<PathBuf> {
    let path = normalized(path)?.canonicalize().ok()?;
    if !path.is_dir() || excluded(&path) || path.parent().is_none() { return None; }
    let data = data.canonicalize().ok()?;
    // data_dir or anything containing it (D2); also anything inside it (the kernel store, keys and
    // every other run's folder live there).
    if data.starts_with(&path) || path.starts_with(&data) { return None; }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        // An unreadable home must not accidentally authorize a broad root.
        let home = PathBuf::from(home).canonicalize().ok()?;
        if home.starts_with(&path) { return None; }
    }
    for system in ["/System", "/usr", "/etc", "/bin", "/sbin", "/Library", "/Applications", "/private/etc", "C:\\Windows", "C:\\Program Files", "C:\\Program Files (x86)"] {
        let system = PathBuf::from(system);
        let system = system.canonicalize().unwrap_or(system);
        if path.starts_with(&system) || system.starts_with(&path) { return None; }
        #[cfg(windows)]
        if path.to_string_lossy().to_lowercase().starts_with(&system.to_string_lossy().to_lowercase()) { return None; }
    }
    Some(path)
}

fn load(db: &DbHandle, owner: &str, tenant: &str, key: &str) -> Result<Option<ScopeRoot>, String> {
    db.connect().map_err(|e| e.to_string())?.query_row(
        "SELECT root, source FROM kernel_run_scopes WHERE owner_user_id = ?1 AND tenant = ?2 AND run_key = ?3",
        params![owner, tenant, key], |r| Ok(ScopeRoot { root: PathBuf::from(r.get::<_, String>(0)?), source: r.get(1)? }),
    ).optional().map_err(|e| e.to_string())
}

/// The project directory of `session`, used only when the session's registered owner
/// (`project_session_routes::register_owner`, read back by `owned_session`) is `owner`. An unknown
/// or other owner is `Ok(None)`: no project. Reads the engine's own record (`projectID`,
/// `directory`, the fields the session GET copies into `metadata.project_id` / `.directory`),
/// never the client-editable metadata overlay. A transport or engine error is `Err`, so the caller
/// does not freeze a run folder for a session whose project could not be read this time.
async fn session_project(db: &DbHandle, owner: &str, session: &str) -> Result<Option<(PathBuf, String)>, String> {
    {
        let conn = db.connect().map_err(|e| e.to_string())?;
        if crate::project_session_routes::owned_session(&conn, owner, session).is_err() {
            return Ok(None);
        }
    }
    let client = crate::agent_session_routes::gizzi_client(&axum::http::HeaderMap::new());
    let url = format!("{}/v1/session/{}", crate::agent_session_routes::gizzi_base(), urlencoding::encode(session));
    let resp = client.get(url).timeout(std::time::Duration::from_secs(5)).send().await.map_err(|e| e.to_string())?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let v: serde_json::Value = resp.error_for_status().map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    if v["id"].as_str() != Some(session) {
        return Ok(None);
    }
    let Some(project) = v["projectID"].as_str().filter(|p| !p.trim().is_empty()) else { return Ok(None) };
    let Some(directory) = v["directory"].as_str().filter(|d| !d.trim().is_empty()) else { return Ok(None) };
    Ok(Some((PathBuf::from(directory), project.to_string())))
}

pub async fn resolve(db: &DbHandle, owner: &str, tenant: &str, session: Option<&str>, run: Option<&str>) -> Result<Option<ScopeRoot>, String> {
    let session = session.filter(|s| !s.trim().is_empty());
    let Some(key) = session.or(run.filter(|s| !s.trim().is_empty())) else { return Ok(None); };
    if let Some(scope) = load(db, owner, tenant, key)? { return Ok(Some(scope)); }
    let data = db.path().parent().ok_or("missing data directory")?.canonicalize().map_err(|e| e.to_string())?;
    let project = match session {
        // A rejected (too broad) project root falls back to the per-run folder (D2).
        Some(s) => session_project(db, owner, s).await?.and_then(|(dir, id)| project_root(&dir, &data).map(|r| (r, id))),
        None => None,
    };
    let (root, source, project_id) = match project {
        Some((r, id)) => (r, "project", Some(id)),
        None => {
            // Length-delimited encoding avoids collisions between owner, tenant and key.
            let digest = Sha256::digest(serde_json::to_vec(&(owner, tenant, key)).map_err(|e| e.to_string())?);
            let suffix = hex::encode(digest);
            let root = data.join("run-folders").join(&suffix[..16]);
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            { use std::os::unix::fs::DirBuilderExt; builder.mode(0o700); }
            builder.create(&root).map_err(|e| e.to_string())?;
            // Never accept a symlinked run-folders directory or leaf.
            if root.canonicalize().map_err(|e| e.to_string())? != root { return Err("run folder is redirected".into()); }
            #[cfg(unix)]
            {
                use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                let dir = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
                    .open(&root).map_err(|e| e.to_string())?;
                dir.set_permissions(std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
            }
            (root, "run_folder", None)
        }
    };
    db.connect().map_err(|e| e.to_string())?.execute(
        "INSERT OR IGNORE INTO kernel_run_scopes (owner_user_id, tenant, run_key, root, source, project_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![owner, tenant, key, root.to_string_lossy().into_owned(), source, project_id, chrono::Utc::now().to_rfc3339()],
    ).map_err(|e| e.to_string())?;
    load(db, owner, tenant, key)
}

impl ScopeRoot {
    /// Return the physical target only after lexical and canonical containment checks.
    pub fn target(&self, path: &Path) -> Option<PathBuf> {
        if excluded(path) { return None; }
        // Reject a traversal that leaves the scope even if later components re-enter it.
        let mut prefix = PathBuf::new();
        let mut entered = false;
        for c in path.components() {
            if c == Component::ParentDir {
                if entered && prefix == self.root { return None; }
                if !prefix.pop() { return None; }
            } else if c != Component::CurDir { prefix.push(c.as_os_str()); }
            entered |= prefix == self.root;
        }
        let path = normalized(path)?;
        if !path.starts_with(&self.root) || excluded(&path) { return None; }
        if self.root.canonicalize().ok()? != self.root || !self.root.is_dir() { return None; }
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) { return None; }
        let mut ancestor = path.as_path();
        let mut tail = Vec::new();
        loop {
            match std::fs::symlink_metadata(ancestor) {
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    tail.push(ancestor.file_name()?.to_os_string());
                    ancestor = ancestor.parent()?;
                }
                Err(_) => return None,
            }
        }
        let mut physical = ancestor.canonicalize().ok()?;
        if !physical.starts_with(&self.root) { return None; }
        for c in tail.into_iter().rev() { physical.push(c); }
        (!excluded(&physical)).then_some(physical)
    }

    pub fn contains(&self, path: &str) -> bool { self.target(Path::new(path)).is_some() }
}

/// Open relative to pinned directory descriptors. O_NOFOLLOW applies to every component,
/// closing the parent-symlink race as well as the final-component race on Unix.
#[cfg(unix)]
pub fn write_scoped(scope: &ScopeRoot, path: &Path, content: &[u8]) -> Result<(), String> {
    use std::{ffi::CString, io::Write, os::{fd::{AsRawFd, FromRawFd}, unix::ffi::OsStrExt}};
    let target = scope.target(path).ok_or("file scope changed before write")?;
    let mut dir = std::fs::File::open("/").map_err(|e| e.to_string())?;
    let mut parts = target.components().filter_map(|c| match c { Component::Normal(n) => Some(n), _ => None }).peekable();
    while let Some(part) = parts.next() {
        let name = CString::new(part.as_bytes()).map_err(|e| e.to_string())?;
        let last = parts.peek().is_none();
        let flags = libc::O_NOFOLLOW | libc::O_CLOEXEC | if last { libc::O_WRONLY | libc::O_CREAT | libc::O_NONBLOCK } else { libc::O_RDONLY | libc::O_DIRECTORY };
        // Variadic mode: c_uint, not mode_t (u16 on macOS cannot be passed through `...`).
        // 0o666 & umask, the same mode a plain write would create.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o666 as libc::c_uint) };
        if fd < 0 { return Err(std::io::Error::last_os_error().to_string()); }
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        if last {
            if !file.metadata().map_err(|e| e.to_string())?.is_file() { return Err("not a regular file".into()); }
            file.set_len(0).map_err(|e| e.to_string())?;
            return file.write_all(content).map_err(|e| e.to_string());
        }
        dir = file;
    }
    Err("missing file name".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn containment_rejects_escape_credentials_git_and_symlinks() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let s = ScopeRoot { root: root.clone(), source: "project".into() };
        assert!(s.contains(root.join("new/file.txt").to_str().unwrap()));
        for p in [root.join("../outside"), root.join(".git/config"), root.join(".env"), root.join("../").join(root.file_name().unwrap()).join("file")] {
            assert!(!s.contains(p.to_str().unwrap()), "{p:?}");
        }
        #[cfg(unix)] {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("escape")).unwrap();
            std::os::unix::fs::symlink(root.join("file"), root.join("last")).unwrap();
            assert!(!s.contains(root.join("escape/file").to_str().unwrap()));
            assert!(!s.contains(root.join("last").to_str().unwrap()));
        }
    }
    #[tokio::test]
    async fn run_scopes_freeze_and_are_isolated_by_owner_and_tenant() {
        let d = tempfile::tempdir().unwrap();
        let db = DbHandle::new(d.path().join("scope.db")).unwrap();
        assert!(resolve(&db, "owner", "tenant", None, None).await.unwrap().is_none());
        let first = resolve(&db, "owner", "tenant", None, Some("run")).await.unwrap().unwrap();
        let again = resolve(&db, "owner", "tenant", None, Some("run")).await.unwrap().unwrap();
        assert_eq!(first.root, again.root);
        assert_eq!(first.source, "run_folder");
        assert_ne!(first.root, resolve(&db, "other", "tenant", None, Some("run")).await.unwrap().unwrap().root);
        assert_ne!(first.root, resolve(&db, "owner", "other", None, Some("run")).await.unwrap().unwrap().root);
        // An unregistered session cannot name a project directory or inherit another run's root.
        let unowned = resolve(&db, "owner", "tenant", Some("unknown-session"), Some("run")).await.unwrap().unwrap();
        assert_eq!(unowned.source, "run_folder");
        assert_ne!(first.root, unowned.root);
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&first.root).unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
    #[cfg(unix)]
    #[test]
    fn scoped_write_rejects_a_parent_replaced_with_an_outside_symlink() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("parent")).unwrap();
        let scope = ScopeRoot { root: root.clone(), source: "project".into() };
        let path = root.join("parent/file");
        assert!(scope.contains(path.to_str().unwrap()));
        std::fs::remove_dir(root.join("parent")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("parent")).unwrap();
        assert!(write_scoped(&scope, &path, b"secret").is_err());
        assert!(!outside.path().join("file").exists());
        std::fs::remove_file(root.join("parent")).unwrap();
        std::fs::create_dir(root.join("parent")).unwrap();
        write_scoped(&scope, &path, b"safe").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"safe");
    }
    #[test]
    fn broad_roots_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        assert!(project_root(Path::new("/"), d.path()).is_none());
        assert!(project_root(d.path(), d.path()).is_none());
        std::fs::create_dir(d.path().join("inside")).unwrap();
        assert!(project_root(&d.path().join("inside"), d.path()).is_none(), "a root inside data_dir");
        assert!(project_root(Path::new("/usr"), d.path()).is_none());
        assert!(project_root(Path::new("/does/not/exist"), d.path()).is_none());
        // An ordinary project directory elsewhere is accepted, canonicalized.
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        assert_eq!(project_root(project.path(), data.path()), Some(project.path().canonicalize().unwrap()));
    }

    #[test]
    fn home_and_its_ancestors_are_rejected_as_roots() {
        let d = tempfile::tempdir().unwrap();
        let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is set in the test environment"));
        assert!(project_root(&home, d.path()).is_none(), "$HOME itself");
        assert!(project_root(home.parent().unwrap(), d.path()).is_none(), "an ancestor of $HOME");
    }

    #[tokio::test]
    async fn another_users_session_never_supplies_a_project_root() {
        let d = tempfile::tempdir().unwrap();
        let db = DbHandle::new(d.path().join("scope.db")).unwrap();
        // The session belongs to someone else: the caller gets its own run folder, and no
        // request reaches the engine for the other user's project directory.
        crate::project_session_routes::register_owner(&db, "sess-other", "someone-else").unwrap();
        let scope = resolve(&db, "caller", "tenant", Some("sess-other"), None).await.unwrap().unwrap();
        assert_eq!(scope.source, "run_folder");
        assert!(scope.root.starts_with(d.path().canonicalize().unwrap().join("run-folders")));
        // Frozen: the same key resolves to the same root.
        let again = resolve(&db, "caller", "tenant", Some("sess-other"), Some("run-x")).await.unwrap().unwrap();
        assert_eq!(scope.root, again.root);
    }
}
