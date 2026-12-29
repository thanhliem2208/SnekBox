use crate::AppState;
use serde_json::{json, Value};
use snekbox_config::has_vip_access;
use snekbox_core::IpcResponse;
use snekbox_database::DatabaseClient;
use snekbox_deploy::{
    append_deploy_history, check_remote_database, clear_deploy_backups, compare_project_files,
    create_remote_file, create_remote_folder, delete_remote_entry, deploy_project,
    get_conflict_file_diff, inspect_deploy_conflicts_live, inspect_remote_changes,
    list_deploy_sessions, list_remote_directory, load_deploy_history_with_pending, load_profiles,
    preview_deploy, preview_rollback, read_project_deploy_meta, remove_profile,
    run_pre_deploy_checks, scan_remote_domains, sync_database_to_host_cancellable,
    test_ftp_connection, upsert_profile, verify_deployed_url, DeployProfile,
};
use snekbox_deploy::{
    prepare_rollback, reconcile_deploy, resolve_db_credentials, resolve_ftp_credentials,
};
use snekbox_storage::JobSpec;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

macro_rules! ftp_credentials {
    ($state:expr, $config:expr) => {
        match resolve_ftp_credentials(&$state.paths.deploy_profiles_file(), $config) {
            Ok(config) => config,
            Err(error) => return Ok(IpcResponse::err(error.to_string())),
        }
    };
}

fn ensure_vip(st: &AppState) -> Result<(), String> {
    let settings = st.settings.read().unwrap();
    let cache = st.vip_cache.read().unwrap();
    if has_vip_access(&settings, cache.as_ref()) {
        Ok(())
    } else {
        Err("Tính năng Deploy FTP yêu cầu Key VIP. Vào Cài đặt để nhập Key VIP.".into())
    }
}

#[tauri::command]
pub fn deploy_profiles_list(st: State<'_, AppState>) -> IpcResponse<Vec<DeployProfile>> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::ok(load_profiles(&st.paths.deploy_profiles_file()))
}

#[tauri::command]
pub fn deploy_profiles_save(st: State<'_, AppState>, value: Value) -> IpcResponse<DeployProfile> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::from_result(upsert_profile(&st.paths.deploy_profiles_file(), &value))
}

#[tauri::command]
pub fn deploy_profiles_remove(
    st: State<'_, AppState>,
    id: String,
) -> IpcResponse<Vec<DeployProfile>> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::from_result(remove_profile(&st.paths.deploy_profiles_file(), &id))
}

#[tauri::command]
pub fn deploy_meta(st: State<'_, AppState>, directory: String) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::from_result(read_project_deploy_meta(&PathBuf::from(directory)))
}

#[tauri::command]
pub fn deploy_preview(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let dir = value
        .get("projectDir")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").unwrap_or(&Value::Null);
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    IpcResponse::from_result(preview_deploy(
        &PathBuf::from(dir),
        ftp_cfg,
        &st.paths.deploy_baselines_dir(),
        &opts,
    ))
}

#[tauri::command]
pub fn deploy_precheck(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let dir = value
        .get("projectDir")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    IpcResponse::from_result(run_pre_deploy_checks(
        &PathBuf::from(dir),
        &ftp_cfg,
        &opts,
        &st.paths.deploy_baselines_dir(),
    ))
}

#[tauri::command]
pub fn deploy_compare(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let dir = value
        .get("projectDir")
        .and_then(Value::as_str)
        .unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").unwrap_or(&Value::Null);
    let opts = value.get("options").unwrap_or(&Value::Null);
    IpcResponse::from_result(compare_project_files(
        &PathBuf::from(dir),
        ftp_cfg,
        opts,
        &st.paths.deploy_baselines_dir(),
    ))
}

