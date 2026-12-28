use mystack_config::Settings;
use mystack_core::{MyStackError, Result, ServiceManifest};
use mystack_storage::{load_sites, write_json_atomic, WorkspacePaths};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommand {
    pub id: String,
    pub label: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalCommandsStore {
    pub global: Vec<QuickCommand>,
    pub by_site: HashMap<String, Vec<QuickCommand>>,
    pub history: Vec<String>,
}

pub fn default_quick_commands() -> Vec<QuickCommand> {
    vec![
        QuickCommand {
            id: "qc_composer_install".into(),
            label: "composer install".into(),
            command: "composer install".into(),
        },
        QuickCommand {
            id: "qc_composer_update".into(),
            label: "composer update".into(),
            command: "composer update".into(),
        },
        QuickCommand {
            id: "qc_npm_install".into(),
            label: "npm install".into(),
            command: "npm install".into(),
        },
        QuickCommand {
            id: "qc_npm_dev".into(),
            label: "npm run dev".into(),
            command: "npm run dev".into(),
        },
        QuickCommand {
            id: "qc_npm_build".into(),
            label: "npm run build".into(),
            command: "npm run build".into(),
        },
    ]
}

pub fn load_terminal_commands(file: &Path) -> TerminalCommandsStore {
    let def = TerminalCommandsStore {
        global: default_quick_commands(),
        by_site: HashMap::new(),
        history: Vec::new(),
    };
    if !file.exists() {
        return def;
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<TerminalCommandsStore>(&s).ok())
        .map(|mut store| {
            if store.global.is_empty() {
                store.global = default_quick_commands();
            }
            store.history.truncate(100);
            store
        })
        .unwrap_or(def)
}

pub fn save_terminal_commands(file: &Path, data: &Value) -> Result<TerminalCommandsStore> {
    let mut store: TerminalCommandsStore = serde_json::from_value(data.clone()).unwrap_or(
        TerminalCommandsStore {
            global: default_quick_commands(),
            by_site: HashMap::new(),
            history: Vec::new(),
        },
    );
    store.history.truncate(100);
    write_json_atomic(file, &store, false)?;
    Ok(store)
}

#[derive(Debug, Clone)]
pub struct PreparedTerminalEnv {
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    pub php_id: String,
    pub php_dir: PathBuf,
    pub php_exe: PathBuf,
}

pub fn prepare_terminal(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    site_name: &str,
) -> Result<PreparedTerminalEnv> {
    let list = load_sites(paths, settings)?;
    let site = list
        .into_iter()
        .find(|s| s.name == site_name)
        .ok_or_else(|| MyStackError::NotFound(format!("Không tìm thấy site \"{}\".", site_name)))?;
    let php_id = if site.php.is_empty() {
        settings.php_runtime.clone()
    } else {
        site.php.clone()
    };
    let php_dir = services
        .get(&php_id)
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| paths.root.join(d))
        .unwrap_or_else(|| paths.bin.join("php").join(&php_id));
    let php_exe = php_dir.join("php.exe");

    let mut path_entries = Vec::new();
    let composer_dir = paths.bin.join("composer");
    let composer_phar = composer_dir.join("composer.phar");
    let shim_dir = paths.runtime.join("terminal").join(&php_id);
    if composer_phar.exists() && php_exe.exists() {
        let _ = fs::create_dir_all(&shim_dir);
        let php_str = php_exe.display().to_string();
        let phar_str = composer_phar.display().to_string();
        let _ = fs::write(
            shim_dir.join("composer.cmd"),
            format!("@echo off\r\n\"{}\" \"{}\" %*\r\n", php_str, phar_str),
        );
        let _ = fs::write(
            shim_dir.join("composer.ps1"),
            format!("& \"{}\" \"{}\" @args\r\n", php_str, phar_str),
        );
        path_entries.push(shim_dir.display().to_string());
    }
    if php_dir.exists() {
        path_entries.push(php_dir.display().to_string());
    }
    let node_dir = paths.bin.join("nodejs").join(&settings.node_version);
    if node_dir.exists() {
        path_entries.push(node_dir.display().to_string());
    }
    if composer_dir.exists() {
        path_entries.push(composer_dir.display().to_string());
    }
    let mysql_bin = paths.bin.join("mysql").join(&settings.mysql_version).join("bin");
    if mysql_bin.exists() {
        path_entries.push(mysql_bin.display().to_string());
    }
    let mariadb_bin = paths.bin.join("mariadb").join("mariadb11").join("bin");
    if mariadb_bin.exists() {
        path_entries.push(mariadb_bin.display().to_string());
    }
    let current_path = std::env::var("PATH")
        .or_else(|_| std::env::var("Path"))
        .unwrap_or_default();
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut seen_paths = std::collections::HashSet::new();
    let mut deduped = Vec::new();
    for entry in path_entries
        .into_iter()
        .chain(current_path.split(sep).map(|s| s.to_string()))
    {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = if cfg!(windows) {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_string()
        };
        if seen_paths.insert(key) {
            deduped.push(trimmed.to_string());
        }
    }
    let mut env = HashMap::new();
    env.insert("PATH".into(), deduped.join(sep));
    env.insert("PHPRC".into(), php_dir.display().to_string());
    env.insert("MYSTACK_SITE".into(), site.name);
    env.insert("MYSTACK_PHP".into(), php_id.clone());
    env.insert("MYSTACK_PHP_EXE".into(), php_exe.display().to_string());
    if composer_phar.exists() {
        env.insert("MYSTACK_COMPOSER".into(), composer_phar.display().to_string());
    }
    env.insert("MYSTACK_TERMINAL".into(), "1".into());
    Ok(PreparedTerminalEnv {
        cwd: PathBuf::from(&site.directory),
        env,
        php_id,
        php_dir,
        php_exe,
    })
}

