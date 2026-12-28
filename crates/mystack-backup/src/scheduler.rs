use chrono::{Local, Timelike};
use mystack_core::Result;
use mystack_storage::write_json_atomic;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSchedule {
    pub enabled: bool,
    pub time: String,
    pub projects: Vec<String>,
    pub retention: usize,
    pub backup_type: String,
    pub last_run_slot: String,
    #[serde(default)]
    pub last_run_at: String,
    #[serde(default)]
    pub last_status: String,
}

impl Default for BackupSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            time: "02:00".into(),
            projects: Vec::new(),
            retention: 10,
            backup_type: "full".into(),
            last_run_slot: String::new(),
            last_run_at: String::new(),
            last_status: String::new(),
        }
    }
}

pub fn load_backup_schedule(file: &Path) -> BackupSchedule {
    if !file.exists() {
        return BackupSchedule::default();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<BackupSchedule>(&s).ok())
        .unwrap_or_default()
}

pub fn save_backup_schedule(file: &Path, schedule: &BackupSchedule) -> Result<BackupSchedule> {
    let mut clean = schedule.clone();
    clean.retention = clean.retention.clamp(1, 100);
    if !matches!(clean.backup_type.as_str(), "full" | "source" | "database") {
        clean.backup_type = "full".into();
    }
    write_json_atomic(file, &clean, false)?;
    Ok(clean)
}

#[derive(Default)]
pub struct BackupScheduler {
    executed_slots: HashSet<String>,
}

impl BackupScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn due_projects(&mut self, schedule: &BackupSchedule) -> Vec<(String, String)> {
        if !schedule.enabled || schedule.projects.is_empty() {
            return Vec::new();
        }
        let mut parts = schedule.time.split(':');
        let target_h = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(2);
        let target_m = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let now = Local::now();
        if now.hour() < target_h || (now.hour() == target_h && now.minute() < target_m) {
            return Vec::new();
        }
        let slot_date = now.format("%Y-%m-%d").to_string();
        let mut due = Vec::new();
        for proj in &schedule.projects {
            let key = format!("{}::{}", slot_date, proj);
            if schedule.last_run_slot != slot_date && self.executed_slots.insert(key) {
                due.push((proj.clone(), slot_date.clone()));
            }
        }
        due
    }
}
