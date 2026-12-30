use crate::AppState;
use snekbox_core::{IpcResponse, ServiceState};
use snekbox_database::{
    append_db_history, backup_filename, list_db_history, validate_sql_file, DatabaseClient,
    DatabaseSummary, DbHistoryEntry, QueryResult, SchemaCompareResult,
};
use snekbox_storage::append_activity;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

async fn require_db_client(st: &AppState) -> Result<DatabaseClient, String> {
    let settings = st.settings.read().unwrap().clone();
    let running = st.manager.lock().await.state(&settings.database_server) == ServiceState::Running;
    if !running {
        let label = if settings.database_server == "mysql" {
            "MySQL"
        } else {
            "MariaDB"
        };
        return Err(format!("Hãy khởi động {} trước.", label));
    }
    DatabaseClient::from_workspace(&st.paths, &settings).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn databases(st: State<'_, AppState>) -> Result<IpcResponse<Vec<String>>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.list()))
}

#[tauri::command]
pub async fn databases_detailed(st: State<'_, AppState>) -> Result<IpcResponse<Vec<DatabaseSummary>>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.list_detailed()))
}

#[tauri::command]
pub async fn database_exists(st: State<'_, AppState>, name: String) -> Result<IpcResponse<bool>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.exists(&name)))
}

#[tauri::command]
pub async fn create_database(st: State<'_, AppState>, name: String) -> Result<IpcResponse<String>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.create(&name).map(|s| s.trim().to_string())))
}

#[tauri::command]
pub async fn recreate_database(st: State<'_, AppState>, name: String) -> Result<IpcResponse<String>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.begin_write(&name).and_then(|_write| client.recreate(&name)).map(|s| s.trim().to_string())))
}

#[tauri::command]
pub async fn drop_database(
    st: State<'_, AppState>,
    name: String,
    confirmation: String,
) -> Result<IpcResponse<String>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.begin_write(&name).and_then(|_write| client.drop(&name, &confirmation)).map(|s| s.trim().to_string())))
}

#[tauri::command]
pub async fn clone_database(
    app: AppHandle,
    st: State<'_, AppState>,
    source: String,
    target: String,
) -> Result<IpcResponse<Value>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let tmp_dir = st.paths.job_tmp_dir("db-clone");
    let app_clone = app.clone();
    match client.clone_database(&source, &target, &tmp_dir, |stage, bytes, total| {
        let _ = app_clone.emit(
            "database-progress",
            json!({ "operation": "clone", "stage": stage, "bytes": bytes, "total": total }),
        );
    }) {
        Ok(bytes) => {
            append_db_history(
                &st.paths.db_history_file(),
                "clone",
                &format!("{} → {}", source, target),
                "",
                bytes,
                "ok",
                "",
            );
            let _ = append_activity(
                &st.paths.activity_file(),
                "database",
                "Nhân bản DB",
                &format!("{} → {}", source, target),
                "ok",
                "",
            );
            Ok(IpcResponse::ok(json!({ "source": source, "target": target, "bytes": bytes })))
        }
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub async fn export_database(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
    mode: Option<String>,
) -> Result<IpcResponse<Value>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let eff_mode = match mode.as_deref() {
        Some("schema") => "schema",
        Some("data") => "data",
        _ => "both",
    };
    let fname = match backup_filename(&name) {
        Ok(f) => f.replace(".sql", &format!("-{}.sql", eff_mode)),
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let dest = st.paths.backup_database_dir().join(&fname);
    let app_clone = app.clone();
    match client.export_database(&name, &dest, eff_mode, |bytes| {
        let _ = app_clone.emit(
            "database-progress",
            json!({ "operation": "export", "bytes": bytes }),
        );
    }) {
        Ok((file, bytes)) => {
            let rel = file.display().to_string();
            append_db_history(
                &st.paths.db_history_file(),
                &format!("export:{}", eff_mode),
                &name,
                &rel,
                bytes,
                "ok",
                "",
            );
            let _ = append_activity(
                &st.paths.activity_file(),
                "database",
                "Xuất DB",
                &name,
                "ok",
                "",
            );
            Ok(IpcResponse::ok(json!({ "file": rel, "bytes": bytes })))
        }
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub async fn query_database(
    st: State<'_, AppState>,
    name: String,
    sql: String,
    allow_write: Option<bool>,
) -> Result<IpcResponse<QueryResult>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        let write = allow_write.unwrap_or(false);
        let _guard = write.then(|| client.begin_write(&name)).transpose()?;
        client.execute_query(&name, &sql, write, 200)
    }).await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub async fn compare_databases(
    st: State<'_, AppState>,
    db_a: String,
    db_b: String,
) -> Result<IpcResponse<SchemaCompareResult>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.compare_schemas(&db_a, &db_b)))
}