#[tauri::command]
pub async fn deploy_compare_live(
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let dir = value
        .get("projectDir")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ftp_cfg = ftp_credentials!(st, &value["ftpConfig"]);
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let profile_id = value
        .get("profileId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(IpcResponse::from_result(
        inspect_remote_changes(
            &PathBuf::from(dir),
            &ftp_cfg,
            &opts,
            profile_id,
            &st.paths.deploy_baselines_dir(),
        )
        .await,
    ))
}

#[tauri::command]
pub async fn deploy_inspect_conflicts(
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let dir = value
        .get("projectDir")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ftp_cfg = ftp_credentials!(st, &value["ftpConfig"]);
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let profile_id = value
        .get("profileId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(IpcResponse::from_result(
        inspect_deploy_conflicts_live(
            &PathBuf::from(dir),
            &ftp_cfg,
            &opts,
            profile_id,
            &st.paths.deploy_baselines_dir(),
        )
        .await,
    ))
}

#[tauri::command]
pub fn deploy_conflict_diff(
    st: State<'_, AppState>,
    preview_id: String,
    rel_path: String,
) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::ok(get_conflict_file_diff(&preview_id, &rel_path))
}

#[tauri::command]
pub fn deploy_history(st: State<'_, AppState>) -> IpcResponse<Vec<Value>> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let busy = st.active_deploy_cancel.read().unwrap().is_some();
    IpcResponse::ok(load_deploy_history_with_pending(
        &st.paths.deploy_history_file(),
        &st.paths.deploy_backups_dir(),
        busy,
    ))
}

#[tauri::command]
pub fn deploy_backups_clear(st: State<'_, AppState>) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return IpcResponse::err("Hãy đợi thao tác deploy kết thúc trước khi dọn bản sao.");
    };
    IpcResponse::from_result(clear_deploy_backups(
        &st.paths.deploy_backups_dir(),
        &st.paths.deploy_history_file(),
    ))
}

#[tauri::command]
pub async fn deploy_rollback_preview(
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(error) = ensure_vip(&st) {
        return Ok(IpcResponse::err(error));
    }
    let id = value["deployId"].as_str().unwrap_or("");
    let config = &value["ftpConfig"];
    if config["host"].as_str().is_none_or(str::is_empty) {
        return Ok(IpcResponse::from_result(preview_rollback(
            id,
            &st.paths.deploy_backups_dir(),
        )));
    }
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return Ok(IpcResponse::err("Một thao tác deploy khác đang chạy."));
    };
    let ftp = ftp_credentials!(st, config);
    Ok(IpcResponse::from_result(
        prepare_rollback(id, &ftp, &st.paths.deploy_backups_dir()).await,
    ))
}

#[tauri::command]
pub async fn deploy_rollback(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    deploy_run(app, st, value).await
}

#[tauri::command]
pub async fn deploy_reconcile(
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(error) = ensure_vip(&st) {
        return Ok(IpcResponse::err(error));
    }
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return Ok(IpcResponse::err("Một thao tác deploy khác đang chạy."));
    };
    let id = value["deployId"].as_str().unwrap_or("");
    let ftp = ftp_credentials!(st, &value["ftpConfig"]);
    Ok(IpcResponse::from_result(
        reconcile_deploy(
            id,
            &ftp,
            &st.paths.deploy_backups_dir(),
            &st.paths.deploy_baselines_dir(),
        )
        .await,
    ))
}

#[tauri::command]
pub async fn deploy_verify_url(url: String) -> Result<IpcResponse<Value>, String> {
    Ok(IpcResponse::from_result(verify_deployed_url(&url).await))
}

#[tauri::command]
pub fn deploy_sessions(st: State<'_, AppState>) -> IpcResponse<Vec<Value>> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::ok(list_deploy_sessions(&st.paths.deploy_sessions_dir()))
}

#[tauri::command]
pub fn deploy_abort(st: State<'_, AppState>, preview_id: String) -> IpcResponse<Value> {
    let slot = st.active_deploy_cancel.read().unwrap();
    let aborted = slot.as_ref().is_some_and(|(id, token)| {
        if id != &preview_id {
            return false;
        }
        token.cancel();
        true
    });
    IpcResponse::ok(json!({ "aborted": aborted }))
}

