use crate::php_config::prepare_phpmyadmin;
use crate::ports::{is_port_listening, list_listening_ports, wait_for_port_free};
use crate::ssl::prepare_certificates;
use crate::vhosts::write_vhosts;
use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{
    render_template, CommandSpec, SnekBoxError, PortValue, Result, ServiceManifest,
    ServiceRuntimeMetrics, ServiceState, TemplateEntry,
};
use snekbox_storage::{apply_https, load_sites, ServiceLogger, WorkspacePaths};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone)]
pub struct ResolvedCommand {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
}

pub struct ManagedChild {
    pub child: Child,
    pub pid: u32,
}

pub struct ServiceManager {
    pub paths: WorkspacePaths,
    pub services: HashMap<String, ServiceManifest>,
    pub states: HashMap<String, ServiceState>,
    pub children: HashMap<String, ManagedChild>,
    pub loggers: HashMap<String, ServiceLogger>,
    pub started_at: HashMap<String, i64>,
    pub crash_counts: HashMap<String, u32>,
    pub apache_config: Option<String>,
}

pub fn replace_value(input: &str, vars: &Value) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\{\{\s*(\w+)\s*\}\}").unwrap());
    re.replace_all(input, |caps: &regex::Captures| {
        let key = &caps[1];
        match vars.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => String::new(),
        }
    })
    .into_owned()
}

pub fn resolve_command(
    service: &ServiceManifest,
    vars: &Value,
    root: &Path,
) -> Result<ResolvedCommand> {
    let env: HashMap<String, String> = service
        .env
        .iter()
        .map(|(k, v)| (k.clone(), replace_value(v, vars)))
        .collect();
    let cwd = service
        .cwd
        .as_deref()
        .map(|c| PathBuf::from(replace_value(c, vars)));

    if let Some(ref cmd_str) = service.command {
        let replaced = replace_value(cmd_str, vars);
        #[cfg(target_os = "windows")]
        let exe = PathBuf::from(std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()));
        #[cfg(not(target_os = "windows"))]
        let exe = PathBuf::from("/bin/sh");
        #[cfg(target_os = "windows")]
        let args = vec!["/d".into(), "/s".into(), "/c".into(), replaced];
        #[cfg(not(target_os = "windows"))]
        let args = vec!["-c".into(), replaced];
        return Ok(ResolvedCommand {
            exe,
            args,
            cwd: cwd.or_else(|| Some(root.to_path_buf())),
            env,
        });
    }

    let Some(ref exe_spec) = service.exe else {
        return Err(SnekBoxError::Service(format!(
            "Manifest {} thiếu khai báo exe.",
            service.id
        )));
    };
    let candidates = exe_spec.candidates();
    let chosen = candidates
        .iter()
        .map(|item| {
            let replaced = replace_value(item, vars);
            let p = PathBuf::from(&replaced);
            if !service.system && !p.is_absolute() {
                root.join(p)
            } else {
                p
            }
        })
        .find(|p| p.exists())
        .unwrap_or_else(|| {
            let replaced = replace_value(candidates[0], vars);
            let p = PathBuf::from(&replaced);
            if !service.system && !p.is_absolute() {
                root.join(p)
            } else {
                p
            }
        });

    let args = service.args.iter().map(|a| replace_value(a, vars)).collect();
    Ok(ResolvedCommand {
        exe: chosen,
        args,
        cwd,
        env,
    })
}

pub fn is_service_installed(service: &ServiceManifest, settings: &Settings, root: &Path) -> bool {
    if service.system || service.command.is_some() {
        return true;
    }
    let vars = json!({
        "apachePort": settings.apache_port,
        "apacheSslPort": settings.apache_ssl_port,
        "mysqlPort": settings.mysql_port,
        "mysqlVersion": settings.mysql_version,
        "phpRuntime": settings.php_runtime,
        "root": root.display().to_string(),
    });
    if service.exe.is_none() && service.format.as_deref() == Some("file") {
        if let Some(ref dir) = service.install_dir {
            let rendered = replace_value(dir, &vars);
            let p = PathBuf::from(&rendered);
            let resolved = if p.is_absolute() { p } else { root.join(p) };
            return resolved.exists();
        }
    }
    resolve_command(service, &vars, root)
        .map(|c| c.exe.exists())
        .unwrap_or(false)
}

