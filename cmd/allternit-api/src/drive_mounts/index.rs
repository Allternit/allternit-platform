//! The text index of mounted Drive folders: `<data dir>/drive-mounts/index.sqlite`.
//!
//! - **Scan.** A pass walks the mount's folder (no symlinks followed, hidden
//!   and Drive temp files skipped, at most [`MAX_FILES`] files), records name,
//!   size and modified time, and drops rows for files that are gone. A file
//!   whose bounded content fingerprint changed is marked for extraction again.
//! - **Extract.** Up to [`EXTRACT_PER_PASS`] files a pass, so a big folder
//!   fills in over a few minutes without holding a core. Text and code,
//!   Markdown and CSV only. PDF, Office and archives are metadata-only.
//!   Google Docs, Sheets and Slides
//!   appear locally as `.gdoc`/`.gsheet`/`.gslides` pointers with no
//!   content: they are listed and searchable by name only. Export them in
//!   Google Drive and import/save the exported file. Picker is not configured.
//! - **Streaming mode.** Drive for desktop keeps most files online-only;
//!   reading one can hydrate it. Text fingerprints reread bounded content on
//!   scans and searches; filesystem/provider waits are cooperative, not timed
//!   hard limits. Each read is capped at [`MAX_EXTRACT_BYTES`].
//! - **Search.** SQLite FTS5 with the same query rules as the Files drive
//!   index (`files_v2::intel::match_expr`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Most files one mount lists.
pub const MAX_FILES: usize = 5_000;
/// Deepest folder level a scan enters.
const MAX_DEPTH: usize = 24;
/// Files extracted per pass per mount.
pub const EXTRACT_PER_PASS: usize = 8;
/// Larger files are listed but not read.
pub const MAX_EXTRACT_BYTES: u64 = 20 * 1024 * 1024;
/// Most characters `read_text` returns.
pub const MAX_READ_CHARS: usize = 200_000;
const MAX_INDEX_TEXT: usize = 64 * 1024;
const MAX_INDEX_BODY_BYTES: i64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS files(
  mount_id TEXT NOT NULL, file_id TEXT NOT NULL, rel_path TEXT NOT NULL, name TEXT NOT NULL,
  mime TEXT NOT NULL, size INTEGER NOT NULL, modified_at TEXT NOT NULL, sig TEXT NOT NULL,
  indexed INTEGER NOT NULL DEFAULT 0, has_text INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(mount_id, file_id));
CREATE VIRTUAL TABLE IF NOT EXISTS docs USING fts5(
  mount_id UNINDEXED, file_id UNINDEXED, name, body, tokenize = 'unicode61 remove_diacritics 2');
"#;

/// One file of a mount.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileRow {
    pub file_id: String,
    pub name: String,
    pub path: String,
    pub mime: String,
    pub size: i64,
    pub modified_at: String,
}

/// A search hit (CONTRACT section 3, `POST /drive/mounts/:id/search`).
#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub file_id: String,
    pub name: String,
    pub path: String,
    pub snippet: String,
    pub score: f64,
    pub modified_at: String,
}

/// File text (CONTRACT section 3, `GET .../files/:file_id/text`).
#[derive(Debug, Clone, Serialize)]
pub struct FileText {
    pub name: String,
    pub mime: String,
    pub text: String,
    pub modified_at: String,
    pub truncated: bool,
}

/// After a pass: what the mount holds now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub files: i64,
    pub indexed: i64,
    /// The folder held more than [`MAX_FILES`] files.
    pub capped: bool,
}

pub struct Index {
    conn: Mutex<Connection>,
    _boundary: std::fs::File,
}

/// Windows has no verified DACL implementation in this source lane. Refuse
/// storage rather than infer privacy from inherited ACLs or readonly flags.
#[cfg(not(unix))]
fn private_storage(_path: &Path) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "Private Drive index storage is unavailable on this platform",
    ))
}

