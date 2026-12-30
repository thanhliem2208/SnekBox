use crate::AppState;
use snekbox_config::{
    load_registry, save_settings, verify_online_vip_key, Settings, VIP_ONLINE_VERIFY_URL,
};
use snekbox_core::{AppStateSnapshot, HealthReport, IpcResponse, ServiceState};
use snekbox_services::{is_service_installed, prepare_certificates, write_vhosts};
use snekbox_storage::{apply_https, clear_activities, load_sites, LayoutMode};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn state(st: State<'_, AppState>) -> IpcResponse<AppStateSnapshot> {
    IpcResponse::ok(st.build_snapshot())
}

#[tauri::command]
pub fn window_visible(app: AppHandle) -> IpcResponse<bool> {
    IpcResponse::ok(app.get_webview_window("main").is_some_and(|window| {
        window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
    }))
}

#[tauri::command]
pub async fn save_last_view(st: State<'_, AppState>, view: String) -> Result<IpcResponse<bool>, String> {
    if st.paths.layout == LayoutMode::HybridConflict {
        return Ok(IpcResponse::err("Workspace đang khóa ghi do xung đột phiên bản."));
    }
    let _settings_write = st.settings_write.lock().await;
    let mut settings = st.settings.read().unwrap().clone();
    if settings.last_view == view {
        return Ok(IpcResponse::ok(true));
    }
    settings.last_view = view;
    let path = st.paths.settings_file();
    match tauri::async_runtime::spawn_blocking(move || save_settings(&path, &settings))
        .await.map_err(|error| error.to_string())?
    {
        Ok(saved) => {
            *st.settings.write().unwrap() = saved;
            Ok(IpcResponse::ok(true))
        }
        Err(error) => Ok(IpcResponse::err(error.to_string())),
    }
}

#[tauri::command]
pub async fn health(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<HealthReport>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let report = st.refresh_health();
    st.end_busy();
    st.emit_status(&app);
    Ok(IpcResponse::ok(report))
}

#[tauri::command]
pub async fn reload_registry(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<AppStateSnapshot>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let res = async {
        let active = st.manager.lock().await.active_count();
        if active > 0 {
            return Err("Dừng dịch vụ trước khi nạp lại manifest.".to_string());
        }
        let reg = load_registry(
            &st.paths.services_bundled,
            &st.paths.services_custom,
            &st.paths.root,
            &st.paths.bin,
        );
        let by_id = reg.by_id_map();
        *st.registry.write().unwrap() = reg;
        st.manager.lock().await.reload_services(by_id);
        let _ = st.refresh_health();
        Ok(())
    }
    .await;
    st.end_busy();
    let snapshot = st.emit_status(&app);
    match res {
        Ok(()) => Ok(IpcResponse::ok(snapshot)),
        Err(e) => Ok(IpcResponse::err(e)),
    }
}

#[tauri::command]
pub async fn refresh_php_runtimes(
    st: State<'_, AppState>,
) -> Result<IpcResponse<AppStateSnapshot>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    {
        let mut manager = st.manager.lock().await;
        let discovered = st
            .registry
            .write()
            .unwrap()
            .refresh_php_runtimes(&st.paths.root, &st.paths.bin);
        for runtime in discovered {
            manager.states.insert(runtime.id.clone(), ServiceState::Stopped);
            manager.services.insert(runtime.id.clone(), runtime);
        }
    }
    st.end_busy();
    Ok(IpcResponse::ok(st.build_snapshot()))
}

