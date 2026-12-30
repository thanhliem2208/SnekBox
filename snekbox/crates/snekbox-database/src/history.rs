use chrono::Utc;
use snekbox_storage::write_json_atomic;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use uuid::Uuid;

const MAX_ITEMS: usize = 150;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbHistoryEntry {
    pub id: String,
    pub at: String,
    pub operation: String,
    pub database: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub bytes: u64,
    pub status: String,
    #[serde(default)]
    pub detail: String,
}

pub fn append_db_history(
    file: &Path,
    operation: &str,
    database: &str,
    file_rel: &str,
    bytes: u64,
    status: &str,
    detail: &str,
) -> Option<DbHistoryEntry> {
    let mut list: Vec<DbHistoryEntry> = if file.exists() {
        fs::read_to_string(file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let entry = DbHistoryEntry {
        id: format!(
            "dbh_{}_{}",
            Utc::now().timestamp_millis(),
            &Uuid::new_v4().simple().to_string()[..4]
        ),
        at: Utc::now().to_rfc3339(),
        operation: operation.to_string(),
        database: database.to_string(),
        file: file_rel.to_string(),
        bytes,
        status: if matches!(status, "error" | "failed") { "failed" } else { "ok" }.to_string(),
        detail: detail.chars().take(300).collect(),
    };
    list.insert(0, entry.clone());
    list.truncate(MAX_ITEMS);
    write_json_atomic(file, &list, false).ok()?;
    Some(entry)
}

pub fn list_db_history(file: &Path, limit: usize) -> Vec<DbHistoryEntry> {
    if !file.exists() {
        return Vec::new();
    }
    let cap = limit.clamp(1, MAX_ITEMS);
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<DbHistoryEntry>>(&s).ok())
        .map(|items| items.into_iter().take(cap).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_failed_imports_in_history() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("db-history.json");
        append_db_history(&path, "restore", "test", "broken.sql", 0, "failed", "ERROR 1064").unwrap();
        let history = list_db_history(&path, 1);
        assert_eq!(history[0].status, "failed");
        assert_eq!(history[0].detail, "ERROR 1064");
    }
}
