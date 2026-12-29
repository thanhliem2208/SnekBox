use crate::AppState;
use snekbox_core::{valid_service_id, InstallProgressEvent, IpcResponse, ServiceState};
use snekbox_services::{
    apply_post_install, download_archive, ensure_apache_deps, install_phar, install_zip,
    is_service_installed,
};
use snekbox_storage::{
    append_activity,
    logger::{read_log_tail, read_service_log_delta, ServiceLogCursor, ServiceLogDelta},
};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

async fn start_one_internal(st: &AppState, id: &str) -> Result<ServiceState, String> {
    let report = st.refresh_health();
    if let Some(vc) = report.results.iter().find(|r| r.id == "visualCpp") {
        if !vc.ok {
            return Err(format!(
                "{} Mở Cài đặt → Kiểm tra sức khỏe để tải.",
                vc.detail
            ));
        }
    }
    let settings = st.settings.read().unwrap().clone();
    let registry = st.registry.read().unwrap().clone();
    if id == "apache" {
        ensure_apache_deps(&st.paths, &settings, &registry).map_err(|e| e.to_string())?;
    }
    let mut mgr = st.manager.lock().await;
    mgr.start(id, &settings).await.map_err(|e| e.to_string())
}

pub async fn run_start_all(st: &AppState) -> Result<(), String> {
    let settings = st.settings.read().unwrap().clone();
    let registry = st.registry.read().unwrap().clone();
    let mut errors = Vec::new();
    for svc in registry.services.iter().filter(|s| s.is_runnable_service()) {
        if matches!(svc.id.as_str(), "mysql" | "mariadb") && svc.id != settings.database_server {
            continue;
        }
        if !is_service_installed(svc, &settings, &st.paths.root) {
            continue;
        }
        if let Err(err) = start_one_internal(st, &svc.id).await {
            errors.push(err);
        }
    }
    st.track_active_processes();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(())
}

#[tauri::command]
pub async fn start(app: AppHandle, st: State<'_, AppState>, id: String) -> Result<IpcResponse<String>, String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let db_server = st.settings.read().unwrap().database_server.clone();
    if matches!(clean_id.as_str(), "mysql" | "mariadb") && clean_id != db_server {
        return Ok(IpcResponse::err("Chọn kiểu máy chủ này trong Cài đặt trước khi chạy."));
    }
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let res = start_one_internal(&st, &clean_id).await;
    st.track_active_processes();
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(s) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "service",
                "Khởi động dịch vụ",
                &clean_id,
                "ok",
                "",
            );
            Ok(IpcResponse::ok(s.as_str().to_string()))
        }
        Err(e) => Ok(IpcResponse::err(e)),
    }
}

#[tauri::command]
pub async fn stop(app: AppHandle, st: State<'_, AppState>, id: String) -> Result<IpcResponse<String>, String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let settings = st.settings.read().unwrap().clone();
    let res = {
        let mut mgr = st.manager.lock().await;
        mgr.stop(&clean_id, &settings)
            .await
            .map_err(|e| e.to_string())
    };
    st.track_active_processes();
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(s) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "service",
                "Dừng dịch vụ",
                &clean_id,
                "ok",
                "",
            );
            Ok(IpcResponse::ok(s.as_str().to_string()))
        }
        Err(e) => Ok(IpcResponse::err(e)),
    }
}

#[tauri::command]
pub async fn restart(app: AppHandle, st: State<'_, AppState>, id: String) -> Result<IpcResponse<String>, String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let db_server = st.settings.read().unwrap().database_server.clone();
    if matches!(clean_id.as_str(), "mysql" | "mariadb") && clean_id != db_server {
        return Ok(IpcResponse::err("Chọn kiểu máy chủ này trong Cài đặt trước khi chạy."));
    }
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let settings = st.settings.read().unwrap().clone();
    {
        let mut mgr = st.manager.lock().await;
        let _ = mgr.stop(&clean_id, &settings).await;
    }
    let res = start_one_internal(&st, &clean_id).await;
    st.track_active_processes();
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(s) => Ok(IpcResponse::ok(s.as_str().to_string())),
        Err(e) => Ok(IpcResponse::err(e)),
    }
}

#[tauri::command]
pub async fn start_all(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<bool>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let res = run_start_all(&st).await;
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(()) => Ok(IpcResponse::ok(true)),
        Err(e) => Ok(IpcResponse::err(e)),
    }
}