#[tauri::command]
pub async fn set_settings(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    let _settings_write = st.settings_write.lock().await;
    st.emit_status(&app);
    let res = async {
        let current = st.settings.read().unwrap().clone();
        let next = current.merge_patch(&value).map_err(|e| e.to_string())?;

        let ui_only: HashSet<&str> = [
            "vipKey",
            "theme",
            "compactMode",
            "sidebarCollapsed",
            "pinnedNav",
            "defaultEditor",
            "customEditorPath",
            "autoRestartServices",
            "launchAtLogin",
            "backupRetention",
            "lastView",
        ]
        .into_iter()
        .collect();

        let cur_json = current.to_json().map_err(|e| e.to_string())?;
        let next_json = next.to_json().map_err(|e| e.to_string())?;
        let changed: Vec<String> = next_json
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, v)| cur_json.get(*k) != Some(*v))
            .map(|(k, _)| k.clone())
            .collect();

        let ui_only_change = changed.iter().all(|k| ui_only.contains(k.as_str()));
        let vip_changed = changed.iter().any(|k| k == "vipKey" || k == "vipVerifyUrl");

        if !ui_only_change && st.manager.lock().await.active_count() > 0 {
            return Err("Dừng dịch vụ trước khi đổi cài đặt.".to_string());
        }

        if vip_changed {
            let trimmed = next.vip_key.trim();
            let cache_file = st.paths.vip_cache_file();
            if trimmed.is_empty() {
                *st.vip_cache.write().unwrap() = None;
                let _ = fs::remove_file(&cache_file);
            } else {
                let verify_url = if next.vip_verify_url.trim().is_empty() {
                    VIP_ONLINE_VERIFY_URL.to_string()
                } else {
                    next.vip_verify_url.trim().to_string()
                };
                let cache = verify_online_vip_key(trimmed, &verify_url, Some(&cache_file))
                    .await
                    .map_err(|e| e.to_string())?;
                *st.vip_cache.write().unwrap() = Some(cache);
            }
        }

        if !ui_only_change {
            let reg = st.registry.read().unwrap().clone();
            let by_id = reg.by_id_map();
            if next.php_runtime != current.php_runtime
                && !by_id.get(&next.php_runtime).is_some_and(|m| {
                    m.is_php() && is_service_installed(m, &next, &st.paths.root)
                })
            {
                return Err("Chọn phiên bản PHP đã cài đặt.".to_string());
            }
            let db_svc = by_id
                .get(&next.database_server)
                .ok_or_else(|| "Chọn kiểu máy chủ database hợp lệ.".to_string())?;
            if db_svc.kind.as_deref() != Some("mysql-compatible") {
                return Err("Chọn kiểu máy chủ database hợp lệ.".to_string());
            }
            if next.database_server != current.database_server
                && !is_service_installed(db_svc, &next, &st.paths.root)
            {
                return Err("Cài kiểu máy chủ đã chọn trước khi lưu.".to_string());
            }
            for id in &next.autostart {
                let ok = by_id
                    .get(id)
                    .map(|m| m.is_runnable_service())
                    .unwrap_or(false);
                if !ok {
                    return Err("Autostart chỉ nhận id dịch vụ đã đăng ký.".to_string());
                }
            }
            let sites_loaded =
                apply_https(load_sites(&st.paths, &next).map_err(|e| e.to_string())?, &next);
            let _ = prepare_certificates(&st.paths, &sites_loaded);
            let _ = write_vhosts(&st.paths, &next, &by_id, None);
        }

        let saved = save_settings(&st.paths.settings_file(), &next).map_err(|e| e.to_string())?;
        if changed.iter().any(|k| k == "launchAtLogin") {
            crate::apply_launch_at_login(saved.launch_at_login)?;
        }
        *st.settings.write().unwrap() = saved.clone();
        saved.to_json().map_err(|e| e.to_string())
    }
    .await;

    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(data) => Ok(IpcResponse::ok(data)),
        Err(e) => Ok(IpcResponse::err(e)),
    }
}

#[tauri::command]
pub async fn reset_module(
    app: AppHandle,
    st: State<'_, AppState>,
    module: String,
) -> Result<IpcResponse<Value>, String> {
    let _settings_write = st.settings_write.lock().await;
    let mut next = st.settings.read().unwrap().clone();
    let defaults = Settings::default();
    match module.as_str() {
        "ui" => {
            next.theme = defaults.theme;
            next.compact_mode = false;
            next.sidebar_collapsed = false;
            next.pinned_nav = Vec::new();
            match save_settings(&st.paths.settings_file(), &next) {
                Ok(saved) => {
                    *st.settings.write().unwrap() = saved.clone();
                    st.emit_status(&app);
                    Ok(IpcResponse::ok(saved.to_json().unwrap_or(Value::Null)))
                }
                Err(e) => Ok(IpcResponse::err(e.to_string())),
            }
        }
        "ports" => {
            if st.manager.lock().await.active_count() > 0 {
                return Ok(IpcResponse::err("Dừng dịch vụ trước khi đặt lại cổng."));
            }
            next.apache_port = defaults.apache_port;
            next.apache_ssl_port = defaults.apache_ssl_port;
            next.mysql_port = defaults.mysql_port;
            match save_settings(&st.paths.settings_file(), &next) {
                Ok(saved) => {
                    *st.settings.write().unwrap() = saved.clone();
                    st.emit_status(&app);
                    Ok(IpcResponse::ok(saved.to_json().unwrap_or(Value::Null)))
                }
                Err(e) => Ok(IpcResponse::err(e.to_string())),
            }
        }
        "activity" => {
            let _ = clear_activities(&st.paths.activity_file());
            Ok(IpcResponse::ok(Value::Bool(true)))
        }
        _ => Ok(IpcResponse::err("Module không hợp lệ.")),
    }
}

#[tauri::command]
pub async fn quit(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<bool>, String> {
    st.shutdown_and_exit(&app).await;
    Ok(IpcResponse::ok(true))
}
