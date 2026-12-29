use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Error,
    Missing,
    External,
}

impl ServiceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ServiceState::Stopped => "stopped",
            ServiceState::Starting => "starting",
            ServiceState::Running => "running",
            ServiceState::Stopping => "stopping",
            ServiceState::Error => "error",
            ServiceState::Missing => "missing",
            ServiceState::External => "external",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExeSpec {
    Single(String),
    Multiple(Vec<String>),
}

impl ExeSpec {
    pub fn candidates(&self) -> Vec<&str> {
        match self {
            ExeSpec::Single(s) => vec![s.as_str()],
            ExeSpec::Multiple(v) => v.iter().map(|s| s.as_str()).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PortValue {
    Number(u16),
    Template(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TemplateEntry {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub once: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEntry {
    pub url: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PostInstallSpec {
    #[serde(default)]
    pub templates: Vec<TemplateEntry>,
    #[serde(default)]
    pub downloads: Vec<DownloadEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CommandSpec {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub exe: Option<ExeSpec>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub system: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceManifest {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "type", default)]
    pub service_type: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub install_dir: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub zip_root: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub exe: Option<ExeSpec>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    pub port: Option<PortValue>,
    #[serde(default)]
    pub additional_ports: Vec<PortValue>,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub templates: Vec<TemplateEntry>,
    #[serde(default)]
    pub init: Option<CommandSpec>,
    #[serde(default)]
    pub stop: Option<CommandSpec>,
    #[serde(default)]
    pub post_install: Option<PostInstallSpec>,
    #[serde(default)]
    pub start_timeout: Option<u64>,
    #[serde(default)]
    pub stop_timeout: Option<u64>,
    #[serde(default)]
    pub settle_ms: Option<u64>,
    #[serde(default)]
    pub command_timeout: Option<u64>,
    #[serde(default)]
    pub order: Option<i64>,
    #[serde(default)]
    pub system: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ServiceManifest {
    pub fn effective_type(&self) -> &str {
        self.service_type.as_deref().unwrap_or("service")
    }

    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }

    pub fn is_runnable_service(&self) -> bool {
        self.effective_type() == "service"
    }

    pub fn is_php(&self) -> bool {
        self.kind.as_deref() == Some("php")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<PortValue>,
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub service_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub format: String,
    pub download_url: String,
    pub state: ServiceState,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryError {
    pub file: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SiteRecord {
    pub name: String,
    pub host: String,
    pub directory: String,
    pub docroot: String,
    #[serde(rename = "type")]
    pub site_type: String,
    pub php: String,
    pub php_override: String,
    pub docroot_override: String,
    pub path_override: String,
    pub https: bool,
    pub enabled: bool,
    pub tag: String,
    pub color: String,
    pub note: String,
    pub archived: bool,
    pub last_opened_at: String,
    pub deploy_profile_id: String,
    pub detected_db: String,
    pub db_name: String,
    pub has_env: bool,
    pub app_url: String,
    pub group: String,
    pub admin_path: String,
    pub has_git: bool,
    #[serde(default)]
    pub php_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusEntry {
    pub host: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthCheckItem {
    pub id: String,
    pub title: String,
    pub ok: bool,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    pub checked_at: String,
    pub results: Vec<HealthCheckItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub root: String,
    pub layout: String,
    pub layout_version: u32,
    pub workspace_id: String,
    pub writable: bool,
    pub portable: bool,
    pub detected_v1: bool,
    pub hybrid_conflict: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateSnapshot {
    pub settings: serde_json::Value,
    pub vip_active: bool,
    pub vip_mode: String,
    pub busy: bool,
    pub health: Option<HealthReport>,
    pub startup_notice: String,
    pub sites: Vec<SiteRecord>,
    pub hosts: Vec<HostStatusEntry>,
    pub site_error: String,
    pub hosts_error: String,
    pub apache_needs_restart: bool,
    pub mysql_versions: Vec<String>,
    pub services: Vec<ServiceSummary>,
    pub registry_errors: Vec<RegistryError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuMetrics {
    pub percent: u32,
    pub cores: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RamMetrics {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub percent: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskMetrics {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub percent: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMetrics {
    pub at: i64,
    pub cpu: CpuMetrics,
    pub ram: RamMetrics,
    pub disk: DiskMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStats {
    pub www_bytes: u64,
    pub database_bytes: u64,
    pub backups_bytes: u64,
    pub logs_bytes: u64,
    pub cache_bytes: u64,
    pub measured_at: String,
    #[serde(default)]
    pub estimated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceRuntimeMetrics {
    pub pid: Option<u32>,
    pub started_at: Option<i64>,
    pub uptime_sec: u64,
    pub crash_count: u32,
    pub ram_bytes: u64,
    pub cpu_sec: f64,
    #[serde(default)]
    pub cpu_percent: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortConflict {
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    pub id: String,
    pub at: String,
    pub category: String,
    pub action: String,
    pub target: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub percent: u32,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    pub id: String,
    #[serde(rename = "type")]
    pub job_type: String,
    pub label: String,
    #[serde(default)]
    pub project: String,
    pub status: String,
    #[serde(default)]
    pub cancellable: bool,
    #[serde(default)]
    pub requires_confirm_to_retry: bool,
    #[serde(default)]
    pub progress: JobProgress,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default)]
    pub dedupe_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_requested_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub logs: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    pub id: String,
    #[serde(rename = "type")]
    pub job_type: String,
    pub label: String,
    pub project: String,
    pub status: String,
    pub cancellable: bool,
    pub requires_confirm_to_retry: bool,
    pub progress: JobProgress,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub cancel_requested_at: Option<String>,
    pub error: Option<String>,
}

impl From<&JobRecord> for JobSummary {
    fn from(job: &JobRecord) -> Self {
        Self {
            id: job.id.clone(),
            job_type: job.job_type.clone(),
            label: job.label.clone(),
            project: job.project.clone(),
            status: job.status.clone(),
            cancellable: job.cancellable,
            requires_confirm_to_retry: job.requires_confirm_to_retry,
            progress: job.progress.clone(),
            started_at: job.started_at.clone(),
            finished_at: job.finished_at.clone(),
            cancel_requested_at: job.cancel_requested_at.clone(),
            error: job.error.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhpExtensionInfo {
    pub name: String,
    pub dll: String,
    pub enabled: bool,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhpExtensionsResponse {
    pub php_id: String,
    pub extensions: Vec<PhpExtensionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditableConfigData {
    pub key: String,
    pub path: String,
    pub content: String,
    pub has_backup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditableConfigSaved {
    pub path: String,
    pub saved_at: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgressEvent {
    pub id: String,
    pub stage: String,
    pub bytes: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum IpcResponse<T: Serialize> {
    Ok { ok: bool, data: T },
    Err { ok: bool, error: String },
}

impl<T: Serialize> IpcResponse<T> {
    pub fn ok(data: T) -> Self {
        IpcResponse::Ok { ok: true, data }
    }

    pub fn err(message: impl Into<String>) -> Self {
        IpcResponse::Err {
            ok: false,
            error: message.into(),
        }
    }

    pub fn from_result(res: crate::Result<T>) -> Self {
        match res {
            Ok(data) => Self::ok(data),
            Err(err) => Self::err(err.to_string()),
        }
    }
}
