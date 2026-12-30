use crate::AppState;
use chrono::{Duration, Utc};
use snekbox_backup::{
    create_backup, delete_backup, list_backups, load_backup_schedule, preview_restore_backup, restore_backup_checked,
    save_backup_schedule, test_restore_backup, update_backup_schedule, verify_backup, BackupEntry,
    BackupSchedule,
};
use snekbox_core::{IpcResponse, SiteRecord, SnekBoxError};
use snekbox_database::DatabaseClient;
use snekbox_storage::{append_activity, load_sites, JobContext, JobSpec, WorkspacePaths};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

pub(crate) async fn run_backup_job(
    app: AppHandle,
    paths: WorkspacePaths,
    site: SiteRecord,
    client: Option<DatabaseClient>,
    kind: String,
    note: String,
    retention: usize,
    job: JobContext,
) -> snekbox_core::Result<BackupEntry> {
    tauri::async_runtime::spawn_blocking(move || {
        create_backup(&paths, &site, client.as_ref(), &kind, &note, retention, Some(&job.token), |p| {
            let percent = p["percent"].as_u64().unwrap_or(0) as u32;
            let stage = p["stage"].as_str().unwrap_or("");
            let label = p["label"].as_str().unwrap_or("");
            job.set_progress(percent, stage, label);
            let _ = app.emit("backup-progress", p);
        })
    }).await.map_err(|error| SnekBoxError::Process(error.to_string()))?
}

#[tauri::command]
pub fn backup_list(st: State<'_, AppState>) -> IpcResponse<Vec<BackupEntry>> {
    IpcResponse::ok(list_backups(&st.paths))
}

#[tauri::command]
pub async fn backup_create(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<BackupEntry>, String> {
    let settings = st.settings.read().unwrap().clone();
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let site_opt = load_sites(&st.paths, &settings)
        .ok()
        .and_then(|l| l.into_iter().find(|s| s.name == name));
    let Some(site) = site_opt else {
        return Ok(IpcResponse::err(format!("Không tìm thấy dự án \"{}\".", name)));
    };
    let btype = value
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("full")
        .to_string();
    let note = value
        .get("note")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let retention = value
        .get("retention")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(settings.backup_retention as usize);

    let dedupe = format!("backup:{}", site.name);
    let (ctx, deduped) = st.job_queue.begin(JobSpec {
        job_type: "backup".into(),
        project: site.name.clone(),
        label: format!("Sao lưu {} ({})", site.name, btype),
        dedupe_key: dedupe.clone(),
        cancellable: true,
    });
    if deduped {
        return Ok(IpcResponse::err(format!("Dự án \"{}\" đang có tác vụ sao lưu chạy.", site.name)));
    }

    let db_client = if btype != "source" && !site.db_name.is_empty() {
        DatabaseClient::from_workspace(&st.paths, &settings).ok()
    } else {
        None
    };

    let site_name = site.name.clone();
    let res = run_backup_job(app, st.paths.clone(), site, db_client, btype, note, retention, ctx.clone()).await;
    match res {
        Ok(entry) => {
            st.job_queue.finish_ok(&ctx.job_id, &dedupe);
            let _ = append_activity(
                &st.paths.activity_file(),
                "backup",
                &format!("Tạo backup ({})", entry.backup_type),
                &site_name,
                "ok",
                "",
            );
            Ok(IpcResponse::ok(entry))
        }
        Err(e) => {
            st.job_queue
                .finish_err(&ctx.job_id, &dedupe, &e.to_string(), ctx.is_cancelled());
            Ok(IpcResponse::err(e.to_string()))
        }
    }
}

#[tauri::command]
pub fn backup_verify(st: State<'_, AppState>, id: String) -> IpcResponse<Value> {
    IpcResponse::from_result(verify_backup(&st.paths, &id))
}

#[tauri::command]
pub async fn backup_test_restore(
    app: AppHandle,
    st: State<'_, AppState>,
    id: String,
    require_db: Option<bool>,
) -> Result<IpcResponse<Value>, String> {
    let settings = st.settings.read().unwrap().clone();
    let db_client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let app_clone = app.clone();
    Ok(IpcResponse::from_result(test_restore_backup(
        &st.paths,
        &id,
        db_client.as_ref(),
        require_db.unwrap_or(false),
        |p| {
            let _ = app_clone.emit("backup-progress", p);
        },
    )))
}

#[tauri::command]
pub async fn backup_restore_preview(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
    let settings = st.settings.read().unwrap().clone();
    let paths = st.paths.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let client = DatabaseClient::from_workspace(&paths, &settings).ok();
        let field = |key: &str| value[key].as_str().unwrap_or("");
        preview_restore_backup(&paths, &settings, field("id"), field("targetMode"), field("targetName"), client.as_ref())
    }).await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub async fn backup_restore(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
    if !value["preview"].is_object() {
        return Ok(IpcResponse::err("Hãy xem trước đích phục hồi."));
    }
    let settings = st.settings.read().unwrap().clone();
    let services = st.registry.read().unwrap().by_id_map();
    let paths = st.paths.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let client = DatabaseClient::from_workspace(&paths, &settings).ok();
        let field = |key: &str| value[key].as_str().unwrap_or("");
        let restored = restore_backup_checked(
            &paths, &settings, &services, field("id"), field("targetMode"), field("targetName"),
            client.as_ref(), Some(&value["preview"])
        )?;
        let _ = append_activity(
            &paths.activity_file(), "backup", "Phục hồi backup",
            restored["project"].as_str().unwrap_or(field("id")),
            restored["status"].as_str().unwrap_or("failed"), field("targetMode"),
        );
        Ok(restored)
    }).await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub fn backup_delete(st: State<'_, AppState>, id: String) -> IpcResponse<Vec<BackupEntry>> {
    IpcResponse::from_result(delete_backup(&st.paths, &id))
}

