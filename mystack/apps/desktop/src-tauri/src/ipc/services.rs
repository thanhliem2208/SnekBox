use crate::AppState;
use mystack_core::{valid_service_id, InstallProgressEvent, IpcResponse, ServiceState};
use mystack_services::{
    apply_post_install, download_archive, ensure_apache_deps, install_phar, install_zip,
    is_service_installed,
};
use mystack_storage::{append_activity, logger::read_log_tail};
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
pub async fn start(app: AppHandle, st: State<'_, AppState>, id: String) -> IpcResponse<String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let db_server = st.settings.read().unwrap().database_server.clone();
    if matches!(clean_id.as_str(), "mysql" | "mariadb") && clean_id != db_server {
        return IpcResponse::err("Chọn kiểu máy chủ này trong Cài đặt trước khi chạy.");
    }
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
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
            IpcResponse::ok(s.as_str().to_string())
        }
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub async fn stop(app: AppHandle, st: State<'_, AppState>, id: String) -> IpcResponse<String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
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
            IpcResponse::ok(s.as_str().to_string())
        }
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub async fn restart(app: AppHandle, st: State<'_, AppState>, id: String) -> IpcResponse<String> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let db_server = st.settings.read().unwrap().database_server.clone();
    if matches!(clean_id.as_str(), "mysql" | "mariadb") && clean_id != db_server {
        return IpcResponse::err("Chọn kiểu máy chủ này trong Cài đặt trước khi chạy.");
    }
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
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
        Ok(s) => IpcResponse::ok(s.as_str().to_string()),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub async fn start_all(app: AppHandle, st: State<'_, AppState>) -> IpcResponse<bool> {
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
    }
    st.emit_status(&app);
    let res = run_start_all(&st).await;
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(()) => IpcResponse::ok(true),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub async fn stop_all(app: AppHandle, st: State<'_, AppState>) -> IpcResponse<bool> {
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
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
    IpcResponse::ok(true)
}

#[tauri::command]
pub fn logs(st: State<'_, AppState>, id: String, count: Option<usize>) -> IpcResponse<Vec<String>> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let file = st.paths.service_log_file(&clean_id);
    IpcResponse::ok(read_log_tail(&file, count.unwrap_or(100).clamp(1, 500)))
}

#[tauri::command]
pub fn clear_logs(st: State<'_, AppState>, id: String) -> IpcResponse<bool> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let file = st.paths.service_log_file(&clean_id);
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
) -> IpcResponse<Value> {
    let clean_id = match valid_service_id(&id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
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
        let install_dir = svc
            .install_dir
            .as_deref()
            .map(|d| st.paths.root.join(d))
            .unwrap_or_else(|| st.paths.bin.join(&clean_id));

        let is_phar = svc.format.as_deref() == Some("phar") || svc.format.as_deref() == Some("file");
        let source_url = url.unwrap_or_default().trim().to_string();

        if is_phar {
            let dl_url = if source_url.is_empty() {
                svc.download_url.clone().unwrap_or_default()
            } else {
                source_url
            };
            let dest = install_dir.join("composer.phar");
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
                    vec![PathBuf::from(c)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| c.clone())]
                })
                .unwrap_or_default();
            install_zip(&archive_path, &install_dir, svc.zip_root.as_deref(), &checks)
                .map_err(|e| e.to_string())?;
            let vars = json!({
                "root": st.paths.root.display().to_string(),
                "bin": st.paths.bin.display().to_string(),
                "data": st.paths.data.display().to_string(),
                "runtime": st.paths.runtime.display().to_string(),
                "logs": st.paths.logs.display().to_string(),
                "www": st.paths.www.display().to_string(),
                "phpRuntime": svc.id,
                "apachePort": settings.apache_port,
                "mysqlPort": settings.mysql_port,
            });
            let _ = apply_post_install(&svc, &st.paths, &vars).await;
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
        Ok(json!({ "installed": true, "id": clean_id }))
    }
    .await;

    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(v) => IpcResponse::ok(v),
        Err(e) => IpcResponse::err(e),
    }
}