#[tauri::command]
pub async fn replace_domain_preview(
    st: State<'_, AppState>,
    name: String,
    old_domain: String,
    new_domain: String,
) -> Result<IpcResponse<Value>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    Ok(IpcResponse::from_result(client.preview_domain_replace(&name, &old_domain, &new_domain)))
}

#[tauri::command]
pub async fn replace_domain_execute(
    st: State<'_, AppState>,
    name: String,
    old_domain: String,
    new_domain: String,
    preview: Value,
) -> Result<IpcResponse<Value>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let backup_dir = st.paths.backup_database_dir();
    let history_path = st.paths.db_history_file();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let result = client.replace_domain(&name, &old_domain, &new_domain, &preview, &backup_dir);
        append_db_history(
            &history_path, "replace_domain", &name,
            result.as_ref().ok().and_then(|report| report["backupFile"].as_str()).unwrap_or(""),
            0, if result.is_ok() { "ok" } else { "failed" },
            &result.as_ref().err().map(ToString::to_string).unwrap_or_default(),
        );
        result
    }).await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub async fn backup_database(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
) -> Result<IpcResponse<Value>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let fname = match backup_filename(&name) {
        Ok(f) => f,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let dest = st.paths.backup_database_dir().join(fname);
    let app_clone = app.clone();
    match client.backup(&name, &dest, |bytes| {
        let _ = app_clone.emit(
            "database-progress",
            json!({ "operation": "backup", "bytes": bytes }),
        );
    }) {
        Ok((file, bytes)) => {
            let rel = file.display().to_string();
            let _ = append_activity(
                &st.paths.activity_file(),
                "database",
                "Sao lưu DB",
                &name,
                "ok",
                "",
            );
            Ok(IpcResponse::ok(json!({
                "file": rel,
                "bytes": bytes
            })))
        }
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub async fn restore_database(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
) -> Result<IpcResponse<Option<Value>>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let picked = app
        .dialog()
        .file()
        .add_filter("SQL dump", &["sql"])
        .blocking_pick_file();
    let Some(file) = picked else {
        return Ok(IpcResponse::ok(None));
    };
    let path = PathBuf::from(file.to_string());
    let app_clone = app.clone();
    let backup_dir = st.paths.backup_database_dir();
    match client.import_existing(&name, &path, Some(&backup_dir), |bytes, total| {
        let _ = app_clone.emit(
            "database-progress",
            json!({ "operation": "restore", "bytes": bytes, "total": total }),
        );
    }) {
        Ok((_, backup)) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "database",
                "Phục hồi DB",
                &name,
                "ok",
                "",
            );
            Ok(IpcResponse::ok(Some(json!({ "name": name, "safetyBackup": backup }))))
        }
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub async fn restore_database_file(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
    file_path: String,
    backup_first: Option<bool>,
    endpoint: Option<String>,
) -> Result<IpcResponse<Value>, String> {
    let client = match require_db_client(&st).await {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    if endpoint.as_deref().is_some_and(|expected| expected != client.endpoint()) {
        return Ok(IpcResponse::err("Kết nối database đã đổi. Hãy xác nhận lại đích."));
    }
    let sql_file = match validate_sql_file(&file_path) {
        Ok(f) => f,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let backup_dir = st.paths.backup_database_dir();
    let history_path = st.paths.db_history_file();
    let activity_path = st.paths.activity_file();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut last_progress: Option<Instant> = None;
        let imported = client.import_existing(
            &name, &sql_file, backup_first.unwrap_or(true).then_some(backup_dir.as_path()),
            |bytes, total| {
                if bytes == total || last_progress.is_none_or(|time| time.elapsed() >= Duration::from_millis(250)) {
                    last_progress = Some(Instant::now());
                    let _ = app.emit("database-progress", json!({ "operation": "restore", "database": name, "bytes": bytes, "total": total }));
                }
            },
        );
        match imported {
            Ok((bytes, safety_file)) => {
                let display = safety_file.as_ref().map(|file| file.display().to_string()).unwrap_or_default();
                append_db_history(&history_path, "restore", &name, &file_path, bytes, "ok", &display);
                let _ = append_activity(&activity_path, "database", "Phục hồi DB", &name, "ok", "");
                Ok(json!({
                    "name": name,
                    "file": sql_file.file_name().and_then(|file| file.to_str()).unwrap_or_default(),
                    "bytes": bytes,
                    "safetyBackup": display
                }))
            }
            Err(error) => {
                append_db_history(&history_path, "restore", &name, &file_path, 0, "failed", &error.to_string());
                Err(error)
            }
        }
    }).await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub fn database_history(
    st: State<'_, AppState>,
    limit: Option<usize>,
) -> IpcResponse<Vec<DbHistoryEntry>> {
    IpcResponse::ok(list_db_history(&st.paths.db_history_file(), limit.unwrap_or(50)))
}
