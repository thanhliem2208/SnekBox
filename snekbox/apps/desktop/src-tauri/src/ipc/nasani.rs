use crate::AppState;
use snekbox_core::IpcResponse;
use snekbox_database::{append_db_history, DatabaseClient};
use snekbox_nasani::{
    apply_nasani_fixes, apply_record_fixes, check_nasani_compatibility, clean_unused_uploads,
    clear_thumbs, compare_validation_reports, execute_multi_language, preview_multi_language, format_comparison_report,
    format_validation_report, inspect_project, list_databases, list_type_configs,
    list_validation_reports, load_validation_report, preview_nasani_fixes, preview_record_fixes,
    read_type_config, save_validation_report, scan_language_fields, switch_domain,
    sync_config_app_langs, validate_project, write_type_config,
};
use snekbox_storage::{load_sites, write_text_atomic};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, State};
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
pub async fn nasani_seed_run(app: AppHandle, value: Value) -> Result<IpcResponse<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || seed_from_sql(&app.state::<AppState>(), value))
        .await.map_err(|error| error.to_string())
}

fn seed_from_sql(st: &AppState, value: Value) -> IpcResponse<Value> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let sql_file = value.get("sqlFile").and_then(|v| v.as_str()).unwrap_or("");
    let site = match find_site(st, name) {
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
    let sql_path = match snekbox_database::validate_sql_file(&sql_path.to_string_lossy()) {
        Ok(file) => file,
        Err(error) => return IpcResponse::err(error.to_string()),
    };
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    if value["endpoint"].as_str().is_some_and(|expected| expected != client.endpoint()) {
        return IpcResponse::err("Kết nối database đã đổi. Hãy xác nhận lại đích.");
    }
    let result = client.import_existing(target_db, &sql_path, Some(&st.paths.backup_database_dir()), |_, _| {});
    let (bytes, status, detail) = match &result {
        Ok((bytes, backup)) => (*bytes, "ok", backup.as_ref().map(|file| file.display().to_string()).unwrap_or_default()),
        Err(error) => (0, "failed", error.to_string()),
    };
    append_db_history(&st.paths.db_history_file(), "seed", target_db, sql_file, bytes, status, &detail);
    IpcResponse::from_result(result.map(|(_, backup)| json!({
        "database": target_db, "sqlFile": sql_file, "safetyBackup": backup
    })))
}

#[tauri::command]
pub fn multilang_databases(st: State<'_, AppState>) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    IpcResponse::from_result(list_databases(&client).map(|mut v| {
        if let Some(obj) = v.as_object_mut() {
            obj.insert("endpoint".into(), json!(client.endpoint()));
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
    IpcResponse::from_result(scan_language_fields(client.as_ref(), db, src_lang, Some(&fallback)).map(|mut scan| {
        scan["endpoint"] = json!(client.as_ref().map(DatabaseClient::endpoint));
        scan
    }))
}

fn multilang_plan(st: &AppState, client: &DatabaseClient, value: &Value) -> snekbox_core::Result<Value> {
    use snekbox_core::SnekBoxError;
    if value["endpoint"].as_str() != Some(client.endpoint().as_str()) {
        return Err(SnekBoxError::Conflict("Kết nối workspace đã đổi. Hãy quét lại.".into()));
    }
    let field = |key: &str| value[key].as_str().unwrap_or("");
    let tables: Vec<String> = serde_json::from_value(value["selectedTables"].clone())?;
    let mut plan = preview_multi_language(client, field("database"), field("sourceLang"), field("targetLang"), &tables)?;
    if !field("site").is_empty() {
        let site = find_site(st, field("site")).map_err(SnekBoxError::NotFound)?;
        if !site.db_name.eq_ignore_ascii_case(field("database")) {
            return Err(SnekBoxError::Conflict("Dự án được chọn đang dùng database khác.".into()));
        }
        plan["site"] = json!(site.name);
        plan["config"] = json!(PathBuf::from(site.directory).join("config").join("app.php"));
    }
    Ok(plan)
}

#[tauri::command]
pub async fn multilang_preview(app: AppHandle, value: Value) -> Result<IpcResponse<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        let settings = st.settings.read().unwrap().clone();
        IpcResponse::from_result(DatabaseClient::from_workspace(&st.paths, &settings)
            .and_then(|client| multilang_plan(&st, &client, &value)))
    }).await.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn multilang_execute(app: AppHandle, value: Value) -> Result<IpcResponse<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || apply_multilang(&app.state::<AppState>(), value))
        .await.map_err(|error| error.to_string())
}

fn apply_multilang(st: &AppState, value: Value) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let result = (|| -> snekbox_core::Result<Value> {
        let client = DatabaseClient::from_workspace(&st.paths, &settings)?;
        let field = |key: &str| value[key].as_str().unwrap_or("");
        let database = field("database");
        let _write = client.begin_write(database)?;
        let plan = multilang_plan(st, &client, &value)?;
        if plan != value["preview"] {
            return Err(snekbox_core::SnekBoxError::Conflict("Cấu trúc, số dòng hoặc đích đã đổi. Hãy xem trước lại.".into()));
        }
        let has_changes = plan["details"].as_array().into_iter().flatten().any(|item| {
            item["columns"].as_u64().unwrap_or(0) > 0 || item["rows"].as_u64().unwrap_or(0) > 0
        });
        let tables: Vec<String> = serde_json::from_value(value["selectedTables"].clone())?;
        if !has_changes {
            return Ok(json!({ "database": database, "tablesProcessed": tables.len(), "columnsCreated": 0, "rowsUpdated": 0, "logs": ["Các bảng đã chọn không cần ghi thêm."] }));
        }
        let backup = client.safety_backup(database, &st.paths.backup_database_dir())?;
        if multilang_plan(st, &client, &value)? != plan {
            return Err(snekbox_core::SnekBoxError::Conflict("Phạm vi đã đổi trong lúc sao lưu. Hãy xem trước lại.".into()));
        }
        let mut result = execute_multi_language(&client, database, field("sourceLang"), field("targetLang"), &tables)
            .map_err(|error| snekbox_core::SnekBoxError::Service(format!(
                "Đa ngôn ngữ chưa hoàn tất. Dữ liệu có thể đã thay đổi. Bản sao: {}. {error}", backup.display()
            )))?;
        result["safetyBackup"] = json!(backup);
        Ok(result)
    })();
    IpcResponse::from_result(result)
}

#[tauri::command]
pub fn multilang_sync_config(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let site = match find_site(&st, value["site"].as_str().unwrap_or("")) {
        Ok(site) => site,
        Err(error) => return IpcResponse::err(error),
    };
    let path = PathBuf::from(&site.directory).join("config").join("app.php");
    let settings = st.settings.read().unwrap().clone();
    let endpoint = DatabaseClient::from_workspace(&st.paths, &settings).map(|client| client.endpoint()).ok();
    if endpoint.as_deref() != value["endpoint"].as_str()
        || !value["database"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(&site.db_name))
        || value["config"].as_str() != path.to_str()
    {
        return IpcResponse::err("Đích cấu hình đã đổi. Hãy kiểm tra lại dự án.");
    }
    let lang = value["targetLang"].as_str().unwrap_or("");
    let label = value["label"].as_str().unwrap_or("");
    IpcResponse::from_result(sync_config_app_langs(&PathBuf::from(&site.directory), lang, label).and_then(|result| {
        if result["updated"] == true || result["alreadyExists"] == true {
            Ok(result)
        } else {
            Err(snekbox_core::SnekBoxError::Validation(result["reason"].as_str().unwrap_or("Không cập nhật được config/app.php.").into()))
        }
    }))
}