#[cfg(unix)]
fn private_storage(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    let denied = || {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Drive index requires owned private non-link storage",
        )
    };
    let dir = path.parent().ok_or_else(denied)?;
    if !dir.is_absolute() {
        return Err(denied());
    }
    if !dir.exists() {
        // Only create the final directory; never follow/create an unverified tree.
        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    let uid = unsafe { libc::geteuid() };
    for ancestor in dir.ancestors() {
        let m = std::fs::symlink_metadata(ancestor)?;
        if !m.is_dir()
            || m.file_type().is_symlink()
            || (m.uid() != uid && m.uid() != 0)
            || (m.mode() & 0o022 != 0 && m.mode() & 0o1000 == 0)
        {
            return Err(denied());
        }
    }
    let m = std::fs::symlink_metadata(dir)?;
    if m.uid() != uid {
        return Err(denied());
    }
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(dir)?;
    let pinned = held.metadata()?;
    if (m.dev(), m.ino()) != (pinned.dev(), pinned.ino()) {
        return Err(denied());
    }
    held.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    validate_sidecars(path)?;
    // Existing files must also be owned, regular, singly linked and non-link.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != uid || m.nlink() != 1 {
        return Err(denied());
    }
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(held)
}

fn validate_sidecars(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            let p = PathBuf::from(name);
            let m = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if !m.is_file()
                || m.file_type().is_symlink()
                || m.uid() != unsafe { libc::geteuid() }
                || m.nlink() != 1
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "Unsafe Drive SQLite file",
                ));
            }
            let f = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(&p)?;
            let pinned = f.metadata()?;
            if (m.dev(), m.ino()) != (pinned.dev(), pinned.ino()) {
                return Err(std::io::Error::other("Drive SQLite file changed"));
            }
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        return Ok(());
    }
    #[cfg(not(unix))]
    Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "Private SQLite storage unavailable",
    ))
}

