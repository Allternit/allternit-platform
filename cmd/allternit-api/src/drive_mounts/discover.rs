//! Finding Google Drive for desktop on this computer (`gdrive_local`).
//!
//! - **macOS:** every signed-in account is a folder
//!   `~/Library/CloudStorage/GoogleDrive-<email>/` holding `My Drive` and,
//!   for Workspace accounts, `Shared drives`. Signing out removes the folder.
//! - **Windows:** unavailable: no authoritative provider/ACL verification here.
//! - **Linux:** Google ships no Drive client, so nothing is found and the UI
//!   reports no local source. Selected-file picker remains unconfigured.
//!
//! A found folder becomes a source with a stable id (a hash of its path), so
//! mounts keep pointing at it across restarts. A source whose folder is gone
//! (signed out, app quit, drive letter unmounted) stays listed as
//! `signed_out` until it comes back.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// One Drive for desktop folder found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub label: String,
    pub path: PathBuf,
    pub account_email: Option<String>,
}

/// The stable source id for a local Drive folder.
pub fn source_id(path: &Path) -> String {
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    format!("gdl_{}", &hex::encode(digest)[..16])
}

/// Every Drive for desktop folder on this computer, in a stable order.
pub fn discover() -> Vec<Found> {
    let mut out = Vec::new();
    if !cfg!(any(target_os = "macos", windows)) {
        return out;
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        out.extend(discover_in_cloud_storage(
            &home.join("Library/CloudStorage"),
        ));
    }
    // Windows discovery is unavailable until authoritative provider identity
    // and private ACL-backed index storage are implemented. Folder names,
    // desktop.ini, shortcuts and drive letters do not establish Drive identity.
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

/// macOS File Provider folders: `GoogleDrive-<email>`.
pub fn discover_in_cloud_storage(dir: &Path) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.take(256).flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(email) = name.strip_prefix("GoogleDrive-") else {
            continue;
        };
        let path = entry.path();
        if super::index::safe_join(&path, "My Drive").is_none() || !path.join("My Drive").is_dir() {
            continue;
        }
        let email = email.trim();
        let email = (!email.is_empty()).then(|| email.to_string());
        let label = match &email {
            Some(e) => format!("Google Drive ({e})"),
            None => "Google Drive".to_string(),
        };
        // Scope consent to content folders, never the provider account root.
        for child in ["My Drive", "Shared drives"] {
            let Some(content) = super::index::safe_join(&path, child) else {
                continue;
            };
            if !content.is_dir() {
                continue;
            }
            out.push(Found {
                id: source_id(&content),
                label: format!("{label} / {child}"),
                path: content,
                account_email: email.clone(),
            });
        }
    }
    out
}

/// No name-based profile/volume fallback: uncertain roots are refused.
pub fn discover_in_profile(_home: &Path) -> Vec<Found> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cloud_storage_account_folder_is_one_source_with_its_email() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("GoogleDrive-you@gmail.com/My Drive")).unwrap();
        std::fs::create_dir_all(tmp.path().join("OneDrive-Personal")).unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let found = discover_in_cloud_storage(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].account_email.as_deref(), Some("you@gmail.com"));
        assert_eq!(found[0].label, "Google Drive (you@gmail.com) / My Drive");
        assert_eq!(
            found[0].id,
            source_id(&root.join("GoogleDrive-you@gmail.com/My Drive"))
        );
    }
    #[test]
    fn ordinary_named_folders_do_not_establish_a_drive_source() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("My Drive")).unwrap();
        std::fs::create_dir(temp.path().join("Google Drive")).unwrap();
        std::fs::write(temp.path().join("Google Drive/desktop.ini"), "anything").unwrap();
        assert!(discover_in_profile(temp.path()).is_empty());
        assert!(discover_in_cloud_storage(temp.path()).is_empty());
    }
}