pub fn open_external_terminal(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    site_name: &str,
) -> Result<bool> {
    let prepared = prepare_terminal(paths, settings, services, site_name)?;
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("cmd.exe");
        cmd.args([
            "/c",
            "start",
            "cmd.exe",
            "/K",
            &format!("cd /d \"{}\"", prepared.cwd.display()),
        ]);
        for (k, v) in &prepared.env {
            cmd.env(k, v);
        }
        cmd.spawn()?;
        Ok(true)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = prepared;
        Ok(true)
    }
}

struct SessionEntry {
    child: Arc<Mutex<Child>>,
}

#[derive(Clone, Default)]
pub struct TerminalHub {
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
}

impl TerminalHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_session<FOut, FExit>(
        &self,
        id: &str,
        site_name: &str,
        shell_type: &str,
        paths: &WorkspacePaths,
        settings: &Settings,
        services: &HashMap<String, ServiceManifest>,
        on_output: FOut,
        on_exit: FExit,
    ) -> Result<Value>
    where
        FOut: Fn(Value) + Send + Sync + 'static,
        FExit: Fn(Value) + Send + Sync + 'static,
    {
        if id.trim().is_empty() {
            return Err(MyStackError::Validation("Thiếu mã phiên terminal.".into()));
        }
        self.close_session(id);

        let mut cwd = paths.www.clone();
        let mut extra_env = HashMap::new();
        let mut php_id = String::new();
        let mut php_exe = String::new();
        if !site_name.trim().is_empty() {
            if let Ok(prep) = prepare_terminal(paths, settings, services, site_name) {
                cwd = prep.cwd;
                extra_env = prep.env;
                php_id = prep.php_id;
                php_exe = prep.php_exe.display().to_string();
            }
        }
        let _ = fs::create_dir_all(&cwd);

        let is_ps = shell_type != "cmd";
        #[cfg(target_os = "windows")]
        let (exe, args): (&str, Vec<&str>) = if is_ps {
            (
                "powershell.exe",
                vec![
                    "-NoLogo",
                    "-NoExit",
                    "-Command",
                    "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8",
                ],
            )
        } else {
            ("cmd.exe", vec!["/Q", "/K", "chcp 65001 >nul"])
        };
        #[cfg(not(target_os = "windows"))]
        let (exe, args): (&str, Vec<&str>) = ("/bin/sh", Vec::new());

        let mut cmd = Command::new(exe);
        cmd.args(&args)
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &extra_env {
            cmd.env(k, v);
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| MyStackError::Process(format!("Không mở được shell: {}", e)))?;
        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let child_arc = Arc::new(Mutex::new(child));
        self.sessions.lock().unwrap().insert(
            id.to_string(),
            SessionEntry {
                child: child_arc.clone(),
            },
        );

        let on_out_arc = Arc::new(on_output);
        if let Some(mut reader) = stdout {
            let sid = id.to_string();
            let cb = on_out_arc.clone();
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    cb(json!({
                        "id": sid,
                        "stream": "stdout",
                        "data": String::from_utf8_lossy(&buf[..n]).into_owned()
                    }));
                }
            });
        }
        if let Some(mut reader) = stderr {
            let sid = id.to_string();
            let cb = on_out_arc;
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    cb(json!({
                        "id": sid,
                        "stream": "stderr",
                        "data": String::from_utf8_lossy(&buf[..n]).into_owned()
                    }));
                }
            });
        }

        let sessions_ref = self.sessions.clone();
        let sid_exit = id.to_string();
        thread::spawn(move || {
            let code = loop {
                if let Ok(mut ch) = child_arc.lock() {
                    match ch.try_wait() {
                        Ok(Some(status)) => break status.code().unwrap_or(-1),
                        Ok(None) => {}
                        Err(_) => break -1,
                    }
                } else {
                    break -1;
                }
                thread::sleep(std::time::Duration::from_millis(120));
            };
            sessions_ref.lock().unwrap().remove(&sid_exit);
            on_exit(json!({ "id": sid_exit, "code": code }));
        });

        Ok(json!({
            "id": id,
            "siteName": site_name,
            "shellType": if is_ps { "powershell" } else { "cmd" },
            "cwd": cwd.display().to_string(),
            "pid": pid,
            "phpId": php_id,
            "phpExe": php_exe
        }))
    }

    pub fn write_session(&self, id: &str, data: &str) -> Result<bool> {
        let entry = self
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.child.clone())
            .ok_or_else(|| MyStackError::NotFound("Phiên terminal không còn hoạt động.".into()))?;
        let mut child = entry.lock().unwrap();
        let Some(ref mut stdin) = child.stdin else {
            return Err(MyStackError::Process("Không ghi được vào stdin.".into()));
        };
        let payload = if data.ends_with('\n') {
            data.to_string()
        } else {
            format!("{}\r\n", data)
        };
        stdin.write_all(payload.as_bytes())?;
        let _ = stdin.flush();
        Ok(true)
    }

    pub fn close_session(&self, id: &str) -> bool {
        let Some(entry) = self.sessions.lock().unwrap().remove(id) else {
            return false;
        };
        if let Ok(mut child) = entry.child.lock() {
            let _ = child.kill();
        }
        true
    }

    pub fn close_all(&self) {
        let ids: Vec<String> = self.sessions.lock().unwrap().keys().cloned().collect();
        for id in ids {
            self.close_session(&id);
        }
    }
}