impl Index {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let boundary =
            private_storage(path).map_err(|_| rusqlite::Error::InvalidPath(path.to_path_buf()))?;
        let conn = Connection::open(path)?;
        // Retain the directory handle for the lifetime of this SQLite connection.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.execute_batch(SCHEMA)?;
        // Old metadata-only signatures and parser-produced text are not trusted.
        if conn.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))? < 2 {
            conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM docs; DELETE FROM files; INSERT INTO docs(docs) VALUES ('rebuild'); PRAGMA user_version=2; COMMIT;")?;
        }
        validate_sidecars(path).map_err(|_| rusqlite::Error::InvalidPath(path.to_path_buf()))?;
        Ok(Self {
            conn: Mutex::new(conn),
            _boundary: boundary,
        })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Scan `dir` for `mount_id`, then extract up to [`EXTRACT_PER_PASS`] files.
    pub fn pass(&self, mount_id: &str, dir: &Path) -> std::io::Result<Counts> {
        let (listed, capped) = walk(dir)?;
        {
            let mut c = self.c();
            let tx = c.transaction().map_err(io)?;
            let mut known: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            {
                let mut s = tx
                    .prepare("SELECT file_id, sig FROM files WHERE mount_id = ?1")
                    .map_err(io)?;
                let rows = s
                    .query_map(params![mount_id], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })
                    .map_err(io)?;
                for row in rows.flatten() {
                    known.insert(row.0, row.1);
                }
            }
            let mut seen = std::collections::HashSet::new();
            for f in &listed {
                seen.insert(f.row.file_id.clone());
                if !f.sig.is_empty() && known.get(&f.row.file_id) == Some(&f.sig) {
                    continue;
                }
                tx.execute(
                    "INSERT INTO files(mount_id, file_id, rel_path, name, mime, size, modified_at, sig, indexed, has_text)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0)
                     ON CONFLICT(mount_id, file_id) DO UPDATE SET rel_path = excluded.rel_path, name = excluded.name,
                       mime = excluded.mime, size = excluded.size, modified_at = excluded.modified_at, sig = excluded.sig,
                       indexed = 0, has_text = 0",
                    params![mount_id, f.row.file_id, f.row.path, f.row.name, f.row.mime, f.row.size, f.row.modified_at, f.sig],
                )
                .map_err(io)?;
                tx.execute(
                    "DELETE FROM docs WHERE mount_id = ?1 AND file_id = ?2",
                    params![mount_id, f.row.file_id],
                )
                .map_err(io)?;
            }
            for gone in known.keys().filter(|k| !seen.contains(*k)) {
                tx.execute(
                    "DELETE FROM files WHERE mount_id = ?1 AND file_id = ?2",
                    params![mount_id, gone],
                )
                .map_err(io)?;
                tx.execute(
                    "DELETE FROM docs WHERE mount_id = ?1 AND file_id = ?2",
                    params![mount_id, gone],
                )
                .map_err(io)?;
            }
            tx.commit().map_err(io)?;
        }
        self.extract_some(mount_id, dir)?;
        let mut counts = self.counts(mount_id).map_err(io)?;
        counts.capped = capped;
        Ok(counts)
    }

    fn extract_some(&self, mount_id: &str, dir: &Path) -> std::io::Result<()> {
        let todo: Vec<(String, String, String, i64)> = {
            let c = self.c();
            let mut s = c
                .prepare("SELECT file_id, rel_path, name, size FROM files WHERE mount_id = ?1 AND indexed = 0 ORDER BY modified_at DESC LIMIT ?2")
                .map_err(io)?;
            let rows = s
                .query_map(params![mount_id, EXTRACT_PER_PASS as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(io)?;
            rows.flatten().collect()
        };
        for (file_id, rel, name, size) in todo {
            // Read outside the lock: a streaming-mode file downloads here.
            let started = std::time::Instant::now();
            let text = if size as u64 > MAX_EXTRACT_BYTES || !supported_text(&name) {
                None
            } else {
                snapshot(dir, &rel).and_then(|p| {
                    // Bind text to precisely the bytes whose fingerprint was scanned.
                    let saved: String = self
                        .c()
                        .query_row(
                            "SELECT sig FROM files WHERE mount_id=?1 AND file_id=?2",
                            params![mount_id, file_id],
                            |r| r.get(0),
                        )
                        .ok()?;
                    (p.sig == saved).then(|| extract(&p.bytes, &name)).flatten()
                })
            };
            let c = self.c();
            let used: i64 = c.query_row("SELECT COALESCE(SUM(length(CAST(body AS BLOB))), 0) FROM docs WHERE mount_id = ?1", params![mount_id], |r| r.get(0)).map_err(io)?;
            let cap = MAX_INDEX_BODY_BYTES.saturating_sub(used).max(0) as usize;
            let body: String = text
                .as_deref()
                .unwrap_or("")
                .chars()
                .take(MAX_INDEX_TEXT.min(cap) / 4)
                .collect();
            c.execute(
                "DELETE FROM docs WHERE mount_id = ?1 AND file_id = ?2",
                params![mount_id, file_id],
            )
            .map_err(io)?;
            c.execute(
                "INSERT INTO docs(mount_id, file_id, name, body) VALUES (?1, ?2, ?3, ?4)",
                params![mount_id, file_id, name, body],
            )
            .map_err(io)?;
            c.execute(
                "UPDATE files SET indexed = 1, has_text = ?3 WHERE mount_id = ?1 AND file_id = ?2",
                params![mount_id, file_id, text.is_some() as i64],
            )
            .map_err(io)?;
            drop(c);
            std::thread::sleep(
                crate::files_v2::intel::budget::Budget::from_env().rest_after(started.elapsed()),
            );
        }
        Ok(())
    }

    pub fn counts(&self, mount_id: &str) -> rusqlite::Result<Counts> {
        self.c().query_row(
            "SELECT COUNT(*), COALESCE(SUM(indexed), 0) FROM files WHERE mount_id = ?1",
            params![mount_id],
            |r| {
                Ok(Counts {
                    files: r.get(0)?,
                    indexed: r.get(1)?,
                    capped: false,
                })
            },
        )
    }

    /// Best matches first. An empty or unusable query matches nothing.
    pub fn search(
        &self,
        mount_ids: &[String],
        query: &str,
        limit: usize,
    ) -> rusqlite::Result<Vec<(String, Hit)>> {
        let Some(expr) = crate::files_v2::intel::match_expr(query) else {
            return Ok(Vec::new());
        };
        if mount_ids.is_empty() {
            return Ok(Vec::new());
        }
        let marks = (0..mount_ids.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(",");
        // FTS5 auxiliary functions need the table's own name, so `docs` is not aliased.
        let sql = format!(
            "SELECT docs.mount_id, docs.file_id, f.name, f.rel_path, snippet(docs, 3, '', '', '...', 16), -bm25(docs), f.modified_at
             FROM docs JOIN files f ON f.mount_id = docs.mount_id AND f.file_id = docs.file_id
             WHERE docs MATCH ?1 AND docs.mount_id IN ({marks}) ORDER BY bm25(docs) LIMIT {}",
            limit.clamp(1, 50)
        );
        let mut values: Vec<rusqlite::types::Value> = vec![expr.into()];
        values.extend(
            mount_ids
                .iter()
                .map(|m| rusqlite::types::Value::from(m.clone())),
        );
        let c = self.c();
        let mut s = c.prepare(&sql)?;
        let rows = s.query_map(rusqlite::params_from_iter(values), |r| {
            Ok((
                r.get::<_, String>(0)?,
                Hit {
                    file_id: r.get(1)?,
                    name: r.get(2)?,
                    path: r.get(3)?,
                    snippet: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    score: r.get(5)?,
                    modified_at: r.get(6)?,
                },
            ))
        })?;
        rows.collect()
    }

    pub fn is_current(&self, mount: &str, file: &str, dir: &Path) -> rusqlite::Result<bool> {
        let saved: Option<(String, String)> = self
            .c()
            .query_row(
                "SELECT rel_path, sig FROM files WHERE mount_id = ?1 AND file_id = ?2",
                params![mount, file],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(saved.is_some_and(|(rel, sig)| fingerprint(dir, &rel).is_some_and(|live| live == sig)))
    }

    pub fn file(&self, mount_id: &str, file_id: &str) -> rusqlite::Result<Option<FileRow>> {
        self.c()
            .query_row(
                "SELECT file_id, name, rel_path, mime, size, modified_at FROM files WHERE mount_id = ?1 AND file_id = ?2",
                params![mount_id, file_id],
                row,
            )
            .optional()
    }

    pub fn list(
        &self,
        mount_id: &str,
        limit: usize,
        offset: usize,
    ) -> rusqlite::Result<Vec<FileRow>> {
        let c = self.c();
        let mut s = c.prepare(
            "SELECT file_id, name, rel_path, mime, size, modified_at FROM files WHERE mount_id = ?1 ORDER BY rel_path LIMIT ?2 OFFSET ?3",
        )?;
        let rows = s.query_map(params![mount_id, limit as i64, offset as i64], row)?;
        rows.collect()
    }

    pub fn mounts(&self) -> rusqlite::Result<Vec<String>> {
        let c = self.c();
        let mut s = c.prepare("SELECT mount_id FROM files UNION SELECT mount_id FROM docs")?;
        let rows = s.query_map([], |r| r.get(0))?;
        rows.collect()
    }

    /// Drop everything indexed for a mount (unmount, disconnect).
    pub fn forget(&self, mount_id: &str) -> rusqlite::Result<()> {
        let c = self.c();
        c.execute("DELETE FROM files WHERE mount_id = ?1", params![mount_id])?;
        c.execute("DELETE FROM docs WHERE mount_id = ?1", params![mount_id])?;
        // FTS segments can otherwise retain deleted bodies until a merge.
        c.execute("INSERT INTO docs(docs) VALUES ('rebuild')", [])?;
        Ok(())
    }
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        file_id: r.get(0)?,
        name: r.get(1)?,
        path: r.get(2)?,
        mime: r.get(3)?,
        size: r.get(4)?,
        modified_at: r.get(5)?,
    })
}

fn io(e: rusqlite::Error) -> std::io::Error {
    std::io::Error::other(e)
}

/// The stable id of a file inside a mount: a hash of its relative path.
pub fn file_id(rel: &str) -> String {
    let digest = Sha256::digest(rel.as_bytes());
    format!("f_{}", &hex::encode(digest)[..20])
}

struct Listed {
    row: FileRow,
    sig: String,
}

/// Files under `dir`, relative paths with `/`. Errors only when `dir` itself
/// can't be read (signed out, unmounted).
fn walk(dir: &Path) -> std::io::Result<(Vec<Listed>, bool)> {
    std::fs::read_dir(dir)?;
    let mut out = Vec::new();
    let started = std::time::Instant::now();
    let mut visited = 0usize;
    let mut capped = false;
    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    while let Some((folder, depth)) = stack.pop() {
        let folder = safe_join(
            dir,
            &folder
                .strip_prefix(dir)
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .replace('\\', "/"),
        )
        .ok_or_else(|| std::io::Error::other("Folder changed during scan"))?;
        let entries = std::fs::read_dir(&folder)?;
        for entry in entries {
            let entry = entry?;
            visited += 1;
            if visited > MAX_ENTRIES || started.elapsed() > std::time::Duration::from_secs(5) {
                return Ok((out, true));
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if skip_name(&name) {
                continue;
            }
            // `file_type` does not follow symlinks: a link is never entered or read.
            let Ok(ft) = entry.file_type() else { continue };
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH && stack.len() < MAX_ENTRIES {
                    stack.push((path, depth + 1));
                } else {
                    capped = true;
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            if out.len() >= MAX_FILES {
                return Ok((out, true));
            }
            let Ok(meta) = entry.metadata() else { continue };
            let Ok(rel) = path.strip_prefix(dir) else {
                continue;
            };
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let modified_at = chrono::DateTime::from_timestamp(modified, 0)
                .unwrap_or_default()
                .to_rfc3339();
            let size = meta.len() as i64;
            out.push(Listed {
                sig: fingerprint(dir, &rel).unwrap_or_default(),
                row: FileRow {
                    file_id: file_id(&rel),
                    mime: mime_for(&name).into(),
                    name,
                    path: rel,
                    size,
                    modified_at,
                },
            });
        }
    }
    Ok((out, capped))
}

/// Hidden files, Drive's own bookkeeping and partial downloads.
fn skip_name(name: &str) -> bool {
    name.starts_with('.')
        || name.starts_with("~$")
        || name == "desktop.ini"
        || name == "Icon\r"
        || name.ends_with(".tmp")
}

/// `rel` under `dir`, refusing anything that climbs out or passes a link.
pub fn safe_join(dir: &Path, rel: &str) -> Option<PathBuf> {
    if !dir.is_absolute() {
        return None;
    }
    // Check the root and every ancestor too, including Windows junctions.
    for ancestor in dir.ancestors() {
        let m = std::fs::symlink_metadata(ancestor).ok()?;
        if m.file_type().is_symlink() {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
    }
    if rel.is_empty() {
        return Some(dir.to_path_buf());
    }
    let mut path = dir.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains('\\')
            || part.contains(':')
        {
            return None;
        }
        path.push(part);
        if let Ok(m) = std::fs::symlink_metadata(&path) {
            if m.file_type().is_symlink() {
                return None;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
        }
    }
    Some(path)
}

fn signature(m: &std::fs::Metadata) -> String {
    let nanos = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return format!(
            "{}:{nanos}:{}:{}:{}:{}",
            m.len(),
            m.dev(),
            m.ino(),
            m.ctime(),
            m.ctime_nsec()
        );
    }
    #[cfg(not(unix))]
    format!("{}:{nanos}", m.len())
}

/// Open every component relative to an already opened directory; O_NOFOLLOW
/// closes the check/open race (including replacement of the mount root).
#[cfg(unix)]
fn open_file(dir: &Path, rel: &str) -> Option<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let path = safe_join(dir, rel)?;
    let mut parent = std::fs::File::open("/").ok()?;
    let parts: Vec<_> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(p) => Some(p),
            _ => None,
        })
        .collect();
    for (i, part) in parts.iter().enumerate() {
        let name = std::ffi::CString::new(part.as_bytes()).ok()?;
        let flags = libc::O_RDONLY
            | libc::O_NOFOLLOW
            | libc::O_CLOEXEC
            | libc::O_NONBLOCK
            | if i + 1 < parts.len() {
                libc::O_DIRECTORY
            } else {
                0
            };
        let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return None;
        }
        parent = unsafe { std::fs::File::from_raw_fd(fd) };
    }
    parent.metadata().ok()?.is_file().then_some(parent)
}

