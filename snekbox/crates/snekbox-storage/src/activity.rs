use crate::atomic::write_json_atomic;
use chrono::Utc;
use snekbox_core::{sanitize_secret_text, ActivityEntry, Result};
use std::fs;
use std::path::Path;
use uuid::Uuid;

const MAX_ITEMS: usize = 200;

fn read_all(file: &Path) -> Vec<ActivityEntry> {
    if !file.exists() {
        return Vec::new();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<ActivityEntry>>(&s).ok())
        .unwrap_or_default()
}

pub fn append_activity(
    file: &Path,
    category: &str,
    action: &str,
    target: &str,
    status: &str,
    detail: &str,
) -> Result<ActivityEntry> {
    let mut items = read_all(file);
    let safe_status = match status {
        "ok" | "warn" | "error" | "info" => status,
        _ => "ok",
    };
    let clean_detail: String = sanitize_secret_text(detail).chars().take(400).collect();
    let entry = ActivityEntry {
        id: format!("act_{}_{}", Utc::now().timestamp_millis(), &Uuid::new_v4().simple().to_string()[..6]),
        at: Utc::now().to_rfc3339(),
        category: if category.is_empty() { "system".into() } else { category.into() },
        action: action.to_string(),
        target: target.to_string(),
        status: safe_status.to_string(),
        detail: clean_detail,
    };
    items.insert(0, entry.clone());
    items.truncate(MAX_ITEMS);
    write_json_atomic(file, &items, false)?;
    Ok(entry)
}

pub fn list_activities(file: &Path, limit: usize) -> Vec<ActivityEntry> {
    let cap = limit.clamp(1, MAX_ITEMS);
    read_all(file).into_iter().take(cap).collect()
}

pub fn clear_activities(file: &Path) -> Result<Vec<ActivityEntry>> {
    write_json_atomic(file, &Vec::<ActivityEntry>::new(), false)?;
    Ok(Vec::new())
}