fn resolve_template_dest(dest_rel: &str, vars: &Value, root: &Path) -> PathBuf {
    let dest = PathBuf::from(dest_rel);
    if dest.is_absolute() {
        return dest;
    }
    if let Some(rest) = dest_rel
        .strip_prefix("runtime/")
        .or_else(|| dest_rel.strip_prefix("runtime\\"))
    {
        if let Some(rt) = vars.get("runtime").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return PathBuf::from(rt).join(rest);
        }
    }
    if let Some(rest) = dest_rel
        .strip_prefix("www/")
        .or_else(|| dest_rel.strip_prefix("www\\"))
    {
        if let Some(www) = vars.get("www").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return PathBuf::from(www).join(rest);
        }
    }
    root.join(dest)
}

fn read_recent_service_error(
    log_file: &Path,
    offset: u64,
    fallback_error_log: Option<&Path>,
) -> String {
    let mut text = String::new();
    if let Ok(bytes) = fs::read(log_file) {
        let start = (offset as usize).min(bytes.len());
        let tail = String::from_utf8_lossy(&bytes[start..]);
        let lines: Vec<&str> = tail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !(line.starts_with("Started ") && line.contains("(PID ")))
            .collect();
        if !lines.is_empty() {
            let from = lines.len().saturating_sub(4);
            text = lines[from..].join(" | ");
        }
    }
    if text.is_empty() {
        if let Some(fb) = fallback_error_log {
            if let Ok(bytes) = fs::read(fb) {
                let tail = String::from_utf8_lossy(&bytes);
                let lines: Vec<&str> = tail
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect();
                if !lines.is_empty() {
                    let from = lines.len().saturating_sub(4);
                    text = lines[from..].join(" | ");
                }
            }
        }
    }
    if text.chars().count() > 500 {
        text.chars().take(500).collect()
    } else {
        text
    }
}

fn is_dir_empty_or_missing(path: &Path) -> Result<bool> {
    match fs::read_dir(path) {
        Ok(mut entries) => Ok(entries.next().transpose()?.is_none()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.into()),
    }
}

fn write_db_initialization_marker(paths: &WorkspacePaths, id: &str, settings: &Settings) -> Result<()> {
    let marker = paths.db_instance_meta(id, "default");
    if paths.layout == snekbox_storage::LayoutMode::V2 {
        snekbox_storage::write_json_atomic(&marker, &json!({
            "engine": id,
            "instance": "default",
            "initializedAt": Utc::now().to_rfc3339(),
            "port": settings.mysql_port
        }), false)
    } else {
        snekbox_storage::write_text_atomic(&marker, "", false)
    }
}

fn reconcile_db_datadir(
    paths: &WorkspacePaths,
    id: &str,
    settings: &Settings,
) -> Result<Option<String>> {
    if !matches!(id, "mysql" | "mariadb") {
        return Ok(None);
    }
    let marker = paths.db_instance_meta(id, "default");
    let data_dir = paths.db_data_dir(id, "default");
    let empty = is_dir_empty_or_missing(&data_dir)?;
    if paths.layout == snekbox_storage::LayoutMode::V2 {
        let legacy_dir = paths.data.join(id).join("data");
        if legacy_dir != data_dir
            && empty
            && legacy_dir.join("ibdata1").is_file()
            && legacy_dir.join("mysql").is_dir()
        {
            if data_dir.exists() {
                fs::remove_dir(&data_dir)?;
            }
            if let Some(parent) = data_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&legacy_dir, &data_dir)?;
            if !marker.try_exists()? {
                write_db_initialization_marker(paths, id, settings)?;
            }
            return Ok(Some(format!(
                "Đã chuyển dữ liệu {} từ {} sang {}.",
                id,
                legacy_dir.display(),
                data_dir.display()
            )));
        }
    }
    let has_marker = marker.try_exists()?;
    if has_marker && empty {
        fs::remove_file(&marker)?;
        return Ok(Some(format!(
            "Phát hiện marker {} cũ trong khi thư mục dữ liệu trống; sẽ tự khởi tạo lại.",
            id
        )));
    }
    if has_marker && !empty && !data_dir.join("ibdata1").is_file() {
        return Err(SnekBoxError::Conflict(format!(
            "Thư mục dữ liệu {} ({}) thiếu tệp ibdata1. Kiểm tra dữ liệu hoặc khôi phục từ bản sao lưu.",
            id,
            data_dir.display()
        )));
    }
    if !has_marker && data_dir.join("ibdata1").is_file() && data_dir.join("mysql").is_dir() {
        write_db_initialization_marker(paths, id, settings)?;
        return Ok(Some(format!("Đã khôi phục marker cho dữ liệu {} tại {}.", id, data_dir.display())));
    }
    Ok(None)
}

