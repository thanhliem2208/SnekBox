use chrono::{DateTime, Duration, Utc};
use snekbox_core::Result;
use snekbox_storage::write_json_atomic;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn default_version() -> u32 {
    2
}

fn default_interval_hours() -> u64 {
    24
}

fn default_retention() -> usize {
    10
}

fn default_backup_type() -> String {
    "full".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupScheduleItem {
    #[serde(default)]
    pub id: String,
    pub project: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(rename = "type", default = "default_backup_type")]
    pub backup_type: String,
    #[serde(default = "default_interval_hours")]
    pub interval_hours: u64,
    #[serde(default = "default_retention")]
    pub retention: usize,
    #[serde(default)]
    pub last_run_at: String,
    #[serde(default)]
    pub last_success_at: String,
    #[serde(default)]
    pub next_run_at: String,
    #[serde(default)]
    pub last_error: String,
    #[serde(default)]
    pub last_backup_id: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSchedule {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_interval_hours")]
    pub interval_hours: u64,
    #[serde(default = "default_retention")]
    pub retention: usize,
    #[serde(default)]
    pub last_run_at: String,
    #[serde(default)]
    pub needs_project_selection: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<Value>,
    #[serde(default)]
    pub items: Vec<BackupScheduleItem>,
}

impl Default for BackupSchedule {
    fn default() -> Self {
        Self {
            version: 2,
            enabled: false,
            interval_hours: 24,
            retention: 10,
            last_run_at: String::new(),
            needs_project_selection: false,
            legacy: None,
            items: Vec::new(),
        }
    }
}

pub fn normalize_schedule_item(raw: &BackupScheduleItem) -> BackupScheduleItem {
    let mut item = raw.clone();
    item.project = item.project.trim().to_string();
    if item.id.trim().is_empty() {
        item.id = format!("sched_{}", item.project);
    }
    if !matches!(item.backup_type.as_str(), "full" | "source" | "database") {
        item.backup_type = "full".into();
    }
    item.interval_hours = item.interval_hours.clamp(1, 720);
    item.retention = item.retention.clamp(1, 100);
    if item.enabled {
        if item.next_run_at.trim().is_empty() {
            let base = if !item.last_success_at.trim().is_empty() {
                DateTime::parse_from_rfc3339(&item.last_success_at)
                    .map(|d| d.with_timezone(&Utc))
                    .ok()
            } else if !item.last_run_at.trim().is_empty() {
                DateTime::parse_from_rfc3339(&item.last_run_at)
                    .map(|d| d.with_timezone(&Utc))
                    .ok()
            } else {
                None
            };
            let next = base.unwrap_or_else(Utc::now) + Duration::hours(item.interval_hours as i64);
            item.next_run_at = next.to_rfc3339();
        }
    } else {
        item.next_run_at.clear();
    }
    item
}

pub fn load_backup_schedule(file: &Path) -> BackupSchedule {
    if !file.exists() {
        return BackupSchedule::default();
    }
    let Ok(text) = fs::read_to_string(file) else {
        return BackupSchedule::default();
    };
    let Ok(raw) = serde_json::from_str::<Value>(&text) else {
        return BackupSchedule::default();
    };
    if raw.get("items").and_then(|v| v.as_array()).is_some() {
        let mut sched = serde_json::from_value::<BackupSchedule>(raw).unwrap_or_default();
        sched.version = 2;
        sched.items = sched
            .items
            .into_iter()
            .filter(|i| !i.project.trim().is_empty())
            .map(|i| normalize_schedule_item(&i))
            .collect();
        return sched;
    }
    let legacy_enabled = raw.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let legacy_hours = raw
        .get("intervalHours")
        .and_then(|v| v.as_u64())
        .unwrap_or(24)
        .clamp(1, 720);
    let legacy_retention = raw
        .get("retention")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(10)
        .clamp(1, 100);
    BackupSchedule {
        version: 2,
        enabled: false,
        interval_hours: legacy_hours,
        retention: legacy_retention,
        last_run_at: raw
            .get("lastRunAt")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        needs_project_selection: legacy_enabled,
        legacy: if legacy_enabled { Some(raw) } else { None },
        items: Vec::new(),
    }
}

pub fn save_backup_schedule(file: &Path, schedule: &BackupSchedule) -> Result<BackupSchedule> {
    let mut clean = schedule.clone();
    clean.version = 2;
    clean.interval_hours = clean.interval_hours.clamp(1, 720);
    clean.retention = clean.retention.clamp(1, 100);
    clean.items = clean
        .items
        .into_iter()
        .filter(|i| !i.project.trim().is_empty())
        .map(|i| normalize_schedule_item(&i))
        .collect();
    clean.enabled = clean.items.iter().any(|i| i.enabled);
    write_json_atomic(file, &clean, false)?;
    Ok(clean)
}

pub fn update_backup_schedule(file: &Path, payload: &Value) -> Result<BackupSchedule> {
    let mut current = load_backup_schedule(file);
    if let Some(items_val) = payload.get("items").and_then(|v| v.as_array()) {
        let mut next_items = Vec::new();
        for entry in items_val {
            if let Ok(item) = serde_json::from_value::<BackupScheduleItem>(entry.clone()) {
                if !item.project.trim().is_empty() {
                    next_items.push(normalize_schedule_item(&item));
                }
            }
        }
        current.items = next_items;
        current.needs_project_selection = false;
        current.legacy = None;
        return save_backup_schedule(file, &current);
    }

    if let Some(project) = payload
        .get("project")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let existing = current.items.iter().find(|i| i.project == project).cloned();
        let next_item = BackupScheduleItem {
            id: existing
                .as_ref()
                .map(|i| i.id.clone())
                .unwrap_or_else(|| format!("sched_{}", project)),
            project: project.to_string(),
            enabled: payload
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            backup_type: payload
                .get("type")
                .or_else(|| payload.get("backupType"))
                .and_then(|v| v.as_str())
                .unwrap_or("full")
                .to_string(),
            interval_hours: payload
                .get("intervalHours")
                .and_then(|v| v.as_u64())
                .unwrap_or(24),
            retention: payload
                .get("retention")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(10),
            last_run_at: payload
                .get("lastRunAt")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| existing.as_ref().map(|i| i.last_run_at.clone()))
                .unwrap_or_default(),
            last_success_at: payload
                .get("lastSuccessAt")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| existing.as_ref().map(|i| i.last_success_at.clone()))
                .unwrap_or_default(),
            next_run_at: String::new(),
            last_error: String::new(),
            last_backup_id: payload
                .get("lastBackupId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| existing.as_ref().map(|i| i.last_backup_id.clone()))
                .unwrap_or_default(),
        };
        let normalized = normalize_schedule_item(&next_item);
        if let Some(pos) = current.items.iter().position(|i| i.project == project) {
            current.items[pos] = normalized;
        } else {
            current.items.push(normalized);
        }
        current.needs_project_selection = false;
        current.legacy = None;
        return save_backup_schedule(file, &current);
    }

    save_backup_schedule(file, &current)
}

#[derive(Default)]
pub struct BackupScheduler {
    in_flight: HashSet<String>,
}

impl BackupScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn due_items(&mut self, schedule: &BackupSchedule) -> Vec<BackupScheduleItem> {
        let now = Utc::now();
        let mut due = Vec::new();
        for item in &schedule.items {
            if !item.enabled || item.project.trim().is_empty() {
                continue;
            }
            if self.in_flight.contains(&item.project) {
                continue;
            }
            if !item.last_error.trim().is_empty() && !item.last_run_at.trim().is_empty() {
                if let Ok(last) = DateTime::parse_from_rfc3339(&item.last_run_at) {
                    if now - last.with_timezone(&Utc) < Duration::hours(1) {
                        continue;
                    }
                }
            }
            let is_due = if item.next_run_at.trim().is_empty() {
                true
            } else {
                DateTime::parse_from_rfc3339(&item.next_run_at)
                    .map(|dt| dt.with_timezone(&Utc) <= now)
                    .unwrap_or(true)
            };
            if is_due {
                self.in_flight.insert(item.project.clone());
                due.push(item.clone());
            }
        }
        due
    }

    pub fn mark_done(&mut self, project: &str) {
        self.in_flight.remove(project);
    }
}
