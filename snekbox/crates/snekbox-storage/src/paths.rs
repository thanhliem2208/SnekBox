use crate::atomic::{read_json_strict, write_json_atomic};
use snekbox_core::{SnekBoxError, Result, WorkspaceInfo};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    V1,
    V2,
    NewEmpty,
    HybridConflict,
}

impl LayoutMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            LayoutMode::V1 => "v1",
            LayoutMode::V2 => "v2",
            LayoutMode::NewEmpty => "new_empty",
            LayoutMode::HybridConflict => "hybrid_conflict",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRoots {
    pub core: String,
    pub bin: String,
    pub config: String,
    pub data: String,
    pub www: String,
    pub backups: String,
    pub storage: String,
    pub user: String,
}

impl Default for WorkspaceRoots {
    fn default() -> Self {
        Self {
            core: "core".into(),
            bin: "bin".into(),
            config: "config".into(),
            data: "data".into(),
            www: "www".into(),
            backups: "backups".into(),
            storage: "storage".into(),
            user: "user".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceMarker {
    pub layout_version: u32,
    pub workspace_id: String,
    pub portable: bool,
    pub paths: WorkspaceRoots,
}

impl WorkspaceMarker {
    pub fn new_v2() -> Self {
        Self {
            layout_version: 2,
            workspace_id: Uuid::new_v4().to_string(),
            portable: true,
            paths: WorkspaceRoots::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct WorkspacePaths {
    pub root: PathBuf,
    pub bundled_root: PathBuf,
    pub layout: LayoutMode,
    pub marker: Option<WorkspaceMarker>,
    pub core: PathBuf,
    pub bin: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub www: PathBuf,
    pub backups: PathBuf,
    pub storage: PathBuf,
    pub user: PathBuf,
    pub services_bundled: PathBuf,
    pub services_custom: PathBuf,
    pub templates: PathBuf,
    pub runtime: PathBuf,
    pub logs: PathBuf,
    pub tmp: PathBuf,
    pub downloads: PathBuf,
    pub reports: PathBuf,
    pub sql_samples: PathBuf,
    pub sql_exports: PathBuf,
    pub ssl: PathBuf,
}

fn validate_relative_segment(label: &str, value: &str) -> Result<PathBuf> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(SnekBoxError::Validation(format!(
            "Đường dẫn {} trong snekbox.json không được rỗng.",
            label
        )));
    }
    let p = Path::new(trimmed);
    for comp in p.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SnekBoxError::Security(format!(
                "Đường dẫn {} không được chứa '..' ({}).",
                label, trimmed
            )));
        }
    }
    Ok(p.to_path_buf())
}

fn normalize_for_overlap(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    let s = out.to_string_lossy().to_ascii_lowercase();
    PathBuf::from(s.trim_end_matches(['\\', '/']).to_string())
}

fn resolve_root_entry(base: &Path, label: &str, value: &str) -> Result<PathBuf> {
    let p = validate_relative_segment(label, value)?;
    if p.is_absolute() {
        if label == "core" {
            return Err(SnekBoxError::Security(
                "Thư mục core/ phải nằm cố định cạnh SnekBox.exe.".into(),
            ));
        }
        Ok(p)
    } else {
        Ok(base.join(p))
    }
}

pub fn validate_non_overlapping_roots(roots: &[(&str, PathBuf)]) -> Result<()> {
    let normalized: Vec<(&str, PathBuf)> = roots
        .iter()
        .map(|(k, p)| (*k, normalize_for_overlap(p)))
        .collect();
    for i in 0..normalized.len() {
        for j in (i + 1)..normalized.len() {
            let (name_a, ref path_a) = normalized[i];
            let (name_b, ref path_b) = normalized[j];
            if path_a == path_b {
                return Err(SnekBoxError::Conflict(format!(
                    "Hai thư mục gốc '{}' và '{}' bị trùng nhau.",
                    name_a, name_b
                )));
            }
            if path_a.starts_with(path_b) || path_b.starts_with(path_a) {
                return Err(SnekBoxError::Conflict(format!(
                    "Hai thư mục gốc '{}' và '{}' bị lồng nhau.",
                    name_a, name_b
                )));
            }
        }
    }
    Ok(())
}

fn is_stray_v2_runtime_only(root: &Path) -> bool {
    if !root.join("storage").is_dir() {
        return false;
    }
    if root.join("data").join("settings.json").exists()
        || root.join("data").join("sites.json").exists()
        || root.join("services.d").exists()
        || root.join("logs").exists()
    {
        return false;
    }
    let runtime = root.join("runtime");
    let Ok(rt_meta) = fs::symlink_metadata(&runtime) else {
        return false;
    };
    if rt_meta.file_type().is_symlink() || !rt_meta.is_dir() {
        return false;
    }
    let Ok(entries) = fs::read_dir(&runtime) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            return false;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return false;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if !matches!(dir_name.as_str(), "apache" | "mysql" | "mariadb") {
            return false;
        }
        let Ok(sub_entries) = fs::read_dir(entry.path()) else {
            return false;
        };
        for sub in sub_entries {
            let Ok(sub) = sub else {
                return false;
            };
            let Ok(sub_meta) = fs::symlink_metadata(sub.path()) else {
                return false;
            };
            if sub_meta.file_type().is_symlink() || !sub_meta.is_file() {
                return false;
            }
            let file_name = sub.file_name().to_string_lossy().into_owned();
            let allowed = matches!(
                (dir_name.as_str(), file_name.as_str()),
                ("apache", "httpd.conf") | ("mysql", "my.ini") | ("mariadb", "my.ini")
            );
            if !allowed {
                return false;
            }
        }
    }
    true
}