#[tauri::command]
pub fn backup_schedule_get(st: State<'_, AppState>) -> IpcResponse<BackupSchedule> {
    IpcResponse::ok(load_backup_schedule(&st.paths.backup_schedule_file()))
}

#[tauri::command]
pub fn backup_schedule_set(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<BackupSchedule> {
    match update_backup_schedule(&st.paths.backup_schedule_file(), &value) {
        Ok(saved) => {
            let _ = app.emit("backup-schedule-update", saved.clone());
            IpcResponse::ok(saved)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub async fn backup_schedule_run_now(
    app: AppHandle,
    st: State<'_, AppState>,
    project: Option<String>,
) -> Result<IpcResponse<Value>, String> {
    let mut schedule = load_backup_schedule(&st.paths.backup_schedule_file());
    let proj_name = project.unwrap_or_default().trim().to_string();
    let targets: Vec<String> = if !proj_name.is_empty() {
        vec![proj_name.clone()]
    } else {
        schedule
            .items
            .iter()
            .filter(|i| i.enabled)
            .map(|i| i.project.clone())
            .collect()
    };
    if targets.is_empty() {
        return Ok(IpcResponse::err("Chưa chọn dự án để sao lưu ngay."));
    }

    let settings = st.settings.read().unwrap().clone();
    let sites = load_sites(&st.paths, &settings).unwrap_or_default();
    let db_client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let mut completed = Vec::new();
    let mut failed = Vec::new();
    let mut deduplicated = false;
    let mut last_job_id = String::new();

    for name in &targets {
        let Some(site) = sites.iter().find(|s| s.name == *name) else {
            failed.push(json!({ "project": name, "error": "Không tìm thấy dự án." }));
            continue;
        };
        let item_idx = schedule.items.iter().position(|i| i.project == *name);
        let btype = item_idx
            .map(|i| schedule.items[i].backup_type.clone())
            .unwrap_or_else(|| "full".into());
        let retention = item_idx
            .map(|i| schedule.items[i].retention)
            .unwrap_or(settings.backup_retention as usize);

        let dedupe = format!("backup:{}", site.name);
        let (ctx, deduped) = st.job_queue.begin(JobSpec {
            job_type: "backup".into(),
            project: site.name.clone(),
            label: format!("Sao lưu {} ({})", site.name, btype),
            dedupe_key: dedupe.clone(),
            cancellable: true,
        });
        last_job_id = ctx.job_id.clone();
        if deduped {
            deduplicated = true;
            continue;
        }
        let client_opt = if btype != "source" && !site.db_name.is_empty() {
            db_client.clone()
        } else {
            None
        };
        let now_iso = Utc::now().to_rfc3339();
        match run_backup_job(
            app.clone(),
            st.paths.clone(),
            site.clone(),
            client_opt,
            btype,
            "Chạy lịch ngay".into(),
            retention,
            ctx.clone(),
        ).await {
            Ok(entry) => {
                st.job_queue.finish_ok(&ctx.job_id, &dedupe);
                if let Some(idx) = item_idx {
                    let hrs = schedule.items[idx].interval_hours as i64;
                    schedule.items[idx].last_run_at = now_iso.clone();
                    schedule.items[idx].last_success_at = now_iso;
                    schedule.items[idx].last_error.clear();
                    schedule.items[idx].last_backup_id = entry.id.clone();
                    schedule.items[idx].next_run_at =
                        (Utc::now() + Duration::hours(hrs)).to_rfc3339();
                }
                completed.push(json!({ "project": name, "jobId": entry.id }));
            }
            Err(e) => {
                let err_str = e.to_string();
                st.job_queue
                    .finish_err(&ctx.job_id, &dedupe, &err_str, ctx.is_cancelled());
                if let Some(idx) = item_idx {
                    schedule.items[idx].last_run_at = now_iso;
                    schedule.items[idx].last_error = err_str.clone();
                }
                failed.push(json!({ "project": name, "error": err_str }));
            }
        }
    }

    if let Ok(saved) = save_backup_schedule(&st.paths.backup_schedule_file(), &schedule) {
        let _ = app.emit("backup-schedule-update", saved);
    }

    Ok(IpcResponse::ok(json!({
        "project": proj_name,
        "jobId": last_job_id,
        "deduplicated": deduplicated,
        "projects": targets,
        "completed": completed,
        "failed": failed
    })))
}
