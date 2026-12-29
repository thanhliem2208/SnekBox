use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use snekbox_core::{sanitize_secret_text, Result};
use snekbox_storage::write_json_atomic;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictCase {
    NewLocal,
    Unchanged,
    LocalModifiedOnly,
    RemoteModifiedOnly,
    BothModifiedSame,
    BothModifiedConflict,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BaselineEntry {
    pub sha256: String,
    pub size: u64,
    pub deployed_at: String,
    #[serde(default)]
    pub deploy_id: String,
    #[serde(default)]
    pub transformed: bool,
    #[serde(default)]
    pub rolled_back: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BaselineDoc {
    pub version: u32,
    pub key: String,
    pub updated_at: String,
    pub files: HashMap<String, BaselineEntry>,
}

#[derive(Default)]
struct PreviewDiffs {
    items: HashMap<(String, String), (String, String, Instant)>,
}

fn preview_cache() -> &'static Mutex<PreviewDiffs> {
    static CACHE: OnceLock<Mutex<PreviewDiffs>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(PreviewDiffs::default()))
}

pub fn store_preview_diff(
    preview_id: &str,
    rel_path: &str,
    local_text: String,
    remote_text: String,
) {
    let mut cache = preview_cache().lock().unwrap();
    cache
        .items
        .retain(|_, (_, _, created)| created.elapsed() < Duration::from_secs(600));
    if cache.items.len() >= 128 {
        if let Some(oldest) = cache
            .items
            .iter()
            .min_by_key(|(_, (_, _, created))| *created)
            .map(|(id, _)| id.clone())
        {
            cache.items.remove(&oldest);
        }
    }
    cache.items.insert(
        (preview_id.to_string(), rel_path.to_string()),
        (
            sanitize_secret_text(&local_text),
            sanitize_secret_text(&remote_text),
            Instant::now(),
        ),
    );
}

pub fn get_conflict_file_diff(preview_id: &str, rel_path: &str) -> Value {
    let cache = preview_cache().lock().unwrap();
    let pair = cache
        .items
        .get(&(preview_id.to_string(), rel_path.to_string()))
        .filter(|(_, _, created)| created.elapsed() < Duration::from_secs(600));
    match pair {
        Some((local, remote, _)) => {
            let is_env = rel_path.ends_with(".env") || rel_path.contains("/.env");
            let local_out = if is_env {
                "[ẨN NỘI DUNG .env]".to_string()
            } else {
                local.clone()
            };
            let remote_out = if is_env {
                "[ẨN NỘI DUNG .env]".to_string()
            } else {
                remote.clone()
            };
            json!({
                "found": true,
                "relPath": rel_path,
                "local": local_out,
                "remote": remote_out,
                "redacted": is_env
            })
        }
        None => json!({ "found": false, "relPath": rel_path }),
    }
}

pub fn build_baseline_key(
    project_dir: &str,
    host: &str,
    port: u16,
    remote_base: &str,
    environment: &str,
) -> String {
    let clean_dir = project_dir.trim().to_ascii_lowercase();
    let clean_host = host.trim().to_ascii_lowercase();
    let norm_remote = format!(
        "/{}",
        remote_base.trim().replace('\\', "/").trim_matches('/')
    );
    let clean_env = if environment.trim().is_empty() {
        "demo".to_string()
    } else {
        environment.trim().to_ascii_lowercase()
    };
    format!(
        "{}::{}::{}::{}::{}",
        clean_dir, clean_host, port, norm_remote, clean_env
    )
}

fn baseline_file_path(dir: &Path, key: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(key.as_bytes());
    let hash = hex::encode(hasher.finalize());
    dir.join(format!("{}.json", &hash[..24]))
}

pub fn load_baseline(dir: &Path, key: &str) -> BaselineDoc {
    let file = baseline_file_path(dir, key);
    if !file.exists() {
        return BaselineDoc {
            version: 1,
            key: key.to_string(),
            updated_at: String::new(),
            files: HashMap::new(),
        };
    }
    fs::read_to_string(&file)
        .ok()
        .and_then(|s| serde_json::from_str::<BaselineDoc>(&s).ok())
        .unwrap_or(BaselineDoc {
            version: 1,
            key: key.to_string(),
            updated_at: String::new(),
            files: HashMap::new(),
        })
}