pub fn detect_layout(root: &Path) -> LayoutMode {
    let marker_exists = root.join("snekbox.json").exists() || root.join("mystack.json").exists();
    let has_v1_runtime = root.join("runtime").exists() && !(marker_exists && is_stray_v2_runtime_only(root));
    let v1_traces = root.join("data").join("settings.json").exists()
        || root.join("data").join("sites.json").exists()
        || has_v1_runtime
        || root.join("services.d").exists()
        || root.join("logs").exists();
    if marker_exists && v1_traces {
        return LayoutMode::HybridConflict;
    }
    if marker_exists {
        return LayoutMode::V2;
    }
    if v1_traces {
        return LayoutMode::V1;
    }
    LayoutMode::NewEmpty
}

impl WorkspacePaths {
    pub fn open(root: PathBuf, bundled_root: PathBuf) -> Result<Self> {
        let layout = detect_layout(&root);
        let current_marker = root.join("snekbox.json");
        let legacy_marker = root.join("mystack.json");
        if current_marker.exists() && legacy_marker.exists() {
            let current: serde_json::Value = read_json_strict(&current_marker)?;
            let legacy: serde_json::Value = read_json_strict(&legacy_marker)?;
            if current != legacy {
                return Err(SnekBoxError::Conflict(
                    "Hai tệp nhận diện workspace cũ và mới khác nhau. Giữ nguyên dữ liệu và kiểm tra trước khi mở.".into(),
                ));
            }
        }
        let marker_path = if current_marker.exists() { current_marker } else { legacy_marker };
        let marker: Option<WorkspaceMarker> = if marker_path.exists() {
            let m: WorkspaceMarker = read_json_strict(&marker_path)?;
            if m.layout_version > 2 {
                return Err(SnekBoxError::Conflict(format!(
                    "Phiên bản workspace ({}) mới hơn ứng dụng hỗ trợ (2). Khóa ghi để bảo vệ dữ liệu.",
                    m.layout_version
                )));
            }
            Some(m)
        } else {
            None
        };

        let roots_cfg = marker
            .as_ref()
            .map(|m| m.paths.clone())
            .unwrap_or_default();

        let (core, bin, config, data, www, backups, storage, user) = if layout == LayoutMode::V1 {
            (
                bundled_root.clone(),
                root.join("bin"),
                root.join("data"),
                root.join("data"),
                root.join("www"),
                root.join("data").join("backups"),
                root.join("runtime"),
                root.join("data"),
            )
        } else {
            let core = resolve_root_entry(&root, "core", &roots_cfg.core)?;
            let bin = resolve_root_entry(&root, "bin", &roots_cfg.bin)?;
            let config = resolve_root_entry(&root, "config", &roots_cfg.config)?;
            let data = resolve_root_entry(&root, "data", &roots_cfg.data)?;
            let www = resolve_root_entry(&root, "www", &roots_cfg.www)?;
            let backups = resolve_root_entry(&root, "backups", &roots_cfg.backups)?;
            let storage = resolve_root_entry(&root, "storage", &roots_cfg.storage)?;
            let user = resolve_root_entry(&root, "user", &roots_cfg.user)?;
            validate_non_overlapping_roots(&[
                ("core", core.clone()),
                ("bin", bin.clone()),
                ("config", config.clone()),
                ("data", data.clone()),
                ("www", www.clone()),
                ("backups", backups.clone()),
                ("storage", storage.clone()),
                ("user", user.clone()),
            ])?;
            (core, bin, config, data, www, backups, storage, user)
        };

        if data.join("app/snekbox.db").exists() && data.join("app/mystack.db").exists() {
            return Err(SnekBoxError::Conflict(
                "Có cả database ứng dụng cũ và mới. Giữ nguyên hai tệp để đối chiếu trước khi mở workspace.".into(),
            ));
        }

        let services_bundled = if bundled_root.join("resources").join("services").exists() {
            bundled_root.join("resources").join("services")
        } else {
            bundled_root.join("services")
        };
        let templates = if bundled_root.join("resources").join("templates").exists() {
            bundled_root.join("resources").join("templates")
        } else {
            bundled_root.join("templates")
        };

        let (services_custom, runtime, logs, tmp, downloads, reports, sql_samples, sql_exports) =
            if layout == LayoutMode::V1 {
                (
                    root.join("services.d"),
                    root.join("runtime"),
                    root.join("logs"),
                    data.join("tmp"),
                    data.join("downloads"),
                    data.join("nasani-reports"),
                    data.join("sql_samples"),
                    data.join("sql_samples"),
                )
            } else {
                (
                    config.join("services"),
                    storage.join("runtime"),
                    storage.join("logs"),
                    storage.join("tmp"),
                    storage.join("downloads"),
                    storage.join("reports"),
                    user.join("sql"),
                    user.join("exports"),
                )
            };

        let ssl = data.join("ssl");

        Ok(Self {
            root,
            bundled_root,
            layout,
            marker,
            core,
            bin,
            config,
            data,
            www,
            backups,
            storage,
            user,
            services_bundled,
            services_custom,
            templates,
            runtime,
            logs,
            tmp,
            downloads,
            reports,
            sql_samples,
            sql_exports,
            ssl,
        })
    }