#[cfg(windows)]
fn open_file(dir: &Path, rel: &str) -> Option<std::fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let path = safe_join(dir, rel)?;
    let mut parents = Vec::new();
    // Hold every directory without FILE_SHARE_DELETE/WRITE while resolving
    // the next component: junction substitution cannot race the open.
    let mut ancestors: Vec<_> = path.parent()?.ancestors().collect();
    ancestors.reverse();
    for ancestor in ancestors {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x02000000 | 0x00200000)
            .open(ancestor)
            .ok()?;
        let meta = file.metadata().ok()?;
        if meta.file_attributes() & 0x400 != 0 || !meta.is_dir() {
            return None;
        }
        parents.push(file);
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if meta.file_attributes() & 0x400 != 0 || !meta.is_file() {
        return None;
    }
    Some(file)
}

#[cfg(not(any(unix, windows)))]
fn open_file(_dir: &Path, _rel: &str) -> Option<std::fs::File> {
    None
}

// Memory-only snapshots: no plaintext scratch file survives process exit.
// Each operation holds at most 20 MiB + 1 byte of source data; API concurrency
// is two and the scanner is single-threaded. No parser/decompressor runs here.
struct Snapshot {
    bytes: Vec<u8>,
    meta: std::fs::Metadata,
    sig: String,
}