pub fn save_baseline(dir: &Path, key: &str, doc: &mut BaselineDoc) -> Result<()> {
    doc.version = 1;
    doc.key = key.to_string();
    doc.updated_at = Utc::now().to_rfc3339();
    write_json_atomic(&baseline_file_path(dir, key), doc, false)
}

pub fn update_baseline_entries(
    dir: &Path,
    key: &str,
    entries: &HashMap<String, BaselineEntry>,
) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut doc = load_baseline(dir, key);
    for (rel, entry) in entries {
        let norm = rel.replace('\\', "/").trim_start_matches('/').to_string();
        if !norm.is_empty() && !entry.sha256.is_empty() {
            doc.files.insert(norm, entry.clone());
        }
    }
    save_baseline(dir, key, &mut doc)
}

pub fn sync_baseline_after_rollback(
    dir: &Path,
    key: &str,
    restored: &[(String, String, u64)],
    deleted: &[String],
    deploy_id: &str,
) -> Result<()> {
    let mut doc = load_baseline(dir, key);
    let now = Utc::now().to_rfc3339();
    for (rel, sha, size) in restored {
        let norm = rel.replace('\\', "/").trim_start_matches('/').to_string();
        doc.files.insert(
            norm,
            BaselineEntry {
                sha256: sha.clone(),
                size: *size,
                deployed_at: now.clone(),
                deploy_id: deploy_id.to_string(),
                transformed: false,
                rolled_back: true,
            },
        );
    }
    for rel in deleted {
        let norm = rel.replace('\\', "/").trim_start_matches('/').to_string();
        doc.files.remove(&norm);
    }
    save_baseline(dir, key, &mut doc)
}

pub fn classify_conflict(
    base_sha: Option<&str>,
    local_sha: &str,
    remote_sha: Option<&str>,
) -> ConflictCase {
    match (base_sha, remote_sha) {
        (_, None) => ConflictCase::NewLocal,
        (None, Some(r)) if r == local_sha => ConflictCase::BothModifiedSame,
        (None, Some(_)) => ConflictCase::BothModifiedConflict,
        (Some(b), Some(r)) if local_sha == b && r == b => ConflictCase::Unchanged,
        (Some(b), Some(r)) if local_sha != b && r == b => ConflictCase::LocalModifiedOnly,
        (Some(b), Some(r)) if local_sha == b && r != b => ConflictCase::RemoteModifiedOnly,
        (Some(_), Some(r)) if local_sha == r => ConflictCase::BothModifiedSame,
        (Some(_), Some(_)) => ConflictCase::BothModifiedConflict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_six_conflict_cases() {
        assert_eq!(classify_conflict(None, "a", None), ConflictCase::NewLocal);
        assert_eq!(
            classify_conflict(Some("a"), "a", Some("a")),
            ConflictCase::Unchanged
        );
        assert_eq!(
            classify_conflict(Some("a"), "b", Some("a")),
            ConflictCase::LocalModifiedOnly
        );
        assert_eq!(
            classify_conflict(Some("a"), "a", Some("b")),
            ConflictCase::RemoteModifiedOnly
        );
        assert_eq!(
            classify_conflict(Some("a"), "b", Some("b")),
            ConflictCase::BothModifiedSame
        );
        assert_eq!(
            classify_conflict(Some("a"), "b", Some("c")),
            ConflictCase::BothModifiedConflict
        );
    }

    #[test]
    fn isolates_baseline_keys() {
        let k1 = build_baseline_key("D:/www/shop", "host1", 21, "/public_html", "demo");
        let k2 = build_baseline_key("D:/www/shop", "host1", 21, "/public_html", "prod");
        assert_ne!(k1, k2);
    }
}