#[tauri::command]
pub async fn stop_all(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<bool>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let settings = st.settings.read().unwrap().clone();
    {
        let mut mgr = st.manager.lock().await;
        let _ = mgr.stop_all(&settings).await;
    }
    st.track_active_processes();
    st.end_busy();
    st.emit_status(&app);
    Ok(IpcResponse::ok(true))
}

fn resolve_log_file(st: &AppState, clean_id: &str) -> PathBuf {
    if clean_id == "php" {
        let php_err = st.paths.logs.join("php-error.log");
        if php_err.exists() {
            return php_err;
        }
        return st.paths.service_log_file("php");
    }
    let primary = st.paths.service_log_file(clean_id);
    let primary_non_empty = fs::metadata(&primary).map(|m| m.len() > 0).unwrap_or(false);
    if primary_non_empty {
        return primary;
    }
    let fallback = st.paths.logs.join(format!("{}-error.log", clean_id));
    if fallback.exists() {
        fallback
    } else {
        primary
    }
}

#[tauri::command]
pub fn logs(st: State<'_, AppState>, id: String, count: Option<usize>) -> IpcResponse<Vec<String>> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let file = resolve_log_file(&st, &clean_id);
    let lines = read_log_tail(&file, count.unwrap_or(100).clamp(1, 500));
    snekbox_storage::performance::record(|metrics| metrics.log_bytes += lines.iter().map(|line| line.len() as u64).sum::<u64>());
    IpcResponse::ok(lines)
}

