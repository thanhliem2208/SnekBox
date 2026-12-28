use crate::AppState;
use mystack_core::{
    EditableConfigData, EditableConfigSaved, IpcResponse, PhpExtensionsResponse,
};
use mystack_services::{
    discover_node_versions, get_storage_stats, get_system_metrics, list_php_extensions,
    read_editable_config, set_php_extension, write_editable_config,
};
use mystack_storage::{
    append_activity, format_stored_path, list_activities, load_sites, write_json_atomic,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

fn php_dir_for(st: &AppState, php_id: &str) -> PathBuf {
    let reg = st.registry.read().unwrap();
    reg.by_id_map()
        .get(php_id)
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| st.paths.root.join(d))
        .unwrap_or_else(|| st.paths.bin.join("php").join(php_id))
}

#[tauri::command]
pub fn php_extensions_list(
    st: State<'_, AppState>,
    php_id: Option<String>,
) -> IpcResponse<PhpExtensionsResponse> {
    let effective = php_id
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| st.settings.read().unwrap().php_runtime.clone());
    let dir = php_dir_for(&st, &effective);
    match list_php_extensions(&dir) {
        Ok(extensions) => IpcResponse::ok(PhpExtensionsResponse {
            php_id: effective,
            extensions,
        }),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn php_extensions_set(
    st: State<'_, AppState>,
    php_id: Option<String>,
    name: String,
    enabled: bool,
) -> IpcResponse<PhpExtensionsResponse> {
    let effective = php_id
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| st.settings.read().unwrap().php_runtime.clone());
    let dir = php_dir_for(&st, &effective);
    match set_php_extension(&dir, &name, enabled) {
        Ok(extensions) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "php",
                if enabled { "Bật extension" } else { "Tắt extension" },
                &format!("{}: {}", effective, name),
                "ok",
                "",
            );
            IpcResponse::ok(PhpExtensionsResponse {
                php_id: effective,
                extensions,
            })
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn config_read(st: State<'_, AppState>, key: String) -> IpcResponse<EditableConfigData> {
    let map = st.config_path_map();
    let Some(file) = map.get(&key) else {
        return IpcResponse::err("Khóa tệp cấu hình không hợp lệ.");
    };
    IpcResponse::from_result(read_editable_config(&key, file))
}

#[tauri::command]
pub fn config_write(
    st: State<'_, AppState>,
    key: String,
    content: String,
) -> IpcResponse<EditableConfigSaved> {
    let map = st.config_path_map();
    let Some(file) = map.get(&key) else {
        return IpcResponse::err("Khóa tệp cấu hình không hợp lệ.");
    };
    match write_editable_config(file, &content) {
        Ok(saved) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "config",
                "Lưu cấu hình",
                &key,
                "ok",
                "",
            );
            IpcResponse::ok(saved)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn node_versions(st: State<'_, AppState>) -> IpcResponse<Vec<String>> {
    IpcResponse::ok(discover_node_versions(&st.paths.bin))
}

#[tauri::command]
pub fn open_url(app: AppHandle, url: String) -> IpcResponse<bool> {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return IpcResponse::err("Chỉ hỗ trợ mở liên kết http:// hoặc https://.");
    }
    match app.opener().open_url(url, None::<&str>) {
        Ok(()) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn open_path(app: AppHandle, st: State<'_, AppState>, key: String) -> IpcResponse<bool> {
    let target = match st.paths.open_path_target(&key) {
        Ok(p) => p,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let _ = std::fs::create_dir_all(&target);
    match app.opener().open_path(target.display().to_string(), None::<&str>) {
        Ok(()) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn open_external_path(app: AppHandle, file_path: String) -> IpcResponse<bool> {
    if file_path.trim().is_empty() {
        return IpcResponse::err("Đường dẫn không hợp lệ.");
    }
    match app.opener().open_path(file_path, None::<&str>) {
        Ok(()) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn open_config(app: AppHandle, st: State<'_, AppState>, key: String) -> IpcResponse<bool> {
    let map = st.config_path_map();
    let Some(file) = map.get(&key) else {
        return IpcResponse::err("Khóa cấu hình không hợp lệ.");
    };
    if !file.exists() {
        return IpcResponse::err("Tệp cấu hình chưa tồn tại.");
    }
    match app.opener().open_path(file.display().to_string(), None::<&str>) {
        Ok(()) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn open_site(app: AppHandle, st: State<'_, AppState>, name: String) -> IpcResponse<bool> {
    let settings = st.settings.read().unwrap().clone();
    let list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let Some(site) = list.into_iter().find(|s| s.name == name) else {
        return IpcResponse::err(format!("Không tìm thấy site \"{}\".", name));
    };
    let use_https = settings.https_all_sites || site.https;
    let scheme = if use_https { "https" } else { "http" };
    let port = if use_https {
        settings.apache_ssl_port
    } else {
        settings.apache_port
    };
    let url = if (scheme == "http" && port == 80) || (scheme == "https" && port == 443) {
        format!("{}://{}/", scheme, site.host)
    } else {
        format!("{}://{}:{}/", scheme, site.host, port)
    };
    match app.opener().open_url(url, None::<&str>) {
        Ok(()) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn open_editor(st: State<'_, AppState>, name: String) -> IpcResponse<bool> {
    let settings = st.settings.read().unwrap().clone();
    let list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let Some(site) = list.into_iter().find(|s| s.name == name) else {
        return IpcResponse::err(format!("Không tìm thấy site \"{}\".", name));
    };
    let cmd_bin = match settings.default_editor.as_str() {
        "custom" if !settings.custom_editor_path.trim().is_empty() => {
            settings.custom_editor_path.clone()
        }
        "cursor" => "cursor".into(),
        "windsurf" => "windsurf".into(),
        "phpstorm" => "phpstorm64.exe".into(),
        _ => "code".into(),
    };
    let res = Command::new(&cmd_bin).arg(&site.directory).spawn();
    match res {
        Ok(_) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(format!("Không mở được editor '{}': {}", cmd_bin, e)),
    }
}

#[tauri::command]
pub fn open_terminal(st: State<'_, AppState>, name: String) -> IpcResponse<bool> {
    let settings = st.settings.read().unwrap().clone();
    let list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let Some(site) = list.into_iter().find(|s| s.name == name) else {
        return IpcResponse::err(format!("Không tìm thấy site \"{}\".", name));
    };
    #[cfg(target_os = "windows")]
    let res = Command::new("cmd.exe")
        .args(["/c", "start", "cmd.exe", "/K", &format!("cd /d \"{}\"", site.directory)])
        .spawn();
    #[cfg(not(target_os = "windows"))]
    let res = Command::new("sh")
        .args(["-c", &format!("cd '{}'", site.directory)])
        .spawn();
    match res {
        Ok(_) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub async fn pick_zip(app: AppHandle) -> IpcResponse<Option<String>> {
    let picked = app
        .dialog()
        .file()
        .add_filter("ZIP archive", &["zip"])
        .blocking_pick_file();
    IpcResponse::ok(picked.map(|p| p.to_string()))
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle, st: State<'_, AppState>) -> IpcResponse<Option<Value>> {
    let picked = app
        .dialog()
        .file()
        .set_directory(&st.paths.www)
        .blocking_pick_folder();
    let Some(folder) = picked else {
        return IpcResponse::ok(None);
    };
    let path_str = folder.to_string();
    let path_buf = PathBuf::from(&path_str);
    let suggested = path_buf
        .file_name()
        .map(|s| mystack_core::normalize_site_name(&s.to_string_lossy()))
        .unwrap_or_default();
    let rel = format_stored_path(&st.paths.www, &path_buf);
    IpcResponse::ok(Some(json!({
        "path": path_str,
        "relative": rel,
        "suggestedName": suggested
    })))
}

#[tauri::command]
pub async fn pick_sql(app: AppHandle) -> IpcResponse<Option<String>> {
    let picked = app
        .dialog()
        .file()
        .add_filter("SQL file", &["sql"])
        .blocking_pick_file();
    IpcResponse::ok(picked.map(|p| p.to_string()))
}

#[tauri::command]
pub async fn export_diagnostics(app: AppHandle, st: State<'_, AppState>) -> IpcResponse<Option<Value>> {
    let default_name = format!(
        "mystack-diagnostics-{}.json",
        chrono::Utc::now().timestamp_millis()
    );
    let picked = app
        .dialog()
        .file()
        .set_directory(&st.paths.reports)
        .set_file_name(&default_name)
        .add_filter("JSON", &["json"])
        .blocking_save_file();
    let Some(target) = picked else {
        return IpcResponse::ok(None);
    };
    let file_path = PathBuf::from(target.to_string());
    let mut settings_json = st
        .settings
        .read()
        .unwrap()
        .to_json()
        .unwrap_or(Value::Null);
    if let Some(obj) = settings_json.as_object_mut() {
        let has_key = obj
            .get("vipKey")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if has_key {
            obj.insert("vipKey".into(), Value::String("[REDACTED]".into()));
        }
    }
    let snapshot = st.build_snapshot();
    let payload = json!({
        "exportedAt": chrono::Utc::now().to_rfc3339(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "version": "2.0.0",
        "workspace": snapshot.workspace,
        "settings": settings_json,
        "system": get_system_metrics(&st.paths.root),
        "storage": get_storage_stats(&st.paths, false),
        "services": snapshot.services,
        "recentActivity": list_activities(&st.paths.activity_file(), 50),
    });
    match write_json_atomic(&file_path, &payload, false) {
        Ok(()) => IpcResponse::ok(Some(json!({ "filePath": file_path.display().to_string() }))),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}