#[tauri::command]
pub async fn deploy_test(
    st: State<'_, AppState>,
    ftp_config: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let ftp_config = ftp_credentials!(st, &ftp_config);
    Ok(IpcResponse::from_result(
        test_ftp_connection(&ftp_config).await,
    ))
}

#[tauri::command]
pub async fn deploy_check_remote_db(
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let ftp_cfg = ftp_credentials!(st, &value["ftpConfig"]);
    let db_cfg = match resolve_db_credentials(
        &st.paths.deploy_profiles_file(),
        &ftp_cfg,
        &value["dbConfig"],
    ) {
        Ok(db_cfg) => db_cfg,
        Err(error) => return Ok(IpcResponse::err(error.to_string())),
    };
    Ok(IpcResponse::from_result(
        check_remote_database(&ftp_cfg, Some(&db_cfg)).await,
    ))
}

#[tauri::command]
pub async fn deploy_remote_list(
    st: State<'_, AppState>,
    ftp_config: Value,
    remote_dir: Option<String>,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let ftp_config = ftp_credentials!(st, &ftp_config);
    Ok(IpcResponse::from_result(
        list_remote_directory(&ftp_config, remote_dir.as_deref().unwrap_or("/")).await,
    ))
}

#[tauri::command]
pub async fn deploy_remote_scan_domains(
    st: State<'_, AppState>,
    ftp_config: Value,
) -> Result<IpcResponse<Vec<String>>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let ftp_config = ftp_credentials!(st, &ftp_config);
    Ok(IpcResponse::from_result(
        scan_remote_domains(&ftp_config).await,
    ))
}

#[tauri::command]
pub async fn deploy_remote_mkdir(
    st: State<'_, AppState>,
    ftp_config: Value,
    parent_dir: String,
    name: String,
) -> Result<IpcResponse<bool>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return Ok(IpcResponse::err("Một thao tác deploy khác đang chạy."));
    };
    let ftp_config = ftp_credentials!(st, &ftp_config);
    Ok(IpcResponse::from_result(
        create_remote_folder(&ftp_config, &parent_dir, &name).await,
    ))
}

#[tauri::command]
pub async fn deploy_remote_mkfile(
    st: State<'_, AppState>,
    ftp_config: Value,
    parent_dir: String,
    name: String,
    content: String,
) -> Result<IpcResponse<bool>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return Ok(IpcResponse::err("Một thao tác deploy khác đang chạy."));
    };
    let ftp_config = ftp_credentials!(st, &ftp_config);
    Ok(IpcResponse::from_result(
        create_remote_file(&ftp_config, &parent_dir, &name, &content).await,
    ))
}

#[tauri::command]
pub async fn deploy_remote_delete(
    st: State<'_, AppState>,
    ftp_config: Value,
    remote_path: String,
    is_directory: bool,
) -> Result<IpcResponse<bool>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return Ok(IpcResponse::err("Một thao tác deploy khác đang chạy."));
    };
    let ftp_config = ftp_credentials!(st, &ftp_config);
    Ok(IpcResponse::from_result(
        delete_remote_entry(&ftp_config, &remote_path, is_directory).await,
    ))
}