fn snapshot(dir: &Path, rel: &str) -> Option<Snapshot> {
    use std::io::Read;
    let source = open_file(dir, rel)?;
    let before = source.metadata().ok()?;
    if before.len() > MAX_EXTRACT_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    let mut input = source.take(MAX_EXTRACT_BYTES + 1);
    input.read_to_end(&mut bytes).ok()?;
    let after = input.get_ref().metadata().ok()?;
    if bytes.len() as u64 > MAX_EXTRACT_BYTES
        || bytes.len() as u64 != before.len()
        || signature(&before) != signature(&after)
    {
        return None;
    }
    let sig = format!(
        "v2:{}:{}",
        signature(&after),
        hex::encode(Sha256::digest(&bytes))
    );
    Some(Snapshot {
        bytes,
        meta: after,
        sig,
    })
}

fn fingerprint(dir: &Path, rel: &str) -> Option<String> {
    let meta = open_file(dir, rel)?.metadata().ok()?;
    if !supported_text(rel) || meta.len() > MAX_EXTRACT_BYTES {
        // Metadata-only entries never carry cached content.
        return Some(format!("v2:metadata:{}", signature(&meta)));
    }
    Some(snapshot(dir, rel)?.sig)
}

pub fn read_current(dir: &Path, row: &FileRow) -> Option<FileText> {
    let live = open_file(dir, &row.path)?.metadata().ok()?;
    let mut fresh = row.clone();
    fresh.size = live.len() as i64;
    fresh.modified_at = chrono::DateTime::<chrono::Utc>::from(live.modified().ok()?).to_rfc3339();
    if !supported_text(&row.name) || live.len() > MAX_EXTRACT_BYTES {
        return Some(read_for_agent(&[], &fresh));
    }
    let snap = snapshot(dir, &row.path)?;
    fresh.size = snap.meta.len() as i64;
    fresh.modified_at =
        chrono::DateTime::<chrono::Utc>::from(snap.meta.modified().ok()?).to_rfc3339();
    Some(read_for_agent(&snap.bytes, &fresh))
}

pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "gdoc" => "application/vnd.google-apps.document",
        "gsheet" => "application/vnd.google-apps.spreadsheet",
        "gslides" => "application/vnd.google-apps.presentation",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "txt" | "log" => "text/plain",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

/// A Google Docs/Sheets/Slides pointer file: no content on disk.
pub fn is_google_pointer(name: &str) -> bool {
    mime_for(name).starts_with("application/vnd.google-apps.")
}

/// Explicit allowlist: bounded UTF-8 only; never call the Files document parser.
fn supported_text(name: &str) -> bool {
    matches!(
        name.rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "txt"
            | "md"
            | "markdown"
            | "csv"
            | "tsv"
            | "log"
            | "json"
            | "jsonl"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "py"
            | "swift"
            | "kt"
            | "java"
            | "c"
            | "h"
            | "cpp"
            | "toml"
            | "yaml"
            | "yml"
            | "sh"
            | "sql"
    )
}

pub fn extract(bytes: &[u8], name: &str) -> Option<String> {
    if !supported_text(name) || bytes.len() as u64 > MAX_EXTRACT_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    if text.contains('\0') {
        return None;
    }
    Some(text.chars().take(MAX_READ_CHARS + 1).collect())
}

/// The text of a file for `read_text`: extracted text, or a short note for
/// files that have none.
pub fn read_for_agent(bytes: &[u8], row: &FileRow) -> FileText {
    let (text, truncated) = if is_google_pointer(&row.name) {
        (
            format!(
                "\"{}\" is a Google {} stored online only. Its text is not on this computer; export it from Google Drive as Markdown, plain text, CSV or TSV and import the exported file into Files, or save it in this mounted folder. Selected-file import is not configured.",
                row.name,
                match row.mime.rsplit('.').next() { Some("spreadsheet") => "Sheet", Some("presentation") => "Slides deck", _ => "Doc" }
            ),
            false,
        )
    } else if row.size as u64 > MAX_EXTRACT_BYTES {
        (
            format!(
                "\"{}\" is {} MB, too large to read here.",
                row.name,
                row.size / (1024 * 1024)
            ),
            false,
        )
    } else {
        match extract(bytes, &row.name) {
            Some(t) => clip(t),
            None => (
                format!(
                    "\"{}\" ({}, {} bytes) is metadata-only here. No document content was read. Export to UTF-8 text, Markdown or CSV and save it in the mounted folder. PDF, Office documents and archives are not parsed by this local source.",
                    row.name, row.mime, row.size
                ),
                false,
            ),
        }
    };
    FileText {
        name: row.name.clone(),
        mime: row.mime.clone(),
        text,
        modified_at: row.modified_at.clone(),
        truncated,
    }
}