pub fn prepare_templates(
    templates: &[TemplateEntry],
    vars: &Value,
    root: &Path,
    source_root: &Path,
) -> Result<()> {
    for item in templates {
        let mut src = source_root.join(&item.from);
        if !src.exists() {
            src = source_root.join("resources").join(&item.from);
        }
        if !src.exists() {
            return Err(SnekBoxError::NotFound(format!(
                "Template does not exist: {}",
                item.from
            )));
        }
        let dest_rel = replace_value(&item.to, vars);
        let dest = resolve_template_dest(&dest_rel, vars, root);
        if item.once && dest.exists() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = fs::read_to_string(&src)?;
        let rendered = render_template(&raw, vars);
        fs::write(&dest, rendered)?;
    }
    Ok(())
}

fn spec_to_manifest(base: &ServiceManifest, spec: &CommandSpec) -> ServiceManifest {
    let mut m = base.clone();
    m.command = spec.command.clone();
    m.exe = spec.exe.clone();
    m.args = spec.args.clone();
    m.cwd = spec.cwd.clone();
    m.env = spec.env.clone();
    m.system = spec.system;
    m
}

impl ServiceManager {
    pub fn new(paths: WorkspacePaths, services: HashMap<String, ServiceManifest>) -> Self {
        let mut states = HashMap::new();
        for id in services.keys() {
            states.insert(id.clone(), ServiceState::Stopped);
        }
        Self {
            paths,
            services,
            states,
            children: HashMap::new(),
            loggers: HashMap::new(),
            started_at: HashMap::new(),
            crash_counts: HashMap::new(),
            apache_config: None,
        }
    }

    pub fn reload_services(&mut self, services: HashMap<String, ServiceManifest>) {
        self.services = services;
        self.states.clear();
        for id in self.services.keys() {
            self.states.insert(id.clone(), ServiceState::Stopped);
        }
    }

    pub fn state(&self, id: &str) -> ServiceState {
        self.states.get(id).copied().unwrap_or(ServiceState::Missing)
    }

    pub fn active_count(&self) -> usize {
        self.children.len()
    }

    pub fn child_pids(&self) -> Vec<u32> {
        self.children.values().map(|c| c.pid).collect()
    }

    pub fn get_service_runtime(&self, id: &str) -> ServiceRuntimeMetrics {
        let pid = self.children.get(id).map(|c| c.pid);
        let started_at = self.started_at.get(id).copied();
        let uptime_sec = match (started_at, self.state(id)) {
            (Some(ts), ServiceState::Running) => {
                ((Utc::now().timestamp_millis() - ts) / 1000).max(0) as u64
            }
            _ => 0,
        };
        ServiceRuntimeMetrics {
            pid,
            started_at,
            uptime_sec,
            crash_count: self.crash_counts.get(id).copied().unwrap_or(0),
            ram_bytes: 0,
            cpu_sec: 0.0,
            cpu_percent: None,
        }
    }

    pub fn poll_exited_children(&mut self) -> Vec<(String, Option<i32>)> {
        let mut exited = Vec::new();
        let ids: Vec<String> = self.children.keys().cloned().collect();
        for id in ids {
            let status = self
                .children
                .get_mut(&id)
                .and_then(|mc| mc.child.try_wait().ok().flatten());
            if let Some(exit_status) = status {
                let code = exit_status.code();
                let prev = self.state(&id);
                self.children.remove(&id);
                self.started_at.remove(&id);
                if prev != ServiceState::Stopping {
                    let crashed = code != Some(0);
                    self.states.insert(
                        id.clone(),
                        if crashed {
                            ServiceState::Error
                        } else {
                            ServiceState::Stopped
                        },
                    );
                    if crashed && prev == ServiceState::Running {
                        let entry = self.crash_counts.entry(id.clone()).or_insert(0);
                        *entry += 1;
                    }
                    exited.push((id, code));
                } else {
                    self.states.insert(id, ServiceState::Stopped);
                }
            }
        }
        exited
    }

    fn build_context(&self, settings: &Settings) -> Value {
        let default_php_dir = self
            .services
            .get(&settings.php_runtime)
            .and_then(|m| m.install_dir.as_deref())
            .map(|d| self.paths.root.join(d))
            .unwrap_or_else(|| self.paths.bin.join("php").join(&settings.php_runtime));
        json!({
            "apachePort": settings.apache_port,
            "apacheSslPort": settings.apache_ssl_port,
            "mysqlPort": settings.mysql_port,
            "databaseServer": settings.database_server,
            "mysqlVersion": settings.mysql_version,
            "tld": settings.tld,
            "phpRuntime": settings.php_runtime,
            "phpRuntimeDir": default_php_dir.display().to_string(),
            "root": self.paths.root.display().to_string(),
            "bin": self.paths.bin.display().to_string(),
            "data": self.paths.data.display().to_string(),
            "mysqlDataDir": self.paths.db_data_dir("mysql", "default").display().to_string(),
            "mariadbDataDir": self.paths.db_data_dir("mariadb", "default").display().to_string(),
            "runtime": self.paths.runtime.display().to_string(),
            "logs": self.paths.logs.display().to_string(),
            "www": self.paths.www.display().to_string(),
        })
    }