#[tauri::command]
pub async fn logs_since(
    st: State<'_, AppState>,
    id: String,
    cursor: Option<ServiceLogCursor>,
    count: Option<usize>,
) -> Result<IpcResponse<ServiceLogDelta>, String> {
    let clean_id = match valid_service_id(&id) {
        Ok(id) => id,
        Err(error) => return Ok(IpcResponse::err(error.to_string())),
    };
    let path = resolve_log_file(&st, &clean_id);
    let result = tauri::async_runtime::spawn_blocking(move || {
        read_service_log_delta(&path, cursor.as_ref(), count.unwrap_or(100).clamp(1, 800))
    }).await.map_err(|error| error.to_string())?;
    if let Ok(delta) = &result {
        snekbox_storage::performance::record(|metrics| metrics.log_bytes += delta.content_bytes());
    }
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub fn clear_logs(st: State<'_, AppState>, id: String) -> IpcResponse<bool> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let file = resolve_log_file(&st, &clean_id);
    if file.exists() {
        if let Err(e) = fs::write(&file, "") {
            return IpcResponse::err(e.to_string());
        }
    }
    IpcResponse::ok(true)
}

#[tauri::command]
pub async fn install(
    app: AppHandle,
    st: State<'_, AppState>,
    id: String,
    url: Option<String>,
) -> Result<IpcResponse<Value>, String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    if st.manager.lock().await.active_count() > 0 {
        return Ok(IpcResponse::err("Hãy dừng tất cả dịch vụ trước khi cài đặt."));
    }
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);

    let res = async {
        let reg = st.registry.read().unwrap().clone();
        let svc = reg
            .by_id_map()
            .get(&clean_id)
            .cloned()
            .ok_or_else(|| format!("Không tìm thấy manifest cho {}.", clean_id))?;
        let settings = st.settings.read().unwrap().clone();
        let vars = json!({
            "root": st.paths.root.display().to_string(),
            "bin": st.paths.bin.display().to_string(),
            "data": st.paths.data.display().to_string(),
            "runtime": st.paths.runtime.display().to_string(),
            "logs": st.paths.logs.display().to_string(),
            "www": st.paths.www.display().to_string(),
            "phpRuntime": svc.id,
            "mysqlVersion": settings.mysql_version,
            "apachePort": settings.apache_port,
            "mysqlPort": settings.mysql_port,
        });
        let install_dir = svc
            .install_dir
            .as_deref()
            .map(|d| st.paths.root.join(snekbox_core::render_template(d, &vars)))
            .unwrap_or_else(|| st.paths.bin.join(&clean_id));

        let is_phar = svc.format.as_deref() == Some("phar");
        let is_file = svc.format.as_deref() == Some("file");
        let source_url = url.unwrap_or_default().trim().to_string();
        let mut post_warning: Option<String> = None;

        if is_phar {
            let dl_url = if source_url.is_empty() {
                svc.download_url.clone().unwrap_or_default()
            } else {
                source_url
            };
            let dest = if install_dir.extension().map(|e| e.eq_ignore_ascii_case("phar")).unwrap_or(false) {
                install_dir.clone()
            } else {
                install_dir.join("composer.phar")
            };
            let app_clone = app.clone();
            let id_clone = clean_id.clone();
            install_phar(&dl_url, &dest, move |bytes, total| {
                let _ = app_clone.emit(
                    "progress",
                    InstallProgressEvent {
                        id: id_clone.clone(),
                        stage: "download".into(),
                        bytes,
                        total,
                    },
                );
            })
            .await
            .map_err(|e| e.to_string())?;
        } else if is_file {
            let dl_url = if source_url.is_empty() {
                svc.download_url.clone().unwrap_or_default()
            } else {
                source_url
            };
            if install_dir.exists() {
                return Err(format!("Tệp đích đã tồn tại: {}", install_dir.display()));
            }
            if let Some(parent) = install_dir.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let app_clone = app.clone();
            let id_clone = clean_id.clone();
            download_archive(&dl_url, &install_dir, move |bytes, total| {
                let _ = app_clone.emit(
                    "progress",
                    InstallProgressEvent {
                        id: id_clone.clone(),
                        stage: "download".into(),
                        bytes,
                        total,
                    },
                );
            })
            .await
            .map_err(|e| e.to_string())?;
        } else {
            let archive_path: PathBuf = if !source_url.is_empty() {
                let target = st
                    .paths
                    .downloads
                    .join(format!("{}-{}.zip", clean_id, chrono::Utc::now().timestamp_millis()));
                let app_clone = app.clone();
                let id_clone = clean_id.clone();
                download_archive(&source_url, &target, move |bytes, total| {
                    let _ = app_clone.emit(
                        "progress",
                        InstallProgressEvent {
                            id: id_clone.clone(),
                            stage: "download".into(),
                            bytes,
                            total,
                        },
                    );
                })
                .await
                .map_err(|e| e.to_string())?
            } else {
                let picked = app
                    .dialog()
                    .file()
                    .add_filter("ZIP archive", &["zip"])
                    .blocking_pick_file();
                let Some(file_path) = picked else {
                    return Ok(json!({ "cancelled": true }));
                };
                PathBuf::from(file_path.to_string())
            };

            let _ = app.emit(
                "progress",
                InstallProgressEvent {
                    id: clean_id.clone(),
                    stage: "extract".into(),
                    bytes: 0,
                    total: 0,
                },
            );
            let checks = svc
                .check
                .as_ref()
                .map(|c| {
                    let rendered = snekbox_core::render_template(c, &vars);
                    let rel = if let Some(ref raw_dir) = svc.install_dir {
                        let rendered_dir = snekbox_core::render_template(raw_dir, &vars)
                            .trim_end_matches('/')
                            .to_string();
                        rendered
                            .strip_prefix(&format!("{}/", rendered_dir))
                            .map(|s| s.to_string())
                    } else {
                        None
                    };
                    vec![rel.unwrap_or_else(|| {
                        PathBuf::from(&rendered)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or(rendered)
                    })]
                })
                .unwrap_or_default();
            install_zip(&archive_path, &install_dir, svc.zip_root.as_deref(), &checks)
                .map_err(|e| e.to_string())?;
            if let Err(err) = apply_post_install(&svc, &st.paths, &vars).await {
                post_warning = Some(err.to_string());
            }
        }

        let _ = app.emit(
            "progress",
            InstallProgressEvent {
                id: clean_id.clone(),
                stage: "done".into(),
                bytes: 100,
                total: 100,
            },
        );
        let _ = append_activity(
            &st.paths.activity_file(),
            "service",
            "Cài đặt gói",
            &clean_id,
            "ok",
            "",
        );
        let mut out = json!({ "installed": true, "id": clean_id });
        if let Some(warn) = post_warning {
            out["warning"] = Value::String(warn);
        }
        Ok(out)
    }
    .await;

    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(v) => Ok(IpcResponse::ok(v)),
        Err(e) => Ok(IpcResponse::err(e)),
    }
}