fn clip(t: String) -> (String, bool) {
    if t.chars().count() <= MAX_READ_CHARS {
        return (t, false);
    }
    (t.chars().take(MAX_READ_CHARS).collect(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn a_pass_indexes_text_finds_it_and_forgets_deleted_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path())
            .unwrap()
            .join("2027 Launch");
        std::fs::create_dir_all(root.join("Finance")).unwrap();
        std::fs::write(
            root.join("Finance/budget.csv"),
            "line,amount\npaid ads,18000\n",
        )
        .unwrap();
        std::fs::write(
            root.join("Press release.md"),
            "# Launch\nWe ship the phone app in March.",
        )
        .unwrap();
        std::fs::write(root.join("Plan.gdoc"), "{\"doc_id\":\"abc\"}").unwrap();
        std::fs::write(root.join(".hidden"), "secret").unwrap();
        let index = Index::open(
            &std::fs::canonicalize(dir.path())
                .unwrap()
                .join("index.sqlite"),
        )
        .unwrap();

        let counts = index.pass("m1", &root).unwrap();
        assert_eq!((counts.files, counts.indexed), (3, 3));

        let hits = index.search(&["m1".into()], "paid ads", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1.path, "Finance/budget.csv");
        // Google pointers are found by name, never by a body we don't have.
        assert_eq!(
            index.search(&["m1".into()], "Plan", 10).unwrap()[0].1.name,
            "Plan.gdoc"
        );
        // Another mount's index is not searched.
        assert!(index
            .search(&["m2".into()], "paid ads", 10)
            .unwrap()
            .is_empty());

        std::fs::remove_file(root.join("Finance/budget.csv")).unwrap();
        let counts = index.pass("m1", &root).unwrap();
        assert_eq!(counts.files, 2);
        assert!(index
            .search(&["m1".into()], "paid ads", 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn safe_join_refuses_climbing_out_and_links() {
        let temp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(temp.path()).unwrap();
        assert!(safe_join(&dir, "../etc/passwd").is_none());
        assert!(safe_join(dir.as_path(), "a/../../b").is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", dir.as_path().join("link")).unwrap();
            assert!(safe_join(dir.as_path(), "link/passwd").is_none());
        }
        assert_eq!(
            safe_join(dir.as_path(), "a/b.txt").unwrap(),
            dir.as_path().join("a").join("b.txt")
        );
    }

    #[test]
    fn document_and_archive_payloads_are_never_parsed() {
        for name in ["a.pdf", "a.docx", "a.xlsx", "a.pptx", "a.zip", "a.gdoc"] {
            assert!(extract(b"PK hostile compressed content", name).is_none());
            let row = FileRow {
                file_id: "f".into(),
                name: name.into(),
                path: name.into(),
                mime: mime_for(name).into(),
                size: 29,
                modified_at: "now".into(),
            };
            let notice = read_for_agent(b"PK hostile compressed content", &row);
            assert!(!notice.text.contains("hostile compressed content"));
            assert!(notice.text.contains("export") || notice.text.contains("Export"));
        }
        assert_eq!(
            extract(b"item,amount\nlaunch,42", "budget.csv").unwrap(),
            "item,amount\nlaunch,42"
        );
        assert!(extract(b"bad\0binary", "a.txt").is_none());
    }

    #[test]
    fn preserved_size_and_mtime_cannot_preserve_a_content_fingerprint() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let p = root.join("note.txt");
        std::fs::write(&p, "private phrase").unwrap();
        let before = snapshot(&root, "note.txt").unwrap();
        let modified = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::fs::write(&p, "changed phrase").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let after = snapshot(&root, "note.txt").unwrap();
        assert_eq!(before.meta.len(), after.meta.len());
        assert_eq!(
            before.meta.modified().unwrap(),
            after.meta.modified().unwrap()
        );
        assert_ne!(before.sig.rsplit(':').next(), after.sig.rsplit(':').next());
    }

    #[test]
    #[cfg(unix)]
    fn cached_snippets_are_rejected_after_edit_and_replacement_and_old_rows_are_invalidated() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let p = root.join("note.txt");
        std::fs::write(&p, "private phrase").unwrap();
        let db = root.join("index.sqlite");
        let idx = Index::open(&db).unwrap();
        idx.pass("m", &root).unwrap();
        let hit = idx
            .search(&["m".into()], "private", 10)
            .unwrap()
            .remove(0)
            .1;
        let modified = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::fs::write(&p, "changed phrase").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert!(!idx.is_current("m", &hit.file_id, &root).unwrap());
        idx.pass("m", &root).unwrap();
        assert!(idx.search(&["m".into()], "private", 10).unwrap().is_empty());
        std::fs::remove_file(&p).unwrap();
        std::fs::write(&p, "another phrase").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert!(!idx.is_current("m", &hit.file_id, &root).unwrap());
        idx.c().pragma_update(None, "user_version", 0).unwrap();
        drop(idx);
        let reopened = Index::open(&db).unwrap();
        assert!(reopened
            .search(&["m".into()], "changed", 10)
            .unwrap()
            .is_empty());
        assert_eq!(reopened.counts("m").unwrap().files, 0);
    }

    #[test]
    #[cfg(unix)]
    fn private_storage_corrects_permissions_and_rejects_links_and_sidecars() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let db = root.join("index.sqlite");
        std::fs::write(&db, "").unwrap();
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(Index::open(&db).unwrap());
        assert_eq!(
            std::fs::metadata(&db).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let target = root.join("outside");
        std::fs::write(&target, "keep this").unwrap();
        symlink(&target, root.join("index.sqlite-wal")).unwrap();
        assert!(Index::open(&db).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep this");
        std::fs::remove_file(root.join("index.sqlite-wal")).unwrap();
        std::fs::remove_file(&db).unwrap();
        symlink(&target, &db).unwrap();
        assert!(Index::open(&db).is_err());
        std::fs::remove_file(&db).unwrap();
        std::fs::hard_link(&target, &db).unwrap();
        assert!(Index::open(&db).is_err());
    }

    #[test]
    #[cfg(not(unix))]
    fn unverified_private_storage_fails_closed() {
        let temp = tempfile::tempdir().unwrap();
        assert!(Index::open(&temp.path().join("index.sqlite")).is_err());
    }
}