    fn ensure_logger(&mut self, id: &str) -> Result<&mut ServiceLogger> {
        if !self.loggers.contains_key(id) {
            let logger = ServiceLogger::open(&self.paths.service_logs_dir(), id)?;
            self.loggers.insert(id.to_string(), logger);
        }
        Ok(self.loggers.get_mut(id).unwrap())
    }

    fn collect_ports(service: &ServiceManifest, vars: &Value, include_ssl: Option<u16>) -> Vec<u16> {
        let mut ports = Vec::new();
        if let Some(ref p) = service.port {
            if let Some(n) = resolve_port(p, vars) {
                ports.push(n);
            }
        }
        for p in &service.additional_ports {
            if let Some(n) = resolve_port(p, vars) {
                ports.push(n);
            }
        }
        if let Some(ssl) = include_ssl {
            ports.push(ssl);
        }
        ports
    }

    pub async fn start(&mut self, id: &str, settings: &Settings) -> Result<ServiceState> {
        let service = self
            .services
            .get(id)
            .cloned()
            .ok_or_else(|| SnekBoxError::NotFound(format!("Unknown service: {}", id)))?;
        if !service.is_runnable_service() {
            return Err(SnekBoxError::Validation(
                "Runtime components cannot be started independently".into(),
            ));
        }
        if self.children.contains_key(id) {
            return Ok(self.state(id));
        }
        if matches!(id, "mysql" | "mariadb") {
            let other = if id == "mysql" { "mariadb" } else { "mysql" };
            if self.children.contains_key(other) {
                return Err(SnekBoxError::Conflict(
                    "Dừng máy chủ database đang chạy trước khi chuyển MySQL/MariaDB.".into(),
                ));
            }
        }

        self.states.insert(id.to_string(), ServiceState::Starting);
        let ctx = self.build_context(settings);

        let res = async {
            fs::create_dir_all(&self.paths.logs)?;
            fs::create_dir_all(self.paths.service_runtime_dir(id))?;
            if service.init.is_some() || matches!(id, "mysql" | "mariadb") {
                let db_dir = self.paths.db_root_dir(id, "default");
                fs::create_dir_all(&db_dir)?;
            }

            let mut ssl_port_opt = None;
            let mut apache_cfg_out = None;
            if id == "apache" {
                prepare_phpmyadmin(&self.paths, settings)?;
                let loaded = apply_https(load_sites(&self.paths, settings)?, settings);
                let certs = prepare_certificates(&self.paths, &loaded)?;
                let (_, content) =
                    write_vhosts(&self.paths, settings, &self.services, Some(&certs))?;
                apache_cfg_out = Some(content);
                if loaded.iter().any(|s| s.enabled && s.https) {
                    ssl_port_opt = Some(settings.apache_ssl_port);
                }
            }

            let ports = Self::collect_ports(&service, &ctx, ssl_port_opt);
            for port in &ports {
                if !wait_for_port_free(*port, 2500).await {
                    let pid_suffix = list_listening_ports()
                        .ok()
                        .and_then(|list| list.into_iter().find(|item| item.port == *port))
                        .map(|item| format!(" (PID {})", item.pid))
                        .unwrap_or_default();
                    return Err(SnekBoxError::Conflict(format!(
                        "Cổng {} đang được sử dụng{}. Dừng chương trình đang giữ cổng hoặc đổi cổng trong Cài đặt.",
                        port, pid_suffix
                    )));
                }
            }

            let source_root = self
                .paths
                .templates
                .parent()
                .unwrap_or(&self.paths.bundled_root);
            prepare_templates(&service.templates, &ctx, &self.paths.root, source_root)?;

            if let Some(ref init_spec) = service.init {
                if let Some(note) = reconcile_db_datadir(&self.paths, id, settings)? {
                    if let Ok(logger) = self.ensure_logger(id) {
                        logger.write(&note);
                    }
                }
                let marker = self.paths.db_instance_meta(id, "default");
                if !marker.exists() {
                    let data_dir = self.paths.db_data_dir(id, "default");
                    if data_dir.exists() {
                        let non_empty = fs::read_dir(&data_dir)
                            .map(|mut d| d.next().is_some())
                            .unwrap_or(false);
                        if non_empty {
                            return Err(SnekBoxError::Conflict(format!(
                                "Thư mục dữ liệu {} đã có dữ liệu nhưng thiếu marker khởi tạo. Kiểm tra dữ liệu trước khi init lại.",
                                id
                            )));
                        }
                    } else {
                        fs::create_dir_all(&data_dir)?;
                    }
                    let init_manifest = spec_to_manifest(&service, init_spec);
                    let init_cmd = resolve_command(&init_manifest, &ctx, &self.paths.root)?;
                    let timeout_ms = service.command_timeout.unwrap_or(60_000);
                    let out = match run_blocking_command(&init_cmd, timeout_ms) {
                        Ok(out) => out,
                        Err(err) => {
                            if let Ok(logger) = self.ensure_logger(id) {
                                logger.write(&err.to_string());
                            }
                            return Err(err);
                        }
                    };
                    let logger = self.ensure_logger(id)?;
                    if !out.is_empty() {
                        logger.write(&out);
                    }
                    write_db_initialization_marker(&self.paths, id, settings)?;
                }
            }

            let cmd = resolve_command(&service, &ctx, &self.paths.root)?;
            let log_file_path = self.paths.service_log_file(id);
            if let Some(parent) = log_file_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let log_offset = fs::metadata(&log_file_path).map(|m| m.len()).unwrap_or(0);
            let fallback_err = matches!(id, "apache" | "mysql" | "mariadb")
                .then(|| self.paths.logs.join(format!("{}-error.log", id)));
            let (stdout_cfg, stderr_cfg) = match OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_file_path)
            {
                Ok(file) => {
                    let err_cfg = file
                        .try_clone()
                        .map(Stdio::from)
                        .unwrap_or_else(|_| Stdio::null());
                    (Stdio::from(file), err_cfg)
                }
                Err(_) => (Stdio::null(), Stdio::null()),
            };
            let mut proc_cmd = Command::new(&cmd.exe);
            proc_cmd
                .args(&cmd.args)
                .stdin(Stdio::null())
                .stdout(stdout_cfg)
                .stderr(stderr_cfg);
            if let Some(ref cwd) = cmd.cwd {
                proc_cmd.current_dir(cwd);
            }
            for (k, v) in &cmd.env {
                proc_cmd.env(k, v);
            }
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                proc_cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let child = proc_cmd
                .spawn()
                .map_err(|e| SnekBoxError::Service(format!("Không khởi động được {}: {}", id, e)))?;
            let pid = child.id();
            self.children.insert(id.to_string(), ManagedChild { child, pid });
            if let Ok(logger) = self.ensure_logger(id) {
                logger.write(&format!("Started {} (PID {})", id, pid));
            }

            if !ports.is_empty() {
                let timeout = service.start_timeout.unwrap_or(15_000);
                for port in ports {
                    let started = Instant::now();
                    loop {
                        if let Some(mc) = self.children.get_mut(id) {
                            if let Ok(Some(status)) = mc.child.try_wait() {
                                let detail = read_recent_service_error(
                                    &log_file_path,
                                    log_offset,
                                    fallback_err.as_deref(),
                                );
                                let msg = if detail.is_empty() {
                                    format!(
                                        "{} exited before startup: {:?}. Xem Log để biết chi tiết.",
                                        id,
                                        status.code()
                                    )
                                } else {
                                    format!(
                                        "{} exited before startup: {:?}. {}",
                                        id,
                                        status.code(),
                                        detail
                                    )
                                };
                                return Err(SnekBoxError::Service(msg));
                            }
                        }
                        if is_port_listening(port) {
                            break;
                        }
                        if started.elapsed() >= Duration::from_millis(timeout) {
                            let detail = read_recent_service_error(
                                &log_file_path,
                                log_offset,
                                fallback_err.as_deref(),
                            );
                            let msg = if detail.is_empty() {
                                format!("Quá thời gian chờ cổng {} mở.", port)
                            } else {
                                format!("Quá thời gian chờ cổng {} mở. {}", port, detail)
                            };
                            return Err(SnekBoxError::Service(msg));
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            } else {
                let settle = service.settle_ms.unwrap_or(200);
                tokio::time::sleep(Duration::from_millis(settle)).await;
            }

            if let Some(mc) = self.children.get_mut(id) {
                if let Ok(Some(status)) = mc.child.try_wait() {
                    let detail = read_recent_service_error(
                        &log_file_path,
                        log_offset,
                        fallback_err.as_deref(),
                    );
                    let msg = if detail.is_empty() {
                        format!(
                            "{} exited before startup: {:?}. Xem Log để biết chi tiết.",
                            id,
                            status.code()
                        )
                    } else {
                        format!(
                            "{} exited before startup: {:?}. {}",
                            id,
                            status.code(),
                            detail
                        )
                    };
                    return Err(SnekBoxError::Service(msg));
                }
            }

            self.states.insert(id.to_string(), ServiceState::Running);
            self.started_at
                .insert(id.to_string(), Utc::now().timestamp_millis());
            if id == "apache" {
                self.apache_config = apache_cfg_out;
            }
            Ok(ServiceState::Running)
        }
        .await;

        if res.is_err() {
            let _ = self.stop(id, settings).await;
            self.states.insert(id.to_string(), ServiceState::Error);
            self.started_at.remove(id);
        }
        res
    }

    pub async fn stop(&mut self, id: &str, settings: &Settings) -> Result<ServiceState> {
        if !self.children.contains_key(id) {
            return Ok(self.state(id));
        }
        self.states.insert(id.to_string(), ServiceState::Stopping);
        let service = self.services.get(id).cloned();
        if let Some(ref svc) = service {
            if let Some(ref stop_spec) = svc.stop {
                let ctx = self.build_context(settings);
                let stop_manifest = spec_to_manifest(svc, stop_spec);
                if let Ok(stop_cmd) = resolve_command(&stop_manifest, &ctx, &self.paths.root) {
                    let _ = run_blocking_command(&stop_cmd, svc.stop_timeout.unwrap_or(5_000));
                }
            }
        }
        if let Some(mut mc) = self.children.remove(id) {
            let timeout = service
                .as_ref()
                .and_then(|s| s.stop_timeout)
                .unwrap_or(5_000);
            #[cfg(windows)]
            let timeout = if id == "apache" && service.as_ref().is_some_and(|svc| svc.stop.is_none())
                && signal_apache(mc.pid, "shutdown").is_err()
            {
                0
            } else {
                timeout
            };
            let started = Instant::now();
            while started.elapsed() < Duration::from_millis(timeout) {
                if mc.child.try_wait().ok().flatten().is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if mc.child.try_wait().ok().flatten().is_none() {
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::process::CommandExt;
                    let _ = Command::new("taskkill")
                        .args(["/PID", &mc.pid.to_string(), "/T", "/F"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .status();
                }
                let _ = mc.child.kill();
                let _ = mc.child.wait();
            }
        }
        self.started_at.remove(id);
        self.states.insert(id.to_string(), ServiceState::Stopped);
        if let Ok(logger) = self.ensure_logger(id) {
            logger.write(&format!("Stopped {}", id));
        }
        Ok(ServiceState::Stopped)
    }

    pub async fn restart(&mut self, id: &str, settings: &Settings) -> Result<ServiceState> {
        let _ = self.stop(id, settings).await;
        self.start(id, settings).await
    }

    pub async fn apply_apache_vhosts(&mut self, settings: &Settings, content: &str) -> Result<()> {
        if self.state("apache") != ServiceState::Running
            || self.apache_config.as_deref() == Some(content)
        {
            return Ok(());
        }
        let apache = self.services.get("apache")
            .ok_or_else(|| SnekBoxError::NotFound("Không tìm thấy cấu hình Apache.".into()))?;
        let mut check = resolve_command(apache, &self.build_context(settings), &self.paths.root)?;
        check.args.push("-t".into());
        run_blocking_command(&check, 5_000).map_err(|error| {
            SnekBoxError::Service(format!("Apache không chấp nhận cấu hình site: {error}"))
        })?;
        #[cfg(windows)]
        if let (Some(child), Some(revision)) = (self.children.get("apache"), crate::vhosts::vhosts_revision(content)) {
            if signal_apache(child.pid, "restart").is_ok()
                && wait_for_apache_response(settings.apache_port, Some(revision)).await.is_ok()
            {
                self.apache_config = Some(content.to_string());
                return Ok(());
            }
        }
        self.restart("apache", settings).await?;
        wait_for_apache_response(settings.apache_port, None).await
    }

    pub async fn stop_all(&mut self, settings: &Settings) -> Result<()> {
        let mut ids: Vec<String> = self.children.keys().cloned().collect();
        ids.reverse();
        for id in ids {
            let _ = self.stop(&id, settings).await;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn signal_apache(pid: u32, action: &str) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};

    let name: Vec<u16> = format!("ap{pid}_{action}\0").encode_utf16().collect();
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if event.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let result = if SetEvent(event) == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) };
        CloseHandle(event);
        result
    }
}

async fn wait_for_apache_response(port: u16, revision: Option<&str>) -> Result<()> {
    let check_header = revision.map(|id| format!("X-SnekBox-Check: {id}\r\n")).unwrap_or_default();
    let request = format!("HEAD /.snekbox-config HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{check_header}\r\n");
    let ready = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let response = tokio::time::timeout(Duration::from_millis(500), async {
                let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
                let mut connection = tokio::net::TcpStream::connect(address).await?;
                connection.write_all(request.as_bytes()).await?;
                let mut lines = BufReader::new(connection.take(8192)).lines();
                let http = lines.next_line().await?.is_some_and(|line| line.starts_with("HTTP/"));
                let Some(revision) = revision.filter(|_| http) else {
                    return Ok::<_, std::io::Error>(http);
                };
                while let Some(line) = lines.next_line().await?.filter(|line| !line.is_empty()) {
                    if line.split_once(':').is_some_and(|(name, value)| name.eq_ignore_ascii_case("X-SnekBox-Config") && value.trim() == revision) {
                        return Ok(true);
                    }
                }
                Ok(false)
            }).await;
            if matches!(response, Ok(Ok(true))) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await;
    ready.map_err(|_| SnekBoxError::Service("Apache chưa phản hồi HTTP sau khi áp dụng cấu hình site.".into()))
}

fn resolve_port(port: &PortValue, vars: &Value) -> Option<u16> {
    match port {
        PortValue::Number(n) if *n > 0 => Some(*n),
        PortValue::Template(t) => replace_value(t, vars).trim().parse::<u16>().ok().filter(|n| *n > 0),
        _ => None,
    }
}

fn run_blocking_command(cmd: &ResolvedCommand, timeout_ms: u64) -> Result<String> {
    let mut proc_cmd = Command::new(&cmd.exe);
    proc_cmd
        .args(&cmd.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(ref cwd) = cmd.cwd {
        proc_cmd.current_dir(cwd);
    }
    for (k, v) in &cmd.env {
        proc_cmd.env(k, v);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        proc_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = proc_cmd.spawn()?;
    let limit = if timeout_ms == 0 { 60_000 } else { timeout_ms };
    let started = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(s) => break s,
            None => {
                if started.elapsed() >= Duration::from_millis(limit) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(SnekBoxError::Service(format!(
                        "Lệnh vượt quá thời gian chờ ({} ms).",
                        limit
                    )));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    let mut out_bytes = Vec::new();
    let mut err_bytes = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut out_bytes);
    }
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut err_bytes);
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out_bytes),
        String::from_utf8_lossy(&err_bytes)
    );
    if !status.success() {
        return Err(SnekBoxError::Service(format!(
            "Command exited with {:?}: {}",
            status.code(),
            combined.trim()
        )));
    }
    Ok(combined.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_file_format_tool_installation_without_exe() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest: ServiceManifest = serde_json::from_value(json!({
            "id": "adminer",
            "name": "Adminer",
            "type": "tool",
            "format": "file",
            "installDir": "runtime/adminer/index.php"
        }))
        .unwrap();
        let settings = Settings::default();
        assert!(!is_service_installed(&manifest, &settings, tmp.path()));

        let dest = tmp.path().join("runtime/adminer/index.php");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, b"<?php").unwrap();
        assert!(is_service_installed(&manifest, &settings, tmp.path()));
    }

    #[test]
    fn prepares_bundled_templates_into_v2_runtime_and_v2_db_datadir() {
        let tmp = tempfile::tempdir().unwrap();
        let resources_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources");
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), resources_dir.clone()).unwrap();
        let services_dir = resources_dir.join("services");
        let mut manifests = HashMap::new();
        for name in ["mysql", "mariadb", "apache"] {
            let raw = fs::read_to_string(services_dir.join(format!("{}.json", name))).unwrap();
            let manifest: ServiceManifest = serde_json::from_str(&raw).unwrap();
            manifests.insert(name.to_string(), manifest);
        }
        let mgr = ServiceManager::new(ws.clone(), manifests.clone());
        let settings = Settings::default();
        let ctx = mgr.build_context(&settings);
        for name in ["mysql", "mariadb", "apache"] {
            prepare_templates(&manifests[name].templates, &ctx, &ws.root, &resources_dir).unwrap();
        }

        let mysql_ini = ws.runtime.join("mysql/my.ini");
        let mariadb_ini = ws.runtime.join("mariadb/my.ini");
        let httpd_conf = ws.runtime.join("apache/httpd.conf");
        let www_index = ws.www.join("index.php");
        assert!(mysql_ini.exists());
        assert!(mariadb_ini.exists());
        assert!(httpd_conf.exists());
        assert!(www_index.exists());
        assert!(!ws.root.join("runtime").exists());

        let mysql_content = fs::read_to_string(&mysql_ini).unwrap();
        let mariadb_content = fs::read_to_string(&mariadb_ini).unwrap();
        let expected_mysql_data = ws.db_data_dir("mysql", "default").display().to_string().replace('\\', "/");
        let expected_mariadb_data = ws.db_data_dir("mariadb", "default").display().to_string().replace('\\', "/");
        assert!(mysql_content.contains(&expected_mysql_data));
        assert!(mariadb_content.contains(&expected_mariadb_data));
    }

    #[test]
    fn redirects_legacy_relative_runtime_template_into_v2_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let source_root = tmp.path().join("src");
        fs::create_dir_all(source_root.join("templates")).unwrap();
        fs::write(source_root.join("templates/app.conf.tpl"), "port={{port}}").unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), source_root.clone()).unwrap();
        let templates = vec![TemplateEntry {
            from: "templates/app.conf.tpl".into(),
            to: "runtime/custom/app.conf".into(),
            once: false,
        }];
        let vars = json!({
            "runtime": ws.runtime.display().to_string(),
            "www": ws.www.display().to_string(),
            "port": 8080
        });
        prepare_templates(&templates, &vars, &ws.root, &source_root).unwrap();
        assert!(ws.runtime.join("custom/app.conf").exists());
        assert!(!ws.root.join("runtime").exists());
    }

    #[test]
    fn start_fails_fast_when_child_exits_before_port_opens() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("bundled")).unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        #[cfg(target_os = "windows")]
        let manifest_json = json!({
            "id": "flaky",
            "name": "Flaky",
            "type": "service",
            "command": "echo boom-config-error 1>&2 & exit /b 1",
            "port": port,
            "startTimeout": 15000
        });
        #[cfg(not(target_os = "windows"))]
        let manifest_json = json!({
            "id": "flaky",
            "name": "Flaky",
            "type": "service",
            "command": "echo boom-config-error >&2; exit 1",
            "port": port,
            "startTimeout": 15000
        });
        let manifest: ServiceManifest = serde_json::from_value(manifest_json).unwrap();
        let mut map = HashMap::new();
        map.insert("flaky".to_string(), manifest);
        let mut mgr = ServiceManager::new(ws, map);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let started = Instant::now();
        let res = rt.block_on(mgr.start("flaky", &Settings::default()));
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(5), "took too long: {:?}", elapsed);
        let err = res.unwrap_err().to_string();
        assert!(err.contains("boom-config-error"), "unexpected error: {}", err);
    }

    #[test]
    fn reconciles_legacy_v2_db_datadir_into_default_instance() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("bundled")).unwrap();
        let legacy_dir = ws.data.join("mysql/data");
        fs::create_dir_all(legacy_dir.join("mysql")).unwrap();
        fs::write(legacy_dir.join("ibdata1"), b"db-v213").unwrap();
        let default_dir = ws.db_data_dir("mysql", "default");
        fs::create_dir_all(&default_dir).unwrap();
        let marker = ws.db_instance_meta("mysql", "default");
        fs::write(&marker, "{}").unwrap();

        let note = reconcile_db_datadir(&ws, "mysql", &Settings::default()).unwrap();
        assert!(note.is_some());
        assert_eq!(fs::read(default_dir.join("ibdata1")).unwrap(), b"db-v213");
        assert!(!legacy_dir.exists());
        assert!(marker.exists());
    }

    #[test]
    fn clears_stale_marker_when_db_datadir_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("bundled")).unwrap();
        let default_dir = ws.db_data_dir("mysql", "default");
        fs::create_dir_all(&default_dir).unwrap();
        let marker = ws.db_instance_meta("mysql", "default");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, "{}").unwrap();

        let note = reconcile_db_datadir(&ws, "mysql", &Settings::default()).unwrap();
        assert!(note.is_some());
        assert!(!marker.exists());
    }

    #[test]
    fn rejects_marked_non_empty_db_datadir_missing_ibdata1_without_deleting_files() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("bundled")).unwrap();
        let default_dir = ws.db_data_dir("mysql", "default");
        fs::create_dir_all(&default_dir).unwrap();
        let partial = default_dir.join("partial.tmp");
        fs::write(&partial, b"keep").unwrap();
        let marker = ws.db_instance_meta("mysql", "default");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, "{}").unwrap();

        let err = reconcile_db_datadir(&ws, "mysql", &Settings::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("ibdata1"), "unexpected error: {}", err);
        assert_eq!(fs::read(&partial).unwrap(), b"keep");
    }
}
