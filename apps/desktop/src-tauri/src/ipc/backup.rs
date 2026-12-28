use crate::AppState;
use mystack_backup::{
    create_backup, delete_backup, list_backups, load_backup_schedule, restore_backup,
    save_backup_schedule, test_restore_backup, verify_backup, BackupEntry, BackupSchedule,
};
use mystack_core::IpcResponse;
use mystack_database::DatabaseClient;
use mystack_storage::{append_activity, load_sites, JobSpec};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub fn backup_list(st: State<'_, AppState>) -> IpcResponse<Vec<BackupEntry>> {
    IpcResponse::ok(list_backups(&st.paths))
}

#[tauri::command]
pub async fn backup_create(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<BackupEntry> {
    let settings = st.settings.read().unwrap().clone();
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let site_opt = load_sites(&st.paths, &settings)
        .ok()
        .and_then(|l| l.into_iter().find(|s| s.name == name));
    let Some(site) = site_opt else {
        return IpcResponse::err(format!("Không tìm thấy dự án \"{}\".", name));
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

    let dedupe = format!("manual-backup:{}", site.name);
    let (ctx, _) = st.job_queue.begin(JobSpec {
        job_type: "backup".into(),
        project: site.name.clone(),
        label: format!("Sao lưu {} ({})", site.name, btype),
        dedupe_key: dedupe.clone(),
        cancellable: true,
    });

    let db_client = if btype != "source" && !site.db_name.is_empty() {
        DatabaseClient::from_workspace(&st.paths, &settings).ok()
    } else {
        None
    };

    let app_clone = app.clone();
    let res = create_backup(
        &st.paths,
        &site,
        db_client.as_ref(),
        &btype,
        &note,
        retention,
        Some(&ctx.token),
        |p| {
            let pct = p["percent"].as_u64().unwrap_or(0) as u32;
            let stage = p["stage"].as_str().unwrap_or("");
            let msg = p["label"].as_str().unwrap_or("");
            ctx.set_progress(pct, stage, msg);
            let _ = app_clone.emit("backup-progress", p);
        },
    );
    match res {
        Ok(entry) => {
            st.job_queue.finish_ok(&ctx.job_id, &dedupe);
            let _ = append_activity(
                &st.paths.activity_file(),
                "backup",
                &format!("Tạo backup ({})", entry.backup_type),
                &site.name,
                "ok",
                "",
            );
            IpcResponse::ok(entry)
        }
        Err(e) => {
            st.job_queue
                .finish_err(&ctx.job_id, &dedupe, &e.to_string(), ctx.is_cancelled());
            IpcResponse::err(e.to_string())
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
) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let db_client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let app_clone = app.clone();
    IpcResponse::from_result(test_restore_backup(
        &st.paths,
        &id,
        db_client.as_ref(),
        require_db.unwrap_or(false),
        |p| {
            let _ = app_clone.emit("backup-progress", p);
        },
    ))
}

#[tauri::command]
pub async fn backup_restore(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let db_client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let id = value.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let target_mode = value
        .get("targetMode")
        .and_then(|v| v.as_str())
        .unwrap_or("original");
    let target_name = value
        .get("targetName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    IpcResponse::from_result(restore_backup(
        &st.paths,
        &settings,
        &by_id,
        id,
        target_mode,
        target_name,
        db_client.as_ref(),
    ))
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
    let parsed: BackupSchedule = match serde_json::from_value(value) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    match save_backup_schedule(&st.paths.backup_schedule_file(), &parsed) {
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
) -> IpcResponse<Value> {
    let proj_name = project.unwrap_or_default().trim().to_string();
    if !proj_name.is_empty() {
        let val = json!({ "name": proj_name, "type": "full" });
        return match backup_create(app, st, val).await {
            IpcResponse::Ok { data, .. } => IpcResponse::ok(json!({
                "project": proj_name,
                "jobId": data.id,
                "deduplicated": false
            })),
            IpcResponse::Err { error, .. } => IpcResponse::err(error),
        };
    }

    let schedule = load_backup_schedule(&st.paths.backup_schedule_file());
    if schedule.projects.is_empty() {
        return IpcResponse::err("Chưa chọn dự án để sao lưu ngay.");
    }
    let settings = st.settings.read().unwrap().clone();
    let sites = load_sites(&st.paths, &settings).unwrap_or_default();
    let db_client = DatabaseClient::from_workspace(&st.paths, &settings).ok();
    let mut completed = Vec::new();
    let mut failed = Vec::new();
    for name in &schedule.projects {
        let Some(site) = sites.iter().find(|s| s.name == *name) else {
            failed.push(json!({ "project": name, "error": "Không tìm thấy dự án." }));
            continue;
        };
        let dedupe = format!("manual-backup:{}", site.name);
        let (ctx, _) = st.job_queue.begin(JobSpec {
            job_type: "backup".into(),
            project: site.name.clone(),
            label: format!("Sao lưu {} ({})", site.name, schedule.backup_type),
            dedupe_key: dedupe.clone(),
            cancellable: true,
        });
        let client_opt = if schedule.backup_type != "source" && !site.db_name.is_empty() {
            db_client.as_ref()
        } else {
            None
        };
        let app_clone = app.clone();
        match create_backup(
            &st.paths,
            site,
            client_opt,
            &schedule.backup_type,
            "Chạy lịch ngay",
            schedule.retention,
            Some(&ctx.token),
            |p| {
                let pct = p["percent"].as_u64().unwrap_or(0) as u32;
                let stage = p["stage"].as_str().unwrap_or("");
                let msg = p["label"].as_str().unwrap_or("");
                ctx.set_progress(pct, stage, msg);
                let _ = app_clone.emit("backup-progress", p);
            },
        ) {
            Ok(entry) => {
                st.job_queue.finish_ok(&ctx.job_id, &dedupe);
                completed.push(json!({ "project": name, "jobId": entry.id }));
            }
            Err(e) => {
                st.job_queue
                    .finish_err(&ctx.job_id, &dedupe, &e.to_string(), ctx.is_cancelled());
                failed.push(json!({ "project": name, "error": e.to_string() }));
            }
        }
    }
    IpcResponse::ok(json!({
        "projects": schedule.projects,
        "completed": completed,
        "failed": failed
    }))
}
