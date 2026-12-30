pub mod desktop;
pub mod ipc;

use desktop::tray::setup_tray;
use desktop::window::{emit_window_visibility, handle_close_requested, show_main_window};
use snekbox_assistant::ExportedProfile;
use snekbox_backup::{load_backup_schedule, save_backup_schedule, BackupScheduler};
use snekbox_config::{
    get_vip_status, load_registry, load_settings, load_vip_cache, verify_online_vip_key,
    RegistryData, Settings, VipCache, VIP_ONLINE_VERIFY_URL,
};
use snekbox_core::{AppStateSnapshot, HealthReport, ServiceSummary, SiteRecord, SnekBoxError};
use snekbox_database::DatabaseClient;
use snekbox_projects::LaunchSession;
use snekbox_services::{
    cleanup_orphans, discover_mysql_versions, ensure_apache_deps, existing_certificates,
    hosts_status, is_service_installed, remember_processes, run_health, ServiceManager,
};
use snekbox_storage::{
    append_activity, apply_https, load_sites, performance, JobQueue, JobSpec, LayoutMode, WorkspaceLock,
    WorkspacePaths,
};
use snekbox_terminal::TerminalHub;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let run_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\"", exe.display());
            let out = std::process::Command::new("reg")
                .args(["add", run_key, "/v", "SnekBox", "/t", "REG_SZ", "/d", &value, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(|e| format!("Không thể đăng ký khởi động cùng Windows: {}", e))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    "Không thể đăng ký khởi động cùng Windows.".into()
                } else {
                    err
                });
            }
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", run_key, "/v", "SnekBox", "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Ok(())
    }
}

pub struct AppState {
    pub paths: WorkspacePaths,
    pub hosts_path: PathBuf,
    pub _lock: RwLock<Option<WorkspaceLock>>,
    pub settings: RwLock<Settings>,
    pub settings_write: Mutex<()>,
    pub window_visible: AtomicBool,
    pub vip_cache: RwLock<Option<VipCache>>,
    pub registry: RwLock<RegistryData>,
    pub manager: Arc<Mutex<ServiceManager>>,
    pub health: RwLock<Option<HealthReport>>,
    pub busy: AtomicBool,
    pub quitting: AtomicBool,
    pub startup_notice: RwLock<String>,
    pub job_queue: JobQueue,
    pub terminal_hub: TerminalHub,
    pub backup_scheduler: Arc<Mutex<BackupScheduler>>,
    pub pending_profile: RwLock<Option<ExportedProfile>>,
    pub deploy_writer: tokio::sync::Mutex<()>,
    pub active_deploy_cancel: RwLock<Option<(String, CancellationToken)>>,
    pub active_assistant_cancel: RwLock<Option<CancellationToken>>,
    pub nasani_batch_stop: AtomicBool,
    pub nasani_batch_status: RwLock<Option<serde_json::Value>>,
    pub launch_sessions: Arc<Mutex<HashMap<String, LaunchSession>>>,
    project_log_sites: std::sync::Mutex<Option<(u64, Instant, Arc<Vec<SiteRecord>>)>>,
    project_log_sites_revision: AtomicU64,
}

