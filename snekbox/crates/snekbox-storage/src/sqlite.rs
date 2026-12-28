use crate::atomic::write_json_atomic;
use chrono::Utc;
use snekbox_core::{SnekBoxError, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrationSummary {
    pub activity_imported: usize,
    pub jobs_imported: usize,
    pub db_history_imported: usize,
    pub deploy_history_imported: usize,
    pub backup_schedules_imported: usize,
}

pub struct AppDatabase {
    conn: Connection,
}

impl AppDatabase {
    pub fn open(file: &Path) -> Result<Self> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(file)
            .map_err(|e| SnekBoxError::Storage(format!("Không mở được SQLite: {}", e)))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                    version INTEGER PRIMARY KEY,
                    applied_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS activity_logs (
                    id TEXT PRIMARY KEY,
                    at TEXT NOT NULL,
                    category TEXT NOT NULL,
                    action TEXT NOT NULL,
                    target TEXT NOT NULL,
                    status TEXT NOT NULL,
                    detail TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS jobs (
                    id TEXT PRIMARY KEY,
                    type TEXT NOT NULL,
                    label TEXT NOT NULL,
                    project TEXT NOT NULL,
                    status TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS database_history (
                    id TEXT PRIMARY KEY,
                    at TEXT NOT NULL,
                    payload_json TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS terminal_history (
                    id TEXT PRIMARY KEY,
                    at TEXT NOT NULL,
                    command TEXT NOT NULL,
                    project TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS backup_schedules (
                    id TEXT PRIMARY KEY,
                    payload_json TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS deploy_history (
                    id TEXT PRIMARY KEY,
                    at TEXT NOT NULL,
                    payload_json TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS deploy_sessions (
                    id TEXT PRIMARY KEY,
                    updated_at TEXT NOT NULL,
                    payload_json TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS projects_index (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    path TEXT NOT NULL,
                    php TEXT NOT NULL,
                    site_type TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );",
            )
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;

        self.conn
            .execute(
                "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                params![SCHEMA_VERSION, Utc::now().to_rfc3339()],
            )
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64> {
        self.conn
            .query_row("SELECT COALESCE(MAX(version), 0) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .map_err(|e| SnekBoxError::Storage(e.to_string()))
    }

    pub fn import_v1_json_data(&mut self, v1_data_dir: &Path) -> Result<MigrationSummary> {
        let mut summary = MigrationSummary::default();
        let tx = self
            .conn
            .transaction()
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;

        if let Some(items) = read_json_array(&v1_data_dir.join("activity.json")) {
            for (idx, item) in items.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("v1_act_{}", idx));
                let changed = tx
                    .execute(
                        "INSERT OR IGNORE INTO activity_logs (id, at, category, action, target, status, detail)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            id,
                            str_field(item, "at"),
                            str_field(item, "category"),
                            str_field(item, "action"),
                            str_field(item, "target"),
                            str_field(item, "status"),
                            str_field(item, "detail"),
                        ],
                    )
                    .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
                summary.activity_imported += changed;
            }
        }

        if let Some(items) = read_json_array(&v1_data_dir.join("jobs.json")) {
            for (idx, item) in items.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("v1_job_{}", idx));
                let status_raw = str_field(item, "status");
                let status = if status_raw == "running" || status_raw == "queued" {
                    "interrupted"
                } else {
                    status_raw.as_str()
                };
                let changed = tx
                    .execute(
                        "INSERT OR IGNORE INTO jobs (id, type, label, project, status, payload_json, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![
                            id,
                            str_field(item, "type"),
                            str_field(item, "label"),
                            str_field(item, "project"),
                            status,
                            serde_json::to_string(item)?,
                            Utc::now().to_rfc3339(),
                        ],
                    )
                    .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
                summary.jobs_imported += changed;
            }
        }

        if let Some(items) = read_json_array(&v1_data_dir.join("db-history.json")) {
            for (idx, item) in items.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("v1_dbh_{}", idx));
                let changed = tx
                    .execute(
                        "INSERT OR IGNORE INTO database_history (id, at, payload_json) VALUES (?1, ?2, ?3)",
                        params![id, str_field(item, "at"), serde_json::to_string(item)?],
                    )
                    .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
                summary.db_history_imported += changed;
            }
        }

        if let Some(items) = read_json_array(&v1_data_dir.join("deploy-history.json")) {
            for (idx, item) in items.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("v1_deph_{}", idx));
                let changed = tx
                    .execute(
                        "INSERT OR IGNORE INTO deploy_history (id, at, payload_json) VALUES (?1, ?2, ?3)",
                        params![id, str_field(item, "at"), serde_json::to_string(item)?],
                    )
                    .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
                summary.deploy_history_imported += changed;
            }
        }

        let sched_file = v1_data_dir.join("backup-schedule.json");
        if sched_file.exists() {
            if let Ok(raw) = fs::read_to_string(&sched_file) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    let changed = tx
                        .execute(
                            "INSERT OR IGNORE INTO backup_schedules (id, payload_json, updated_at) VALUES (?1, ?2, ?3)",
                            params!["default", serde_json::to_string(&val)?, Utc::now().to_rfc3339()],
                        )
                        .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
                    summary.backup_schedules_imported += changed;
                }
            }
        }

        tx.commit()
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        Ok(summary)
    }

    pub fn export_to_v1_json(&self, out_dir: &Path) -> Result<()> {
        fs::create_dir_all(out_dir)?;

        let mut act_stmt = self
            .conn
            .prepare("SELECT id, at, category, action, target, status, detail FROM activity_logs ORDER BY at DESC")
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        let acts: Vec<Value> = act_stmt
            .query_map([], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "at": row.get::<_, String>(1)?,
                    "category": row.get::<_, String>(2)?,
                    "action": row.get::<_, String>(3)?,
                    "target": row.get::<_, String>(4)?,
                    "status": row.get::<_, String>(5)?,
                    "detail": row.get::<_, String>(6)?,
                }))
            })
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?
            .filter_map(|r| r.ok())
            .collect();
        write_json_atomic(&out_dir.join("activity.json"), &acts, false)?;

        let mut job_stmt = self
            .conn
            .prepare("SELECT payload_json FROM jobs ORDER BY updated_at DESC")
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        let jobs: Vec<Value> = job_stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?
            .filter_map(|r| r.ok())
            .filter_map(|s| serde_json::from_str::<Value>(&s).ok())
            .collect();
        write_json_atomic(&out_dir.join("jobs.json"), &jobs, false)?;

        let sched: Option<String> = self
            .conn
            .query_row(
                "SELECT payload_json FROM backup_schedules WHERE id = 'default'",
                [],
                |row| row.get(0),
            )
            .ok();
        if let Some(s) = sched {
            if let Ok(val) = serde_json::from_str::<Value>(&s) {
                write_json_atomic(&out_dir.join("backup-schedule.json"), &val, false)?;
            }
        }

        let mut db_hist_stmt = self
            .conn
            .prepare("SELECT payload_json FROM database_history ORDER BY at DESC")
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        let db_hist: Vec<Value> = db_hist_stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?
            .filter_map(|r| r.ok())
            .filter_map(|s| serde_json::from_str::<Value>(&s).ok())
            .collect();
        write_json_atomic(&out_dir.join("db-history.json"), &db_hist, false)?;

        let mut deploy_hist_stmt = self
            .conn
            .prepare("SELECT payload_json FROM deploy_history ORDER BY at DESC")
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        let deploy_hist: Vec<Value> = deploy_hist_stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?
            .filter_map(|r| r.ok())
            .filter_map(|s| serde_json::from_str::<Value>(&s).ok())
            .collect();
        write_json_atomic(&out_dir.join("deploy-history.json"), &deploy_hist, false)?;
        Ok(())
    }

    pub fn count_table(&self, table: &str) -> Result<i64> {
        let allowed = [
            "activity_logs",
            "jobs",
            "database_history",
            "deploy_history",
            "backup_schedules",
        ];
        if !allowed.contains(&table) {
            return Err(SnekBoxError::Validation("Tên bảng không hợp lệ.".into()));
        }
        let sql = format!("SELECT COUNT(*) FROM {}", table);
        self.conn
            .query_row(&sql, [], |row| row.get(0))
            .map_err(|e| SnekBoxError::Storage(e.to_string()))
    }
}