#[tauri::command]
pub async fn deploy_run(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let dir = value
        .get("projectDir")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let project_name = PathBuf::from(dir)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".into());
    let ftp_cfg = ftp_credentials!(st, &value["ftpConfig"]);
    let decisions = value
        .get("conflictDecisions")
        .cloned()
        .unwrap_or(Value::Null);
    let Some(preview_id) = decisions["previewId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
    else {
        return Ok(IpcResponse::err(
            "Cần xác nhận danh sách tệp trước khi deploy.",
        ));
    };
    let Ok(_writer) = st.deploy_writer.try_lock() else {
        return Ok(IpcResponse::err("Một thao tác deploy khác đang chạy."));
    };
    let dedupe = "deploy:file-writer".to_string();

    let (ctx, deduped) = st.job_queue.begin(JobSpec {
        job_type: "deploy".into(),
        project: project_name.clone(),
        label: format!("Deploy {}", project_name),
        dedupe_key: dedupe.clone(),
        cancellable: true,
    });
    if deduped {
        return Ok(IpcResponse::err("Dự án này đang được deploy."));
    }
    *st.active_deploy_cancel.write().unwrap() = Some((preview_id.clone(), ctx.token.clone()));

    let app_clone = app.clone();
    let mut last_progress = None::<Instant>;
    let res = deploy_project(
        &PathBuf::from(dir),
        &ftp_cfg,
        decisions,
        &st.paths.deploy_backups_dir(),
        &st.paths.deploy_baselines_dir(),
        &ctx.token,
        |mut p| {
            let pct = p["percent"].as_u64().unwrap_or(0) as u32;
            if pct == 100
                || last_progress.is_none_or(|at| at.elapsed() >= Duration::from_millis(250))
            {
                last_progress = Some(Instant::now());
                let file = p["file"].as_str().unwrap_or("");
                ctx.set_progress(pct, "upload", file);
                p["jobId"] = json!(ctx.job_id);
                p["previewId"] = json!(preview_id);
                let _ = app_clone.emit("deploy-progress", p);
            }
        },
    )
    .await;
    *st.active_deploy_cancel.write().unwrap() = None;

    match res {
        Ok(report) => {
            let mut report = report;
            report["at"] = json!(chrono::Utc::now().to_rfc3339());
            report["project"] = json!(project_name);
            if let Err(error) =
                append_deploy_history(&st.paths.deploy_history_file(), report.clone())
            {
                report["historyError"] = json!(error.to_string());
            }
            let status = report["status"].as_str().unwrap_or("failed");
            if matches!(status, "success" | "no_changes") && report.get("historyError").is_none() {
                st.job_queue.finish_ok(&ctx.job_id, &dedupe);
            } else {
                let detail = report["historyError"].as_str().unwrap_or(status);
                st.job_queue
                    .finish_err(&ctx.job_id, &dedupe, detail, status == "cancelled");
            }
            Ok(IpcResponse::ok(report))
        }
        Err(e) => {
            st.job_queue
                .finish_err(&ctx.job_id, &dedupe, &e.to_string(), ctx.is_cancelled());
            Ok(IpcResponse::err(e.to_string()))
        }
    }
}

#[tauri::command]
pub async fn deploy_sync_db(
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let settings = st.settings.read().unwrap().clone();
    let client = match DatabaseClient::from_workspace(&st.paths, &settings) {
        Ok(c) => c,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let db_name = value
        .get("options")
        .and_then(|o| o.get("localDbName"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let dedupe = format!("deploy-sync-db:{}", db_name);
    let (ctx, existing) = st.job_queue.begin(JobSpec {
        job_type: "deploy_sync_db".into(),
        project: db_name.into(),
        label: format!("Xuất SQL {}", db_name),
        dedupe_key: dedupe.clone(),
        cancellable: true,
    });
    if existing {
        return Ok(IpcResponse::err("Cơ sở dữ liệu này đang được đồng bộ."));
    }
    let result = sync_database_to_host_cancellable(
        &client,
        db_name,
        &st.paths.backup_database_dir(),
        None,
        None,
        ctx.token.clone(),
    )
    .await;
    match &result {
        Ok(_) => st.job_queue.finish_ok(&ctx.job_id, &dedupe),
        Err(error) => {
            st.job_queue
                .finish_err(&ctx.job_id, &dedupe, &error.to_string(), ctx.is_cancelled())
        }
    }
    Ok(IpcResponse::from_result(result))
}