impl AppState {
    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    pub fn try_begin_busy(&self) -> Result<(), String> {
        if self.is_quitting() {
            return Err("Ứng dụng đang thoát.".into());
        }
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Đang xử lý thao tác trước. Vui lòng đợi.".into());
        }
        Ok(())
    }

    pub fn end_busy(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    pub fn track_active_processes(&self) {
        let pids = self
            .manager
            .try_lock()
            .map(|m| m.child_pids())
            .unwrap_or_default();
        if let Err(err) = remember_processes(&self.paths.processes_file(), &self.paths.bin, &pids) {
            if let Ok(mut n) = self.startup_notice.write() {
                *n = format!("Không ghi được danh sách tiến trình để phục hồi khi crash: {}", err);
            }
        }
    }

    pub fn build_snapshot(&self) -> AppStateSnapshot {
        let settings = self.settings.read().unwrap().clone();
        let vip_cache = self.vip_cache.read().unwrap().clone();
        let vip_status = get_vip_status(&settings, vip_cache.as_ref());
        let registry = self.registry.read().unwrap().clone();
        let health = self.health.read().unwrap().clone();
        let startup_notice = self.startup_notice.read().unwrap().clone();
        let busy = self.busy.load(Ordering::SeqCst);

        let mut site_data: Vec<SiteRecord> = Vec::new();
        let mut site_error = String::new();
        let mut apache_needs_restart = false;

        match load_sites(&self.paths, &settings) {
            Ok(loaded) => {
                let with_https = apply_https(loaded, &settings);
                let certs = existing_certificates(&self.paths, &with_https);
                let mgr_guard = self.manager.try_lock().ok();
                if let Some(ref mgr) = mgr_guard {
                    if mgr.state("apache") == snekbox_core::ServiceState::Running {
                        let by_id = registry.by_id_map();
                        let renderable: Vec<SiteRecord> = with_https
                            .iter()
                            .filter(|s| s.enabled)
                            .cloned()
                            .map(|mut s| {
                                if s.https && !certs.contains_key(&s.name) {
                                    s.https = false;
                                }
                                let php_dir = by_id
                                    .get(&s.php)
                                    .and_then(|m| m.install_dir.as_deref())
                                    .map(|d| self.paths.root.join(d))
                                    .unwrap_or_else(|| self.paths.bin.join("php").join(&s.php));
                                s.php_dir = php_dir.display().to_string().replace('\\', "/");
                                s
                            })
                            .collect();
                        let default_php_dir = by_id
                            .get(&settings.php_runtime)
                            .and_then(|m| m.install_dir.as_deref())
                            .map(|d| self.paths.root.join(d))
                            .unwrap_or_else(|| self.paths.bin.join("php").join(&settings.php_runtime));
                        let mut all_sites = vec![SiteRecord {
                            name: "localhost".into(),
                            host: "localhost".into(),
                            docroot: self.paths.www.display().to_string(),
                            php: settings.php_runtime.clone(),
                            php_dir: default_php_dir.display().to_string().replace('\\', "/"),
                            enabled: true,
                            ..SiteRecord::default()
                        }];
                        all_sites.extend(renderable);
                        if let Ok(desired) = snekbox_services::render_vhosts(
                            &all_sites,
                            &settings,
                            &self.paths.bin,
                            &certs,
                        ) {
                            let desired_full = format!("{}\n", desired);
                            apache_needs_restart =
                                mgr.apache_config.as_deref() != Some(desired_full.as_str());
                        }
                    }
                }
                site_data = with_https;
            }
            Err(err) => {
                site_error = err.to_string();
            }
        }

        let (hosts, hosts_error) = match fs::read_to_string(&self.hosts_path) {
            Ok(content) => (hosts_status(&content, &site_data), String::new()),
            Err(err) => (Vec::new(), format!("Không đọc được file hosts: {}", err)),
        };

        let mgr_states: HashMap<String, snekbox_core::ServiceState> = self
            .manager
            .try_lock()
            .map(|m| m.states.clone())
            .unwrap_or_default();

        let services = registry
            .services
            .iter()
            .map(|s| ServiceSummary {
                port: s.port.clone(),
                id: s.id.clone(),
                name: s.display_name().to_string(),
                service_type: s.effective_type().to_string(),
                kind: s.kind.clone(),
                format: s.format.clone().unwrap_or_default(),
                download_url: s.download_url.clone().unwrap_or_default(),
                state: mgr_states
                    .get(&s.id)
                    .copied()
                    .unwrap_or(snekbox_core::ServiceState::Stopped),
                installed: is_service_installed(s, &settings, &self.paths.root),
            })
            .collect();

        AppStateSnapshot {
            settings: settings.to_json().unwrap_or(serde_json::Value::Null),
            vip_active: vip_status.active,
            vip_mode: vip_status.mode,
            busy,
            health,
            startup_notice,
            sites: site_data,
            hosts,
            site_error,
            hosts_error,
            apache_needs_restart,
            mysql_versions: discover_mysql_versions(&self.paths.bin),
            services,
            registry_errors: registry.errors,
            workspace: Some(self.paths.workspace_info()),
        }
    }

    pub fn emit_status(&self, app: &AppHandle) -> AppStateSnapshot {
        self.project_log_sites_revision.fetch_add(1, Ordering::Relaxed);
        let snapshot = self.build_snapshot();
        let _ = app.emit("status", &snapshot);
        snapshot
    }

    pub fn project_log_sites(&self, refresh: bool) -> snekbox_core::Result<Arc<Vec<SiteRecord>>> {
        let mut cache = self.project_log_sites.lock().unwrap();
        let revision = self.project_log_sites_revision.load(Ordering::Relaxed);
        if let Some((saved_revision, at, sites)) = cache.as_ref() {
            if !refresh && *saved_revision == revision && at.elapsed() < Duration::from_secs(15) {
                return Ok(Arc::clone(sites));
            }
        }
        let settings = self.settings.read().unwrap().clone();
        let sites = Arc::new(load_sites(&self.paths, &settings)?);
        *cache = Some((revision, Instant::now(), Arc::clone(&sites)));
        Ok(sites)
    }

    pub fn refresh_health(&self) -> HealthReport {
        let settings = self.settings.read().unwrap().clone();
        let registry = self.registry.read().unwrap().clone();
        let states = self
            .manager
            .try_lock()
            .map(|m| m.states.clone())
            .unwrap_or_default();
        let report = run_health(
            &self.paths,
            &settings,
            &registry.services,
            &states,
            &self.hosts_path,
        );
        if let Ok(mut slot) = self.health.write() {
            *slot = Some(report.clone());
        }
        report
    }

    pub async fn shutdown_and_exit(&self, app: &AppHandle) {
        self.quitting.store(true, Ordering::SeqCst);
        self.terminal_hub.close_all();
        if let Some((_, tok)) = self.active_deploy_cancel.write().unwrap().take() {
            tok.cancel();
        }
        if let Some(tok) = self.active_assistant_cancel.write().unwrap().take() {
            tok.cancel();
        }
        let settings = self.settings.read().unwrap().clone();
        {
            let mut mgr = self.manager.lock().await;
            let _ = mgr.stop_all(&settings).await;
        }
        self.track_active_processes();
        if let Ok(mut guard) = self._lock.write() {
            *guard = None;
        }
        app.exit(0);
    }

    pub fn config_path_map(&self) -> HashMap<String, PathBuf> {
        let settings = self.settings.read().unwrap().clone();
        let registry = self.registry.read().unwrap().clone();
        let by_id = registry.by_id_map();
        let php_dir = by_id
            .get(&settings.php_runtime)
            .and_then(|m| m.install_dir.as_deref())
            .map(|d| self.paths.root.join(d))
            .unwrap_or_else(|| self.paths.bin.join("php").join(&settings.php_runtime));

        let mut map = HashMap::new();
        map.insert("php.ini".into(), php_dir.join("php.ini"));
        map.insert(
            "httpd.conf".into(),
            self.paths.service_runtime_dir("apache").join("httpd.conf"),
        );
        map.insert(
            "vhosts.conf".into(),
            self.paths.service_runtime_dir("apache").join("vhosts.conf"),
        );
        let db_id = if settings.database_server == "mysql" {
            "mysql"
        } else {
            "mariadb"
        };
        map.insert(
            "my.ini".into(),
            self.paths.service_runtime_dir(db_id).join("my.ini"),
        );
        map.insert("hosts".into(), self.hosts_path.clone());
        map
    }
}