    pub fn init_v2_workspace(root: PathBuf, bundled_root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        let marker_path = root.join("snekbox.json");
        if !marker_path.exists() && !root.join("mystack.json").exists() {
            let detected = detect_layout(&root);
            if detected == LayoutMode::V1 {
                return Self::open(root, bundled_root);
            }
            let marker = WorkspaceMarker::new_v2();
            write_json_atomic(&marker_path, &marker, false)?;
        }
        let paths = Self::open(root, bundled_root)?;
        if paths.layout == LayoutMode::V2 {
            paths.ensure_v2_dirs()?;
        }
        Ok(paths)
    }

    pub fn ensure_v2_dirs(&self) -> Result<()> {
        let dirs = [
            self.core.clone(),
            self.bin.clone(),
            self.config.join("app"),
            self.config.join("sites"),
            self.config.join("services"),
            self.config.join("profiles"),
            self.data.join("app"),
            self.data.join("app").join("migrations"),
            self.data.join("ssl"),
            self.data.join("secrets"),
            self.www.clone(),
            self.backups.join("projects"),
            self.backups.join("database"),
            self.backups.join("deploy"),
            self.backups.join("config"),
            self.backups.join("migrations"),
            self.storage.join("logs").join("app"),
            self.storage.join("logs").join("services"),
            self.storage.join("tmp").join("jobs"),
            self.storage.join("tmp").join("phpmyadmin"),
            self.storage.join("runtime").join("locks"),
            self.storage.join("runtime").join("apache"),
            self.storage.join("sessions"),
            self.storage.join("downloads"),
            self.storage.join("reports").join("nasani"),
            self.storage.join("reports").join("diagnostics"),
            self.storage.join("reports").join("migrations"),
            self.user.join("templates"),
            self.user.join("snippets"),
            self.user.join("sql"),
            self.user.join("scripts"),
            self.user.join("exports"),
        ];
        for dir in dirs {
            fs::create_dir_all(dir)?;
        }
        if is_stray_v2_runtime_only(&self.root) {
            let _ = fs::remove_dir_all(self.root.join("runtime"));
        }
        Ok(())
    }

