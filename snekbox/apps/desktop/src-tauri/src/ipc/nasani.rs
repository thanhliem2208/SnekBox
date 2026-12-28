use crate::AppState;
use snekbox_core::IpcResponse;
use snekbox_database::DatabaseClient;
use snekbox_nasani::{
    apply_nasani_fixes, apply_record_fixes, check_nasani_compatibility, clean_unused_uploads,
    clear_thumbs, compare_validation_reports, execute_multi_language, format_comparison_report,
    format_validation_report, inspect_project, list_databases, list_type_configs,
    list_validation_reports, load_validation_report, preview_nasani_fixes, preview_record_fixes,
    read_type_config, save_validation_report, scan_language_fields, switch_domain,
    sync_config_app_langs, validate_project, write_type_config,
};
use snekbox_storage::{load_sites, write_text_atomic};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

fn find_site(st: &AppState, name: &str) -> Result<snekbox_core::SiteRecord, String> {
    let settings = st.settings.read().unwrap().clone();
    load_sites(&st.paths, &settings)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("Không tìm thấy dự án \"{}\".", name))
}

#[tauri::command]
pub fn nasani_inspect(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    match find_site(&st, &name) {
        Ok(site) => IpcResponse::from_result(inspect_project(&PathBuf::from(&site.directory))),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn nasani_clear_thumbs(
    st: State<'_, AppState>,
    name: String,
    subfolder: Option<String>,
) -> IpcResponse<Value> {
    match find_site(&st, &name) {
        Ok(site) => IpcResponse::from_result(clear_thumbs(
            &PathBuf::from(&site.directory),
            subfolder.as_deref().unwrap_or(""),
        )),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn nasani_switch_domain(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let mode = value.get("mode").and_then(|v| v.as_str()).unwrap_or("local");
    let url = value.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let site_path = value.get("sitePath").and_then(|v| v.as_str()).unwrap_or("/");
    match find_site(&st, name) {
        Ok(site) => IpcResponse::from_result(switch_domain(
            &PathBuf::from(&site.directory),
            mode,
            url,
            site_path,
        )),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn nasani_configs_list(st: State<'_, AppState>, name: String) -> IpcResponse<Vec<Value>> {
    match find_site(&st, &name) {
        Ok(site) => IpcResponse::from_result(list_type_configs(&PathBuf::from(&site.directory))),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn nasani_configs_read(
    st: State<'_, AppState>,
    name: String,
    file: String,
) -> IpcResponse<Value> {
    match find_site(&st, &name) {
        Ok(site) => IpcResponse::from_result(read_type_config(&PathBuf::from(&site.directory), &file)),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn nasani_configs_write(
    st: State<'_, AppState>,
    name: String,
    file: String,
    content: String,
) -> IpcResponse<Value> {
    match find_site(&st, &name) {
        Ok(site) => IpcResponse::from_result(write_type_config(
            &PathBuf::from(&site.directory),
            &file,
            &content,
        )),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn nasani_validate(
    st: State<'_, AppState>,
    name: String,
    db_name: Option<String>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    let client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let target_db = db_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| site.db_name.clone());
    match validate_project(
        &PathBuf::from(&site.directory),
        client.as_ref(),
        &target_db,
        &site.name,
    ) {
        Ok(report) => {
            let _ = save_validation_report(&st.paths.nasani_reports_dir(), &report);
            IpcResponse::ok(report)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn nasani_batch_prepare(
    st: State<'_, AppState>,
    names: Option<Vec<String>>,
) -> IpcResponse<Vec<Value>> {
    let settings = st.settings.read().unwrap().clone();
    let all = load_sites(&st.paths, &settings).unwrap_or_default();
    let filtered: Vec<_> = match names {
        Some(list) if !list.is_empty() => all.into_iter().filter(|s| list.contains(&s.name)).collect(),
        _ => all,
    };
    IpcResponse::ok(filtered.iter().map(check_nasani_compatibility).collect())
}

#[tauri::command]
pub async fn nasani_batch_start(
    app: AppHandle,
    st: State<'_, AppState>,
    names: Option<Vec<String>>,
) -> Result<IpcResponse<Value>, String> {
    let settings = st.settings.read().unwrap().clone();
    let all = load_sites(&st.paths, &settings).unwrap_or_default();
    let targets: Vec<_> = match names {
        Some(list) if !list.is_empty() => all.into_iter().filter(|s| list.contains(&s.name)).collect(),
        _ => all,
    };
    st.nasani_batch_stop.store(false, Ordering::SeqCst);
    let client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let total = targets.len().max(1);
    let mut results = Vec::new();
    for (idx, site) in targets.iter().enumerate() {
        if st.nasani_batch_stop.load(Ordering::SeqCst) {
            break;
        }
        if let Ok(rep) = validate_project(
            &PathBuf::from(&site.directory),
            client.as_ref(),
            &site.db_name,
            &site.name,
        ) {
            let _ = save_validation_report(&st.paths.nasani_reports_dir(), &rep);
            results.push(rep);
        }
        let _ = app.emit(
            "nasani-batch-progress",
            json!({
                "completedCount": idx + 1,
                "total": targets.len(),
                "percent": ((idx + 1) * 100) / total,
                "currentProject": site.name
            }),
        );
    }
    let snapshot = json!({
        "status": if st.nasani_batch_stop.load(Ordering::SeqCst) { "stopped" } else { "completed" },
        "completedCount": results.len(),
        "total": targets.len(),
        "items": results
    });
    *st.nasani_batch_status.write().unwrap() = Some(snapshot.clone());
    Ok(IpcResponse::ok(snapshot))
}

#[tauri::command]
pub fn nasani_batch_stop(st: State<'_, AppState>) -> IpcResponse<Value> {
    st.nasani_batch_stop.store(true, Ordering::SeqCst);
    IpcResponse::ok(json!({ "stopping": true }))
}

#[tauri::command]
pub fn nasani_batch_status(st: State<'_, AppState>) -> IpcResponse<Option<Value>> {
    IpcResponse::ok(st.nasani_batch_status.read().unwrap().clone())
}

#[tauri::command]
pub fn nasani_reports_list(st: State<'_, AppState>, filter: Option<Value>) -> IpcResponse<Vec<Value>> {
    let project = filter
        .as_ref()
        .and_then(|f| f.get("project"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let limit = filter
        .as_ref()
        .and_then(|f| f.get("limit"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(100);
    IpcResponse::ok(list_validation_reports(&st.paths.nasani_reports_dir(), project, limit))
}

#[tauri::command]
pub fn nasani_reports_get(st: State<'_, AppState>, scan_id: String) -> IpcResponse<Value> {
    IpcResponse::from_result(load_validation_report(&st.paths.nasani_reports_dir(), &scan_id))
}

#[tauri::command]
pub fn nasani_reports_compare(
    st: State<'_, AppState>,
    base_scan_id: String,
    target_scan_id: String,
) -> IpcResponse<Value> {
    let dir = st.paths.nasani_reports_dir();
    let base = match load_validation_report(&dir, &base_scan_id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let target = match load_validation_report(&dir, &target_scan_id) {
        Ok(v) => v,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    IpcResponse::ok(compare_validation_reports(&base, &target))
}

#[tauri::command]
pub fn nasani_fix_preview(
    st: State<'_, AppState>,
    name: String,
    db_name: Option<String>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    let client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let target_db = db_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| site.db_name.clone());
    match validate_project(
        &PathBuf::from(&site.directory),
        client.as_ref(),
        &target_db,
        &site.name,
    ) {
        Ok(report) => {
            let fixes = preview_nasani_fixes(&report);
            IpcResponse::ok(json!({ "report": report, "fixes": fixes }))
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn nasani_fix_preview_records(st: State<'_, AppState>, payload: Value) -> IpcResponse<Value> {
    let mut reports = Vec::new();
    if let Some(rep) = payload.get("report") {
        reports.push(rep.clone());
    } else if let Some(ids) = payload.get("scanIds").and_then(|v| v.as_array()) {
        let dir = st.paths.nasani_reports_dir();
        for id in ids {
            if let Some(s) = id.as_str() {
                if let Ok(r) = load_validation_report(&dir, s) {
                    reports.push(r);
                }
            }
        }
    }
    IpcResponse::ok(preview_record_fixes(&reports))
}

#[tauri::command]
pub fn nasani_fix_apply(
    st: State<'_, AppState>,
    name: String,
    db_name: Option<String>,
    fix_ids: Vec<String>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let target_db = db_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| site.db_name.clone());
    IpcResponse::from_result(apply_nasani_fixes(
        &PathBuf::from(&site.directory),
        &client,
        &target_db,
        &fix_ids,
        &st.paths.backup_database_dir(),
    ))
}

#[tauri::command]
pub fn nasani_fix_apply_records(st: State<'_, AppState>, payload: Value) -> IpcResponse<Value> {
    let records = payload
        .get("records")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let settings = st.settings.read().unwrap().clone();
    let client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    IpcResponse::from_result(apply_record_fixes(
        client.as_ref(),
        &records,
        &st.paths.backup_database_dir(),
    ))
}

#[tauri::command]
pub fn nasani_clean_uploads(
    st: State<'_, AppState>,
    name: String,
    files: Vec<String>,
    db_coverage: Option<Value>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let locked = db_coverage
        .as_ref()
        .and_then(|c| c.get("cleanupUploadsLocked"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let reason = db_coverage
        .as_ref()
        .and_then(|c| c.get("cleanupUploadsLockReason"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    IpcResponse::from_result(clean_unused_uploads(
        &PathBuf::from(&site.directory),
        &files,
        locked,
        reason,
    ))
}

#[tauri::command]
pub async fn nasani_export_report(
    app: AppHandle,
    st: State<'_, AppState>,
    report: Option<Value>,
    format: Option<String>,
    diff: Option<Value>,
) -> Result<IpcResponse<Option<Value>>, String> {
    let fmt = if format.as_deref() == Some("json") {
        "json"
    } else {
        "markdown"
    };
    let ext = if fmt == "json" { "json" } else { "md" };
    let picked = app
        .dialog()
        .file()
        .set_directory(&st.paths.reports)
        .set_file_name(format!("nasani-report-{}.{}", chrono::Utc::now().timestamp_millis(), ext))
        .add_filter(fmt, &[ext])
        .blocking_save_file();
    let Some(target) = picked else {
        return Ok(IpcResponse::ok(None));
    };
    let text = if let Some(d) = diff {
        format_comparison_report(&d, fmt)
    } else {
        format_validation_report(&report.unwrap_or(json!({})), fmt)
    };
    match write_text_atomic(&PathBuf::from(target.to_string()), &text, false) {
        Ok(()) => Ok(IpcResponse::ok(Some(json!({ "filePath": target.to_string() })))),
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub fn nasani_seed_run(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let sql_file = value.get("sqlFile").and_then(|v| v.as_str()).unwrap_or("");
    let site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let target_db = value
        .get("dbName")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&site.db_name);
    if target_db.is_empty() {
        return IpcResponse::err("Dự án chưa liên kết database.");
    }
    let raw_sql_path = PathBuf::from(sql_file);
    let sql_path = if raw_sql_path.is_absolute() && raw_sql_path.exists() {
        match snekbox_database::validate_sql_file(sql_file) {
            Ok(p) => p,
            Err(e) => return IpcResponse::err(e.to_string()),
        }
    } else {
        st.paths
            .sql_samples
            .join(raw_sql_path.file_name().unwrap_or_default())
    };
    if !sql_path.exists() {
        return IpcResponse::err("Không tìm thấy file SQL mẫu.");
    }
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    match client.restore(target_db, &sql_path, |_, _| {}) {
        Ok(_) => IpcResponse::ok(json!({ "database": target_db, "sqlFile": sql_file })),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn multilang_databases(st: State<'_, AppState>, _conn: Option<Value>) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    IpcResponse::from_result(list_databases(&client).map(|mut v| {
        if let Some(obj) = v.as_object_mut() {
            obj.insert("defaultPort".into(), json!(settings.mysql_port));
        }
        v
    }))
}

#[tauri::command]
pub fn multilang_scan(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let db = value.get("database").and_then(|v| v.as_str()).unwrap_or("");
    let src_lang = value
        .get("sourceLang")
        .and_then(|v| v.as_str())
        .unwrap_or("vi");
    let fallback = st.paths.sql_samples.join("database_null.sql");
    IpcResponse::from_result(scan_language_fields(client.as_ref(), db, src_lang, Some(&fallback)))
}

#[tauri::command]
pub fn multilang_execute(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let db = value.get("database").and_then(|v| v.as_str()).unwrap_or("");
    let src = value.get("sourceLang").and_then(|v| v.as_str()).unwrap_or("vi");
    let dst = value.get("targetLang").and_then(|v| v.as_str()).unwrap_or("en");
    let tables: Vec<String> = value
        .get("selectedTables")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    IpcResponse::from_result(execute_multi_language(&client, db, src, dst, &tables))
}

#[tauri::command]
pub fn multilang_sync_config(value: Value) -> IpcResponse<Value> {
    let dir = value.get("directory").and_then(|v| v.as_str()).unwrap_or("");
    let lang = value.get("targetLang").and_then(|v| v.as_str()).unwrap_or("");
    let label = value.get("label").and_then(|v| v.as_str()).unwrap_or("");
    if dir.trim().is_empty() {
        return IpcResponse::ok(json!({ "updated": false, "reason": "Chưa chọn site." }));
    }
    IpcResponse::from_result(sync_config_app_langs(&PathBuf::from(dir), lang, label))
}