fn resolve_workspace_root() -> PathBuf {
    for name in ["SNEKBOX_WORKSPACE", "MYSTACK_WORKSPACE"] {
        if let Ok(explicit) = std::env::var(name) {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let dir_str = dir.to_string_lossy().to_ascii_lowercase();
            if dir_str.contains("\\target\\debug")
                || dir_str.contains("\\target\\release")
                || dir_str.contains("/target/debug")
                || dir_str.contains("/target/release")
            {
                if let Some(workspace_root) = dir.parent().and_then(|p| p.parent()) {
                    return workspace_root.join(".dev-workspace");
                }
            }
            return dir.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn has_bundled_services(root: &Path) -> bool {
    root.join("resources").join("services").is_dir() || root.join("services").is_dir()
}

fn resolve_bundled_root_from(res_dir: Option<&Path>, exe_path: Option<&Path>) -> PathBuf {
    if let Some(res) = res_dir {
        if has_bundled_services(res) {
            return res.to_path_buf();
        }
        let legacy = res.join("_up_").join("_up_").join("_up_");
        if has_bundled_services(&legacy) {
            return legacy;
        }
    }
    if let Some(dir) = exe_path.and_then(|p| p.parent()) {
        if has_bundled_services(dir) {
            return dir.to_path_buf();
        }
        let legacy = dir.join("_up_").join("_up_").join("_up_");
        if has_bundled_services(&legacy) {
            return legacy;
        }
        let core = dir.join("core");
        if has_bundled_services(&core) {
            return core;
        }
        if let Some(candidate) = dir.parent().and_then(|p| p.parent()) {
            if has_bundled_services(candidate) {
                return candidate.to_path_buf();
            }
        }
    }
    PathBuf::from(".")
}

fn resolve_bundled_root(app: &AppHandle) -> PathBuf {
    let res_dir = app.path().resource_dir().ok();
    let exe_path = std::env::current_exe().ok();
    resolve_bundled_root_from(res_dir.as_deref(), exe_path.as_deref())
}

fn hosts_file_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        PathBuf::from(sys_root)
            .join("System32")
            .join("drivers")
            .join("etc")
            .join("hosts")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("/etc/hosts")
    }
}

pub fn run() {
    let benchmark_dir = std::env::var_os("SNEKBOX_BENCHMARK_DIR").filter(|path| !path.is_empty()).map(PathBuf::from);
    let builder = tauri::Builder::default();
    let builder = if benchmark_dir.is_some() {
        performance::enable();
        builder.append_invoke_initialization_script("window.__SNEKBOX_BENCHMARK__ = true;")
    } else {
        builder
    };
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            if let Some(directory) = benchmark_dir {
                ipc::telemetry::start_benchmark_report(directory);
            }
            let handle = app.handle().clone();
            let ws_root = resolve_workspace_root();
            let bundled_root = resolve_bundled_root(&handle);

            let paths = match WorkspacePaths::init_v2_workspace(ws_root.clone(), bundled_root.clone()) {
                Ok(p) => p,
                Err(_) => WorkspacePaths::open(ws_root, bundled_root)?,
            };

            let ws_id = paths
                .marker
                .as_ref()
                .map(|m| m.workspace_id.clone())
                .unwrap_or_else(|| "v1".into());

            let mut notice = String::new();
            let lock_guard = if paths.layout != LayoutMode::HybridConflict {
                match WorkspaceLock::acquire(&paths.lock_file(), &ws_id) {
                    Ok(g) => Some(g),
                    Err(e) => {
                        notice = e.to_string();
                        None
                    }
                }
            } else {
                notice = "Phát hiện cả dấu vết v1 và snekbox.json v2. Khóa ghi để bảo vệ dữ liệu.".into();
                None
            };

            if paths.layout != LayoutMode::HybridConflict {
                if let Err(err) = cleanup_orphans(&paths.processes_file(), &paths.bin) {
                    notice = format!("Không dọn được tiến trình cũ: {}", err);
                }
            }

            let job_queue = JobQueue::open(paths.jobs_file());
            let jq_handle = handle.clone();
            job_queue.set_update_callback(move |items| {
                let _ = jq_handle.emit("jobs-update", items);
            });

            let settings = load_settings(&paths.settings_file()).unwrap_or_else(|err| {
                notice = err.to_string();
                Settings::default()
            });
            let vip_cache = load_vip_cache(&paths.vip_cache_file());
            let registry = load_registry(
                &paths.services_bundled,
                &paths.services_custom,
                &paths.root,
                &paths.bin,
            );
            let manager = ServiceManager::new(paths.clone(), registry.by_id_map());
            let start_minimized = settings.start_minimized;

            let state = AppState {
                paths,
                hosts_path: hosts_file_path(),
                _lock: RwLock::new(lock_guard),
                settings: RwLock::new(settings),
                settings_write: Mutex::new(()),
                window_visible: AtomicBool::new(false),
                vip_cache: RwLock::new(vip_cache),
                registry: RwLock::new(registry),
                manager: Arc::new(Mutex::new(manager)),
                health: RwLock::new(None),
                busy: AtomicBool::new(false),
                quitting: AtomicBool::new(false),
                startup_notice: RwLock::new(notice),
                job_queue,
                terminal_hub: TerminalHub::new(),
                backup_scheduler: Arc::new(Mutex::new(BackupScheduler::new())),
                pending_profile: RwLock::new(None),
                deploy_writer: tokio::sync::Mutex::new(()),
                active_deploy_cancel: RwLock::new(None),
                active_assistant_cancel: RwLock::new(None),
                nasani_batch_stop: AtomicBool::new(false),
                nasani_batch_status: RwLock::new(None),
                launch_sessions: Arc::new(Mutex::new(HashMap::new())),
                project_log_sites: std::sync::Mutex::new(None),
                project_log_sites_revision: AtomicU64::new(0),
            };
            app.manage(state);

            setup_tray(&handle)?;

            if !start_minimized {
                show_main_window(&handle);
            }

            let bg_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let mut restart_attempts: HashMap<String, (u32, Instant)> = HashMap::new();
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let st = bg_handle.state::<AppState>();
                    if st.is_quitting() {
                        break;
                    }
                    let exited = {
                        let mut mgr = st.manager.lock().await;
                        mgr.poll_exited_children()
                    };
                    if !exited.is_empty() {
                        let (auto_restart, settings, db_server) = {
                            let s = st.settings.read().unwrap().clone();
                            (s.auto_restart_services, s.clone(), s.database_server)
                        };
                        let by_id = st.registry.read().unwrap().by_id_map();
                        for (id, code) in exited {
                            let crashed = code != Some(0);
                            if crashed {
                                let code_text = code
                                    .map(|c| c.to_string())
                                    .unwrap_or_else(|| "không rõ".into());
                                let _ = append_activity(
                                    &st.paths.activity_file(),
                                    "service",
                                    "Dịch vụ dừng bất thường",
                                    &format!("{} (mã {})", id, code_text),
                                    "error",
                                    "",
                                );
                                if auto_restart
                                    && !st.is_quitting()
                                    && !(matches!(id.as_str(), "mysql" | "mariadb") && id != db_server)
                                {
                                    let installed = by_id
                                        .get(&id)
                                        .map(|svc| {
                                            svc.is_runnable_service()
                                                && is_service_installed(svc, &settings, &st.paths.root)
                                        })
                                        .unwrap_or(false);
                                    if installed {
                                        let now = Instant::now();
                                        let entry = restart_attempts
                                            .entry(id.clone())
                                            .or_insert((0, now));
                                        if now.duration_since(entry.1) > Duration::from_secs(300) {
                                            *entry = (0, now);
                                        }
                                        if entry.0 < 3 {
                                            entry.0 += 1;
                                            let res = if id == "apache" {
                                                let registry = st.registry.read().unwrap().clone();
                                                ensure_apache_deps(&st.paths, &settings, &registry)
                                                    .map_err(|e| e.to_string())
                                            } else {
                                                Ok(())
                                            };
                                            let res = match res {
                                                Ok(()) => {
                                                    let mut mgr = st.manager.lock().await;
                                                    mgr.start(&id, &settings)
                                                        .await
                                                        .map_err(|e| e.to_string())
                                                }
                                                Err(e) => Err(e),
                                            };
                                            match res {
                                                Ok(_) => {
                                                    let _ = append_activity(
                                                        &st.paths.activity_file(),
                                                        "service",
                                                        "Tự khởi động lại dịch vụ",
                                                        &format!("{} (lần {}/3)", id, entry.0),
                                                        "ok",
                                                        "",
                                                    );
                                                }
                                                Err(e) => {
                                                    let _ = append_activity(
                                                        &st.paths.activity_file(),
                                                        "service",
                                                        "Lỗi tự khởi động lại dịch vụ",
                                                        &id,
                                                        "error",
                                                        &e,
                                                    );
                                                }
                                            }
                                        } else {
                                            let msg = format!(
                                                "Dịch vụ {} dừng bất thường quá 3 lần trong 5 phút, đã tạm ngưng tự khởi động lại.",
                                                id
                                            );
                                            let _ = append_activity(
                                                &st.paths.activity_file(),
                                                "service",
                                                "Ngưng tự khởi động lại",
                                                &id,
                                                "warn",
                                                &msg,
                                            );
                                            let mut notice = st.startup_notice.write().unwrap();
                                            if notice.is_empty() {
                                                *notice = msg;
                                            } else {
                                                notice.push_str(" · ");
                                                notice.push_str(&msg);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        st.track_active_processes();
                        st.emit_status(&bg_handle);
                    }
                }
            });

            let sched_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let mut first_tick = true;
                loop {
                    let wait = if first_tick {
                        first_tick = false;
                        Duration::from_secs(3)
                    } else {
                        Duration::from_secs(60)
                    };
                    tokio::time::sleep(wait).await;
                    let st = sched_handle.state::<AppState>();
                    if st.is_quitting() {
                        break;
                    }
                    let mut schedule = load_backup_schedule(&st.paths.backup_schedule_file());
                    let due = st.backup_scheduler.lock().await.due_items(&schedule);
                    if due.is_empty() {
                        continue;
                    }
                    let settings = st.settings.read().unwrap().clone();
                    let sites_list = load_sites(&st.paths, &settings).unwrap_or_default();
                    let db_client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
                    for item in due {
                        let proj = item.project.clone();
                        let now_iso = chrono::Utc::now().to_rfc3339();
                        if let Some(site) = sites_list.iter().find(|s| s.name == proj) {
                            let dedupe = format!("backup:{}", proj);
                            let (ctx, deduped) = st.job_queue.begin(JobSpec {
                                job_type: "backup".into(),
                                project: proj.clone(),
                                label: format!("Sao lưu tự động {}", proj),
                                dedupe_key: dedupe.clone(),
                                cancellable: true,
                            });
                            if deduped {
                                st.backup_scheduler.lock().await.mark_done(&proj);
                                continue;
                            }
                            let client_opt = if item.backup_type != "source" && !site.db_name.is_empty() {
                                db_client.clone()
                            } else {
                                None
                            };
                            let res = ipc::backup::run_backup_job(
                                sched_handle.clone(),
                                st.paths.clone(),
                                site.clone(),
                                client_opt,
                                item.backup_type.clone(),
                                "Lịch tự động".into(),
                                item.retention,
                                ctx.clone(),
                            ).await;
                            if let Some(pos) = schedule.items.iter().position(|i| i.project == proj) {
                                schedule.items[pos].last_run_at = now_iso.clone();
                                match &res {
                                    Ok(entry) => {
                                        st.job_queue.finish_ok(&ctx.job_id, &dedupe);
                                        schedule.items[pos].last_success_at = now_iso.clone();
                                        schedule.items[pos].last_error.clear();
                                        schedule.items[pos].last_backup_id = entry.id.clone();
                                        let hrs = schedule.items[pos].interval_hours as i64;
                                        schedule.items[pos].next_run_at =
                                            (chrono::Utc::now() + chrono::Duration::hours(hrs))
                                                .to_rfc3339();
                                    }
                                    Err(e) => {
                                        let msg = e.to_string();
                                        st.job_queue.finish_err(
                                            &ctx.job_id,
                                            &dedupe,
                                            &msg,
                                            ctx.is_cancelled(),
                                        );
                                        schedule.items[pos].last_error = msg;
                                    }
                                }
                            } else {
                                match &res {
                                    Ok(_) => st.job_queue.finish_ok(&ctx.job_id, &dedupe),
                                    Err(e) => st.job_queue.finish_err(
                                        &ctx.job_id,
                                        &dedupe,
                                        &e.to_string(),
                                        ctx.is_cancelled(),
                                    ),
                                }
                            }
                            schedule.last_run_at = now_iso;
                            let _ = save_backup_schedule(&st.paths.backup_schedule_file(), &schedule);
                            let _ = sched_handle.emit("backup-schedule-update", schedule.clone());
                        }
                        st.backup_scheduler.lock().await.mark_done(&proj);
                    }
                }
            });

            let init_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let st = init_handle.state::<AppState>();
                let _ = st.refresh_health();
                let (vip_key, vip_verify_url) = {
                    let s = st.settings.read().unwrap();
                    (s.vip_key.trim().to_string(), s.vip_verify_url.trim().to_string())
                };
                if !vip_key.is_empty() {
                    let verify_url = if vip_verify_url.is_empty() {
                        VIP_ONLINE_VERIFY_URL.to_string()
                    } else {
                        vip_verify_url
                    };
                    let cache_file = st.paths.vip_cache_file();
                    match verify_online_vip_key(&vip_key, &verify_url, Some(&cache_file)).await {
                        Ok(cache) => {
                            if let Ok(mut slot) = st.vip_cache.write() {
                                *slot = Some(cache);
                            }
                        }
                        Err(SnekBoxError::Validation(_)) => {
                            if let Ok(mut slot) = st.vip_cache.write() {
                                *slot = None;
                            }
                            let _ = fs::remove_file(&cache_file);
                        }
                        Err(_) => {}
                    }
                }
                let (autostart, db_server, is_hybrid) = {
                    let s = st.settings.read().unwrap();
                    (
                        s.autostart.clone(),
                        s.database_server.clone(),
                        st.paths.layout == LayoutMode::HybridConflict,
                    )
                };
                if !autostart.is_empty() && !is_hybrid {
                    let settings = st.settings.read().unwrap().clone();
                    let registry = st.registry.read().unwrap().clone();
                    let by_id = registry.by_id_map();
                    let mut started_any = false;
                    let mut failed_autostart: Vec<String> = Vec::new();
                    for id in autostart {
                        if matches!(id.as_str(), "mysql" | "mariadb") && id != db_server {
                            continue;
                        }
                        if let Some(svc) = by_id.get(&id) {
                            if svc.is_runnable_service()
                                && is_service_installed(svc, &settings, &st.paths.root)
                            {
                                let deps_res = if id == "apache" {
                                    ensure_apache_deps(&st.paths, &settings, &registry)
                                        .map_err(|e| e.to_string())
                                } else {
                                    Ok(())
                                };
                                let res = match deps_res {
                                    Ok(()) => {
                                        let mut mgr = st.manager.lock().await;
                                        mgr.start(&id, &settings).await.map_err(|e| e.to_string())
                                    }
                                    Err(e) => Err(e),
                                };
                                match res {
                                    Ok(_) => started_any = true,
                                    Err(err) => {
                                        let _ = append_activity(
                                            &st.paths.activity_file(),
                                            "service",
                                            "Lỗi tự khởi động",
                                            &id,
                                            "error",
                                            &err,
                                        );
                                        failed_autostart.push(format!("{} ({})", id, err));
                                    }
                                }
                            }
                        }
                    }
                    if started_any {
                        st.track_active_processes();
                    }
                    if !failed_autostart.is_empty() {
                        let msg = format!(
                            "Một số dịch vụ không tự khởi động được: {}",
                            failed_autostart.join("; ")
                        );
                        let mut notice = st.startup_notice.write().unwrap();
                        if notice.is_empty() {
                            *notice = msg;
                        } else {
                            notice.push_str(" · ");
                            notice.push_str(&msg);
                        }
                    }
                }
                st.emit_status(&init_handle);
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            handle_close_requested(window.app_handle(), event);
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Focused(_) | tauri::WindowEvent::Resized(_)) {
                emit_window_visibility(window.app_handle());
            }
        })
        .invoke_handler({
            let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
            ipc::state::state,
            ipc::state::window_visible,
            ipc::state::save_last_view,
            ipc::state::health,
            ipc::state::reload_registry,
            ipc::state::refresh_php_runtimes,
            ipc::state::set_settings,
            ipc::state::reset_module,
            ipc::state::quit,
            ipc::services::start,
            ipc::services::stop,
            ipc::services::restart,
            ipc::services::start_all,
            ipc::services::stop_all,
            ipc::services::logs,
            ipc::services::logs_since,
            ipc::services::clear_logs,
            ipc::services::install,
            ipc::sites::sites,
            ipc::sites::create_site,
            ipc::sites::set_site,
            ipc::sites::open_site_website,
            ipc::sites::remove_site,
            ipc::sites::clear_site_cache,
            ipc::sites::sync_hosts,
            ipc::sites::trust_ca,
            ipc::telemetry::telemetry_system,
            ipc::telemetry::telemetry_services,
            ipc::telemetry::telemetry_storage,
            ipc::telemetry::telemetry_ports,
            ipc::telemetry::activity_list,
            ipc::telemetry::activity_clear,
            ipc::telemetry::jobs_list,
            ipc::telemetry::jobs_logs,
            ipc::telemetry::jobs_cancel,
            ipc::telemetry::jobs_clear,
            ipc::system::php_extensions_list,
            ipc::system::php_extensions_set,
            ipc::system::config_read,
            ipc::system::config_write,
            ipc::system::node_versions,
            ipc::system::open_url,
            ipc::system::open_path,
            ipc::system::open_external_path,
            ipc::system::open_config,
            ipc::system::open_site,
            ipc::system::open_editor,
            ipc::system::open_terminal,
            ipc::system::pick_zip,
            ipc::system::pick_folder,
            ipc::system::pick_sql,
            ipc::system::export_diagnostics,
            ipc::storage::workspace_info,
            ipc::storage::storage_overview,
            ipc::storage::cleanup_preview,
            ipc::storage::cleanup_apply,
            ipc::storage::migration_inspect,
            ipc::storage::migration_plan,
            ipc::storage::migration_status,
            ipc::storage::migration_run,
            ipc::storage::migration_rollback_export,
            ipc::projects::scaffold_info,
            ipc::projects::scaffold_preview,
            ipc::projects::scaffold_env_template,
            ipc::projects::scaffold_create,
            ipc::projects::presets_list,
            ipc::projects::presets_save,
            ipc::projects::presets_remove,
            ipc::projects::project_detail,
            ipc::projects::project_env_read,
            ipc::projects::project_env_write,
            ipc::projects::project_clone,
            ipc::projects::project_rename,
            ipc::projects::project_composer,
            ipc::projects::project_mark_opened,
            ipc::projects::project_bulk_action,
            ipc::projects::project_php_env_inspect,
            ipc::projects::project_php_env_enable_ext,
            ipc::projects::project_workspace_prefs_get,
            ipc::projects::project_workspace_prefs_set,
            ipc::projects::project_workspace_start,
            ipc::projects::project_workspace_reset,
            ipc::projects::project_logs_snapshot,
            ipc::projects::project_logs_read,
            ipc::projects::project_logs_open_location,
            ipc::database::databases,
            ipc::database::databases_detailed,
            ipc::database::database_exists,
            ipc::database::create_database,
            ipc::database::recreate_database,
            ipc::database::drop_database,
            ipc::database::clone_database,
            ipc::database::export_database,
            ipc::database::query_database,
            ipc::database::compare_databases,
            ipc::database::replace_domain_preview,
            ipc::database::replace_domain_execute,
            ipc::database::backup_database,
            ipc::database::restore_database,
            ipc::database::restore_database_file,
            ipc::database::database_history,
            ipc::backup::backup_list,
            ipc::backup::backup_create,
            ipc::backup::backup_verify,
            ipc::backup::backup_test_restore,
            ipc::backup::backup_restore_preview,
            ipc::backup::backup_restore,
            ipc::backup::backup_delete,
            ipc::backup::backup_schedule_get,
            ipc::backup::backup_schedule_set,
            ipc::backup::backup_schedule_run_now,
            ipc::deploy::deploy_profiles_list,
            ipc::deploy::deploy_profiles_save,
            ipc::deploy::deploy_profiles_remove,
            ipc::deploy::deploy_meta,
            ipc::deploy::deploy_preview,
            ipc::deploy::deploy_precheck,
            ipc::deploy::deploy_compare,
            ipc::deploy::deploy_compare_live,
            ipc::deploy::deploy_inspect_conflicts,
            ipc::deploy::deploy_conflict_diff,
            ipc::deploy::deploy_history,
            ipc::deploy::deploy_backups_clear,
            ipc::deploy::deploy_rollback_preview,
            ipc::deploy::deploy_rollback,
            ipc::deploy::deploy_reconcile,
            ipc::deploy::deploy_verify_url,
            ipc::deploy::deploy_sessions,
            ipc::deploy::deploy_abort,
            ipc::deploy::deploy_test,
            ipc::deploy::deploy_check_remote_db,
            ipc::deploy::deploy_remote_list,
            ipc::deploy::deploy_remote_scan_domains,
            ipc::deploy::deploy_remote_mkdir,
            ipc::deploy::deploy_remote_mkfile,
            ipc::deploy::deploy_remote_delete,
            ipc::deploy::deploy_run,
            ipc::deploy::deploy_sync_db,
            ipc::nasani::nasani_inspect,
            ipc::nasani::nasani_clear_thumbs,
            ipc::nasani::nasani_switch_domain,
            ipc::nasani::nasani_configs_list,
            ipc::nasani::nasani_configs_read,
            ipc::nasani::nasani_configs_write,
            ipc::nasani::nasani_validate,
            ipc::nasani::nasani_batch_prepare,
            ipc::nasani::nasani_batch_start,
            ipc::nasani::nasani_batch_stop,
            ipc::nasani::nasani_batch_status,
            ipc::nasani::nasani_reports_list,
            ipc::nasani::nasani_reports_get,
            ipc::nasani::nasani_reports_compare,
            ipc::nasani::nasani_fix_preview,
            ipc::nasani::nasani_fix_preview_records,
            ipc::nasani::nasani_fix_apply,
            ipc::nasani::nasani_fix_apply_records,
            ipc::nasani::nasani_clean_uploads,
            ipc::nasani::nasani_export_report,
            ipc::nasani::nasani_seed_run,
            ipc::nasani::multilang_databases,
            ipc::nasani::multilang_scan,
            ipc::nasani::multilang_preview,
            ipc::nasani::multilang_execute,
            ipc::nasani::multilang_sync_config,
            ipc::devtools::term_create,
            ipc::devtools::term_write,
            ipc::devtools::term_close,
            ipc::devtools::term_commands_get,
            ipc::devtools::term_commands_save,
            ipc::devtools::git_status,
            ipc::devtools::git_diff,
            ipc::devtools::git_branches,
            ipc::devtools::git_checkout,
            ipc::devtools::git_commit,
            ipc::devtools::git_pull,
            ipc::devtools::git_push,
            ipc::devtools::git_log,
            ipc::devtools::git_clone,
            ipc::devtools::git_gitignore,
            ipc::devtools::assistant_config_get,
            ipc::devtools::assistant_config_set,
            ipc::devtools::assistant_config_test,
            ipc::devtools::assistant_chat,
            ipc::devtools::assistant_abort,
            ipc::devtools::export_profile,
            ipc::devtools::preview_profile,
            ipc::devtools::apply_profile,
            ipc::devtools::check_update,
            ipc::devtools::install_update,
            ipc::telemetry::benchmark_view_ready,
            ];
            move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
                let command = invoke.message.command();
                if !command.starts_with("benchmark_") {
                    performance::record(|metrics| *metrics.ipc_calls.entry(command.to_owned()).or_default() += 1);
                }
                handler(invoke)
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running SnekBox desktop application");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{}-{}", prefix, uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolves_installed_resources_layout() {
        let tmp = make_temp_dir("snekbox-installed-res");
        let app_dir = tmp.join("app");
        let services_dir = app_dir.join("resources").join("services");
        let ssl_tpl = app_dir.join("resources").join("templates").join("ssl");
        fs::create_dir_all(&services_dir).unwrap();
        fs::create_dir_all(&ssl_tpl).unwrap();
        fs::write(
            services_dir.join("php84.json"),
            r#"{"id":"php84","name":"PHP 8.4","type":"runtime","kind":"php"}"#,
        )
        .unwrap();
        fs::write(ssl_tpl.join("openssl.cnf.tpl"), "[req]\n").unwrap();

        let exe = app_dir.join("snekbox-desktop.exe");
        let bundled = resolve_bundled_root_from(Some(&app_dir), Some(&exe));
        assert_eq!(bundled, app_dir);

        let ws_root = tmp.join("ws");
        let paths = WorkspacePaths::open(ws_root, bundled).unwrap();
        assert_eq!(paths.services_bundled, services_dir);
        assert_eq!(paths.templates, app_dir.join("resources").join("templates"));

        let reg = load_registry(&paths.services_bundled, &paths.services_custom, &paths.root, &paths.bin);
        assert!(reg.errors.is_empty());
        assert!(reg.services.iter().any(|s| s.id == "php84"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolves_legacy_up_resources_layout() {
        let tmp = make_temp_dir("snekbox-legacy-res");
        let app_dir = tmp.join("app");
        let legacy_root = app_dir.join("_up_").join("_up_").join("_up_");
        let services_dir = legacy_root.join("resources").join("services");
        let templates_dir = legacy_root.join("resources").join("templates");
        fs::create_dir_all(&services_dir).unwrap();
        fs::create_dir_all(&templates_dir).unwrap();
        fs::write(
            services_dir.join("mariadb.json"),
            r#"{"id":"mariadb","name":"MariaDB","type":"service"}"#,
        )
        .unwrap();
        fs::write(templates_dir.join("my.ini.tpl"), "[mysqld]\n").unwrap();

        let exe = app_dir.join("snekbox-desktop.exe");
        let bundled = resolve_bundled_root_from(Some(&app_dir), Some(&exe));
        assert_eq!(bundled, legacy_root);

        let ws_root = tmp.join("ws");
        let paths = WorkspacePaths::open(ws_root, bundled).unwrap();
        assert_eq!(paths.services_bundled, services_dir);
        assert_eq!(paths.templates, templates_dir);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolves_dev_target_layout() {
        let tmp = make_temp_dir("snekbox-dev-res");
        let repo_dir = tmp.join("repo");
        let services_dir = repo_dir.join("resources").join("services");
        let target_debug = repo_dir.join("target").join("debug");
        fs::create_dir_all(&services_dir).unwrap();
        fs::create_dir_all(&target_debug).unwrap();
        fs::write(
            services_dir.join("mysql.json"),
            r#"{"id":"mysql","name":"MySQL","type":"service"}"#,
        )
        .unwrap();

        let exe = target_debug.join("snekbox-desktop.exe");
        let bundled = resolve_bundled_root_from(Some(&target_debug), Some(&exe));
        assert_eq!(bundled, repo_dir);

        let _ = fs::remove_dir_all(&tmp);
    }
}