    pub fn settings_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("settings.json")
        } else {
            self.config.join("app").join("settings.json")
        }
    }

    pub fn vip_cache_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("vip-license.json")
        } else {
            self.data.join("secrets").join("license").join("vip-license.json")
        }
    }

    pub fn sites_file(&self) -> PathBuf {
        self.data.join("sites.json")
    }

    pub fn sites_config_dir(&self) -> PathBuf {
        self.config.join("sites")
    }

    pub fn site_config_file(&self, id: &str) -> PathBuf {
        self.sites_config_dir().join(format!("{}.json", id))
    }

    pub fn db_root_dir(&self, engine: &str, instance: &str) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join(engine)
        } else {
            self.data.join(engine).join(instance)
        }
    }

    pub fn db_data_dir(&self, engine: &str, instance: &str) -> PathBuf {
        self.db_root_dir(engine, instance).join("data")
    }

    pub fn db_instance_meta(&self, engine: &str, instance: &str) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join(engine).join(".initialized")
        } else {
            self.data.join(engine).join(instance).join("instance.json")
        }
    }

    pub fn service_runtime_dir(&self, id: &str) -> PathBuf {
        self.runtime.join(id)
    }

    pub fn service_logs_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.logs.clone()
        } else {
            self.logs.join("services")
        }
    }

    pub fn service_log_file(&self, id: &str) -> PathBuf {
        self.service_logs_dir().join(format!("{}.log", id))
    }

    pub fn processes_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("processes.json")
        } else {
            self.runtime.join("processes.json")
        }
    }

    pub fn lock_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join(".snekbox.lock")
        } else {
            self.runtime.join("locks").join("workspace.lock")
        }
    }

    pub fn activity_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("activity.json")
        } else {
            self.data.join("app").join("activity.json")
        }
    }

    pub fn jobs_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("jobs.json")
        } else {
            self.data.join("app").join("jobs.json")
        }
    }

    pub fn sqlite_db_file(&self) -> PathBuf {
        let legacy = self.data.join("app").join("mystack.db");
        if legacy.exists() {
            legacy
        } else {
            self.data.join("app").join("snekbox.db")
        }
    }

    pub fn phpmyadmin_secret_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("phpmyadmin").join("secret")
        } else {
            self.data.join("secrets").join("phpmyadmin").join("secret")
        }
    }

    pub fn phpmyadmin_tmp_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("phpmyadmin").join("tmp")
        } else {
            self.tmp.join("phpmyadmin")
        }
    }

    pub fn php_sessions_dir(&self, php_id: &str) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.runtime.join("php-sessions")
        } else {
            self.storage.join("sessions").join("php").join(php_id)
        }
    }

    pub fn php_tmp_dir(&self, php_id: &str) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.runtime.join("php-tmp")
        } else {
            self.tmp.join("php").join(php_id).join("uploads")
        }
    }

    pub fn presets_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("scaffold-presets.json")
        } else {
            self.config.join("app").join("scaffold-presets.json")
        }
    }

    pub fn workspace_prefs_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("workspace-prefs.json")
        } else {
            self.config.join("app").join("workspace-prefs.json")
        }
    }

    pub fn terminal_commands_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("terminal-commands.json")
        } else {
            self.config.join("app").join("terminal-commands.json")
        }
    }

    pub fn db_history_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("db-history.json")
        } else {
            self.data.join("app").join("db-history.json")
        }
    }

    pub fn backup_registry_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.backups.join("registry.json")
        } else {
            self.backups.join("projects").join("registry.json")
        }
    }

    pub fn backup_projects_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.backups.clone()
        } else {
            self.backups.join("projects")
        }
    }

    pub fn backup_database_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.backups.clone()
        } else {
            self.backups.join("database")
        }
    }

    pub fn backup_schedule_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("backup-schedule.json")
        } else {
            self.data.join("app").join("backup-schedule.json")
        }
    }

    pub fn nasani_reports_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("nasani-reports")
        } else {
            self.storage.join("reports").join("nasani")
        }
    }

    pub fn deploy_profiles_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("deploy-profiles.json")
        } else {
            self.config.join("profiles").join("deploy-profiles.json")
        }
    }

    pub fn deploy_history_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("deploy-history.json")
        } else {
            self.data.join("app").join("deploy-history.json")
        }
    }

    pub fn deploy_backups_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("deploy-backups")
        } else {
            self.backups.join("deploy")
        }
    }

    pub fn deploy_baselines_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("deploy-baselines")
        } else {
            self.data.join("app").join("deploy").join("baselines")
        }
    }

    pub fn deploy_manifests_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("deploy-manifests")
        } else {
            self.data.join("app").join("deploy").join("manifests")
        }
    }

    pub fn deploy_sessions_dir(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("deploy-sessions")
        } else {
            self.data.join("app").join("deploy").join("sessions")
        }
    }

    pub fn ai_config_file(&self) -> PathBuf {
        if self.layout == LayoutMode::V1 {
            self.data.join("ai-config.json")
        } else {
            self.config.join("profiles").join("ai-config.json")
        }
    }

    pub fn job_tmp_dir(&self, job_id: &str) -> PathBuf {
        self.tmp.join("jobs").join(job_id)
    }

    pub fn open_path_target(&self, key: &str) -> Result<PathBuf> {
        let target = match key {
            "root" => self.root.clone(),
            "core" => self.core.clone(),
            "bin" => self.bin.clone(),
            "data" => self.data.clone(),
            "storage" => self.storage.clone(),
            "ssl" => self.ssl.clone(),
            "logs" => self.logs.clone(),
            "www" => self.www.clone(),
            "downloads" => self.downloads.clone(),
            "backups" => self.backups.clone(),
            "sqlSamples" => self.sql_samples.clone(),
            "database" => self.data.clone(),
            "tmp" => self.tmp.clone(),
            "config" => self.config.clone(),
            "reports" => self.reports.clone(),
            "sqlExports" => self.sql_exports.clone(),
            "user" => self.user.clone(),
            _ => {
                return Err(SnekBoxError::Validation(format!(
                    "Khóa đường dẫn không hợp lệ: {}",
                    key
                )));
            }
        };
        Ok(target)
    }

    pub fn is_writable(&self) -> bool {
        let probe = self.root.join(format!(".snekbox-write-probe-{}", std::process::id()));
        if fs::write(&probe, b"ok").is_ok() {
            let _ = fs::remove_file(&probe);
            true
        } else {
            false
        }
    }

    pub fn workspace_info(&self) -> WorkspaceInfo {
        let warning = match self.layout {
            LayoutMode::V1 => Some("Phát hiện dữ liệu v1 (Electron). Đang ở chế độ tương thích đọc.".into()),
            LayoutMode::HybridConflict => Some("Phát hiện cả dấu vết v1 và snekbox.json v2. Khóa ghi để bảo vệ dữ liệu.".into()),
            _ => None,
        };
        WorkspaceInfo {
            root: self.root.display().to_string(),
            layout: self.layout.as_str().to_string(),
            layout_version: self.marker.as_ref().map(|m| m.layout_version).unwrap_or(1),
            workspace_id: self
                .marker
                .as_ref()
                .map(|m| m.workspace_id.clone())
                .unwrap_or_default(),
            writable: self.is_writable() && self.layout != LayoutMode::HybridConflict,
            portable: self.marker.as_ref().map(|m| m.portable).unwrap_or(true),
            detected_v1: matches!(self.layout, LayoutMode::V1 | LayoutMode::HybridConflict),
            hybrid_conflict: self.layout == LayoutMode::HybridConflict,
            warning,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_overlapping_and_traversal_roots() {
        let res = validate_non_overlapping_roots(&[
            ("data", PathBuf::from("D:/SnekBox/data")),
            ("backups", PathBuf::from("D:/SnekBox/data/backups")),
        ]);
        assert!(res.is_err());

        let trav = validate_relative_segment("www", "../outside");
        assert!(trav.is_err());
    }

    #[test]
    fn opens_legacy_workspace_without_replacing_identity_or_database() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("legacy");
        let mut marker = WorkspaceMarker::new_v2();
        marker.paths.data = "custom-data".into();
        write_json_atomic(&root.join("mystack.json"), &marker, false).unwrap();
        fs::create_dir_all(root.join("custom-data/app")).unwrap();
        fs::write(root.join("custom-data/app/mystack.db"), b"existing database").unwrap();
        fs::write(root.join("custom-data/app/mystack.db-wal"), b"pending writes").unwrap();
        let paths = WorkspacePaths::init_v2_workspace(root.clone(), tmp.path().join("bundled")).unwrap();
        assert_eq!(paths.layout, LayoutMode::V2);
        assert_eq!(paths.marker.as_ref().unwrap().workspace_id, marker.workspace_id);
        assert_eq!(paths.sqlite_db_file(), root.join("custom-data/app/mystack.db"));
        assert_eq!(fs::read(root.join("custom-data/app/mystack.db-wal")).unwrap(), b"pending writes");
        assert!(!root.join("snekbox.json").exists());
        assert!(!root.join("custom-data/app/snekbox.db").exists());
    }

    #[test]
    fn rejects_conflicting_legacy_and_current_workspace_data() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = WorkspaceMarker::new_v2();
        write_json_atomic(&tmp.path().join("mystack.json"), &marker, false).unwrap();
        write_json_atomic(&tmp.path().join("snekbox.json"), &WorkspaceMarker::new_v2(), false).unwrap();
        assert!(WorkspacePaths::open(tmp.path().to_path_buf(), tmp.path().join("bundled")).is_err());
        write_json_atomic(&tmp.path().join("snekbox.json"), &marker, false).unwrap();
        assert!(WorkspacePaths::open(tmp.path().to_path_buf(), tmp.path().join("bundled")).is_ok());
        fs::create_dir_all(tmp.path().join("data/app")).unwrap();
        fs::write(tmp.path().join("data/app/mystack.db"), b"old").unwrap();
        fs::write(tmp.path().join("data/app/snekbox.db"), b"new").unwrap();
        assert!(WorkspacePaths::init_v2_workspace(tmp.path().to_path_buf(), tmp.path().join("bundled")).is_err());
        assert_eq!(fs::read(tmp.path().join("data/app/mystack.db")).unwrap(), b"old");
        assert_eq!(fs::read(tmp.path().join("data/app/snekbox.db")).unwrap(), b"new");
    }

    #[test]
    fn initializes_v2_workspace_with_eight_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let bundled = tmp.path().join("bundled");
        fs::create_dir_all(bundled.join("services")).unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), bundled).unwrap();
        assert_eq!(ws.layout, LayoutMode::V2);
        assert!(ws.root.join("snekbox.json").exists());
        for d in [&ws.core, &ws.bin, &ws.config, &ws.data, &ws.www, &ws.backups, &ws.storage, &ws.user] {
            assert!(d.exists(), "missing {:?}", d);
        }
    }

    #[test]
    fn detects_v1_without_mutating_source() {
        let tmp = tempfile::tempdir().unwrap();
        let v1 = tmp.path().join("v1");
        fs::create_dir_all(v1.join("data")).unwrap();
        fs::write(v1.join("data/settings.json"), "{}").unwrap();
        let bundled = tmp.path().join("bundled");
        let ws = WorkspacePaths::open(v1.clone(), bundled).unwrap();
        assert_eq!(ws.layout, LayoutMode::V1);
        assert!(!v1.join("snekbox.json").exists());
    }

    #[test]
    fn recovers_from_stray_v2_runtime_configs_without_hybrid_conflict() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ws");
        let bundled = tmp.path().join("bundled");
        WorkspacePaths::init_v2_workspace(root.clone(), bundled.clone()).unwrap();

        fs::create_dir_all(root.join("runtime/mysql")).unwrap();
        fs::create_dir_all(root.join("runtime/apache")).unwrap();
        fs::write(root.join("runtime/mysql/my.ini"), "[mysqld]\n").unwrap();
        fs::write(root.join("runtime/apache/httpd.conf"), "Listen 80\n").unwrap();
        assert_eq!(detect_layout(&root), LayoutMode::V2);

        WorkspacePaths::init_v2_workspace(root.clone(), bundled.clone()).unwrap();
        assert!(!root.join("runtime").exists());

        fs::create_dir_all(root.join("runtime/apache")).unwrap();
        fs::write(root.join("runtime/apache/vhosts.conf"), "").unwrap();
        assert_eq!(detect_layout(&root), LayoutMode::HybridConflict);
        assert!(root.join("runtime/apache/vhosts.conf").exists());

        fs::remove_dir_all(root.join("runtime")).unwrap();
        fs::create_dir_all(root.join("runtime/mysql")).unwrap();
        fs::write(root.join("runtime/mysql/my.ini"), "[mysqld]\n").unwrap();
        fs::write(root.join("data/settings.json"), "{}").unwrap();
        assert_eq!(detect_layout(&root), LayoutMode::HybridConflict);
        assert!(root.join("runtime/mysql/my.ini").exists());
    }
}
