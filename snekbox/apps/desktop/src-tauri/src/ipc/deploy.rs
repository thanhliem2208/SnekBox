use crate::AppState;
use snekbox_config::has_vip_access;
use snekbox_core::IpcResponse;
use snekbox_database::DatabaseClient;
use snekbox_deploy::{
    append_deploy_history, check_remote_database, clear_deploy_backups, collect_upload_files,
    compare_local_remote, create_remote_file, create_remote_folder, delete_remote_entry,
    deploy_project, filter_by_quick_mode, get_conflict_file_diff, inspect_deploy_conflicts_live,
    inspect_remote_changes, list_deploy_sessions, list_remote_directory, load_deploy_history,
    load_profiles, preview_deploy, preview_rollback, read_project_deploy_meta, remove_profile,
    rollback_deploy, run_pre_deploy_checks, scan_remote_domains, sync_database_to_host,
    test_ftp_connection, upsert_profile, verify_deployed_url, DeployProfile,
};
use snekbox_storage::JobSpec;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};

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
pub fn deploy_profiles_save(
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<DeployProfile> {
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
    let dir = value.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let profile_id = value.get("profileId").and_then(|v| v.as_str()).unwrap_or("");
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    IpcResponse::from_result(preview_deploy(
        &PathBuf::from(dir),
        profile_id,
        &st.paths.deploy_manifests_dir(),
        &opts,
    ))
}

#[tauri::command]
pub fn deploy_precheck(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let dir = value.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let quick = value.get("quickMode").and_then(|v| v.as_str()).unwrap_or("full");
    let files = collect_upload_files(&PathBuf::from(dir), &opts)
        .map(|f| filter_by_quick_mode(f, quick))
        .unwrap_or_default();
    IpcResponse::ok(run_pre_deploy_checks(&PathBuf::from(dir), &ftp_cfg, &files))
}

#[tauri::command]
pub fn deploy_compare(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let dir = value.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let quick = value.get("quickMode").and_then(|v| v.as_str()).unwrap_or("full");
    let files = match collect_upload_files(&PathBuf::from(dir), &opts) {
        Ok(f) => filter_by_quick_mode(f, quick),
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    IpcResponse::ok(compare_local_remote(&files, &HashMap::new()))
}

#[tauri::command]
pub async fn deploy_compare_live(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let dir = value.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let profile_id = value.get("profileId").and_then(|v| v.as_str()).unwrap_or("");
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
    let dir = value.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let profile_id = value.get("profileId").and_then(|v| v.as_str()).unwrap_or("");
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
    IpcResponse::ok(load_deploy_history(&st.paths.deploy_history_file()))
}

#[tauri::command]
pub fn deploy_backups_clear(st: State<'_, AppState>) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    IpcResponse::from_result(clear_deploy_backups(
        &st.paths.deploy_backups_dir(),
        &st.paths.deploy_history_file(),
    ))
}

#[tauri::command]
pub fn deploy_rollback_preview(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if let Err(e) = ensure_vip(&st) {
        return IpcResponse::err(e);
    }
    let deploy_id = value.get("deployId").and_then(|v| v.as_str()).unwrap_or("");
    IpcResponse::from_result(preview_rollback(deploy_id, &st.paths.deploy_backups_dir()))
}

#[tauri::command]
pub async fn deploy_rollback(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let deploy_id = value.get("deployId").and_then(|v| v.as_str()).unwrap_or("");
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    Ok(IpcResponse::from_result(
        rollback_deploy(
            deploy_id,
            &ftp_cfg,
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
pub fn deploy_abort(st: State<'_, AppState>) -> IpcResponse<Value> {
    let mut slot = st.active_deploy_cancel.write().unwrap();
    if let Some(tok) = slot.take() {
        tok.cancel();
        IpcResponse::ok(json!({ "aborted": true }))
    } else {
        IpcResponse::ok(json!({ "aborted": false }))
    }
}

#[tauri::command]
pub async fn deploy_test(st: State<'_, AppState>, ftp_config: Value) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    Ok(IpcResponse::from_result(test_ftp_connection(&ftp_config).await))
}

#[tauri::command]
pub async fn deploy_check_remote_db(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = ensure_vip(&st) {
        return Ok(IpcResponse::err(e));
    }
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    let db_cfg = value.get("dbConfig");
    Ok(IpcResponse::from_result(check_remote_database(&ftp_cfg, db_cfg).await))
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
    Ok(IpcResponse::from_result(scan_remote_domains(&ftp_config).await))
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
    Ok(IpcResponse::from_result(create_remote_folder(&ftp_config, &parent_dir, &name).await))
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
    Ok(IpcResponse::from_result(create_remote_file(&ftp_config, &parent_dir, &name, &content).await))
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
    Ok(IpcResponse::from_result(delete_remote_entry(&ftp_config, &remote_path, is_directory).await))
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
    let dir = value.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let project_name = PathBuf::from(dir)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".into());
    let ftp_cfg = value.get("ftpConfig").cloned().unwrap_or(json!({}));
    let opts = value.get("options").cloned().unwrap_or(json!({}));
    let profile_id = value.get("profileId").and_then(|v| v.as_str()).unwrap_or("");
    let dedupe = format!("deploy:{}", project_name);

    let (ctx, _) = st.job_queue.begin(JobSpec {
        job_type: "deploy".into(),
        project: project_name.clone(),
        label: format!("Deploy {}", project_name),
        dedupe_key: dedupe.clone(),
        cancellable: true,
    });
    *st.active_deploy_cancel.write().unwrap() = Some(ctx.token.clone());

    let app_clone = app.clone();
    let res = deploy_project(
        &PathBuf::from(dir),
        &ftp_cfg,
        &opts,
        &st.paths.deploy_backups_dir(),
        &st.paths.deploy_baselines_dir(),
        &st.paths.deploy_manifests_dir(),
        profile_id,
        Some(&ctx.token),
        |p| {
            let pct = p["percent"].as_u64().unwrap_or(0) as u32;
            let file = p["file"].as_str().unwrap_or("");
            ctx.set_progress(pct, "upload", file);
            let _ = app_clone.emit("deploy-progress", p);
        },
    )
    .await;
    *st.active_deploy_cancel.write().unwrap() = None;

    match res {
        Ok(report) => {
            st.job_queue.finish_ok(&ctx.job_id, &dedupe);
            let _ = append_deploy_history(&st.paths.deploy_history_file(), report.clone());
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
pub async fn deploy_sync_db(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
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
    let ftp_cfg = value.get("ftpConfig");
    let db_cfg = value.get("dbConfig");
    Ok(IpcResponse::from_result(
        sync_database_to_host(
            &client,
            db_name,
            &st.paths.backup_database_dir(),
            ftp_cfg,
            db_cfg,
        )
        .await,
    ))
}