fn read_json_array(file: &Path) -> Option<Vec<Value>> {
    if !file.exists() {
        return None;
    }
    let raw = fs::read_to_string(file).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    val.as_array().cloned()
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_v1_json_idempotently_and_exports_back() {
        let tmp = tempfile::tempdir().unwrap();
        let v1 = tmp.path().join("v1");
        fs::create_dir_all(&v1).unwrap();
        fs::write(
            v1.join("activity.json"),
            r#"[{"id":"a1","at":"2026-01-01T00:00:00Z","category":"sys","action":"start","target":"apache","status":"ok","detail":""}]"#,
        )
        .unwrap();
        fs::write(
            v1.join("jobs.json"),
            r#"[{"id":"j1","type":"backup","label":"Backup","project":"shop","status":"running"}]"#,
        )
        .unwrap();
        fs::write(
            v1.join("backup-schedule.json"),
            r#"{"enabled":false,"time":"02:00"}"#,
        )
        .unwrap();
        fs::write(
            v1.join("db-history.json"),
            r#"[{"id":"dh1","at":"2026-01-01T00:00:00Z","action":"backup","target":"app"}]"#,
        )
        .unwrap();
        fs::write(
            v1.join("deploy-history.json"),
            r#"[{"id":"dp1","at":"2026-01-01T00:00:00Z","host":"example.com"}]"#,
        )
        .unwrap();

        let mut db = AppDatabase::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), 1);
        let first = db.import_v1_json_data(&v1).unwrap();
        assert_eq!(first.activity_imported, 1);
        assert_eq!(first.jobs_imported, 1);
        assert_eq!(first.backup_schedules_imported, 1);
        assert_eq!(first.db_history_imported, 1);
        assert_eq!(first.deploy_history_imported, 1);

        let second = db.import_v1_json_data(&v1).unwrap();
        assert_eq!(second.activity_imported, 0);
        assert_eq!(second.jobs_imported, 0);
        assert_eq!(second.backup_schedules_imported, 0);
        assert_eq!(second.db_history_imported, 0);
        assert_eq!(second.deploy_history_imported, 0);
        assert_eq!(db.count_table("activity_logs").unwrap(), 1);
        assert_eq!(db.count_table("database_history").unwrap(), 1);
        assert_eq!(db.count_table("deploy_history").unwrap(), 1);

        let exported = tmp.path().join("exported");
        db.export_to_v1_json(&exported).unwrap();
        assert!(exported.join("activity.json").exists());
        assert!(exported.join("jobs.json").exists());
        assert!(exported.join("backup-schedule.json").exists());
        assert!(exported.join("db-history.json").exists());
        assert!(exported.join("deploy-history.json").exists());
    }
}
