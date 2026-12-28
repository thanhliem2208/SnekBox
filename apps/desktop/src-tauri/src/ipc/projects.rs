use crate::AppState;
use mystack_backup::list_backups;
use mystack_core::{IpcResponse, ServiceState};
use mystack_database::DatabaseClient;
use mystack_git::get_status as git_status;
use mystack_nasani::inspect_project as nasani_inspect;
use mystack_projects::{
    analyze_project_logs, clone_project, create_launch_session, create_log_cursors,
    discover_project_log_files, get_site_workspace_prefs, inspect_site_php_environment,
    list_parents, list_sources, load_presets, open_file_at_line, open_in_editor, random_key,
    read_env_template, read_project_env, remove_preset, rename_project, reset_launch_session,
    run_composer_command, save_preset, save_workspace_prefs, scaffold_project, write_project_env,
    ProjectPreset, WorkspacePrefs,
};
use mystack_services::{prepare_certificates, set_php_extension, write_vhosts};
use mystack_storage::{
    append_activity, apply_https, clear_site_cache, load_sites, safe_dir_size, set_site,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

fn find_site(st: &AppState, name: &str) -> Result<mystack_core::SiteRecord, String> {
    let settings = st.settings.read().unwrap().clone();
    let list = load_sites(&st.paths, &settings).map_err(|e| e.to_string())?;
    list.into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("Không tìm thấy dự án \"{}\".", name))
}

#[tauri::command]
pub fn scaffold_info(st: State<'_, AppState>) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let parents = list_parents(&st.paths.www);
    let sources = list_sources(
        &st.paths.www,
        &st.paths.www.join("toolv2"),
        &st.paths.sql_samples,
    );
    IpcResponse::ok(json!({
        "www": st.paths.www.display().to_string(),
        "sqlSamplesDir": st.paths.sql_samples.display().to_string(),
        "currentMonth": parents["currentMonth"],
        "parents": parents["parents"],
        "sources": sources,
        "randomKey": random_key(),
        "mysqlPort": settings.mysql_port,
        "apachePort": settings.apache_port,
        "apacheSslPort": settings.apache_ssl_port,
        "httpsAllSites": settings.https_all_sites,
        "tld": settings.tld
    }))
}

#[tauri::command]
pub fn scaffold_env_template(source_path: Option<String>) -> IpcResponse<String> {
    IpcResponse::ok(read_env_template(&source_path.unwrap_or_default()))
}

#[tauri::command]
pub async fn scaffold_create(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Value> {
    if let Err(e) = st.try_begin_busy() {
        return IpcResponse::err(e);
    }
    st.emit_status(&app);
    let res = (|| -> Result<Value, String> {
        let settings = st.settings.read().unwrap().clone();
        let by_id = st.registry.read().unwrap().by_id_map();
        let db_mode = value.get("dbMode").and_then(|v| v.as_str()).unwrap_or("none");
        let db_client = if db_mode != "none" {
            DatabaseClient::from_workspace(&st.paths, &settings).ok()
        } else {
            None
        };
        let mut env_vars = HashMap::new();
        if let Some(obj) = value.get("envVars").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                env_vars.insert(k.clone(), v.as_str().unwrap_or("").to_string());
            }
        }
        let app_clone = app.clone();
        let created = scaffold_project(
            &st.paths.www,
            value.get("parent").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("projectName").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("sourceType").and_then(|v| v.as_str()).unwrap_or("folder"),
            value.get("sourcePath").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("gitUrl").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("speedMode").and_then(|v| v.as_str()).unwrap_or("turbo"),
            value.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false),
            value.get("overwriteDb").and_then(|v| v.as_bool()).unwrap_or(false),
            &env_vars,
            db_client.as_ref(),
            value.get("dbName").and_then(|v| v.as_str()).unwrap_or(""),
            db_mode,
            value.get("sqlFile").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("cloneFromDb").and_then(|v| v.as_str()).unwrap_or(""),
            &st.paths.job_tmp_dir("scaffold"),
            |p| {
                let _ = app_clone.emit("scaffold-progress", p);
            },
        )
        .map_err(|e| e.to_string())?;
        let site_name = created["siteName"].as_str().unwrap_or("");
        let mut patch = json!({ "name": site_name, "enabled": false });
        if let Some(parent) = created["parent"].as_str() {
            if !parent.is_empty() {
                patch["path"] = created["destDir"].clone();
            }
        }
        if let Some(php) = value.get("phpRuntime").and_then(|v| v.as_str()) {
            if !php.is_empty() {
                patch["php"] = Value::String(php.to_string());
            }
        }
        if let Some(https) = value.get("https").and_then(|v| v.as_bool()) {
            patch["https"] = Value::Bool(https);
        }
        let _ = set_site(&st.paths, &settings, &by_id, &patch);
        let list = apply_https(
            load_sites(&st.paths, &settings).map_err(|e| e.to_string())?,
            &settings,
        );
        let _ = prepare_certificates(&st.paths, &list);
        let _ = write_vhosts(&st.paths, &settings, &by_id, None);
        let _ = append_activity(
            &st.paths.activity_file(),
            "scaffold",
            "Tạo nhanh dự án",
            site_name,
            "ok",
            "",
        );
        Ok(json!({ "result": created, "sites": list }))
    })();
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(v) => IpcResponse::ok(v),
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub fn presets_list(st: State<'_, AppState>) -> IpcResponse<Vec<ProjectPreset>> {
    IpcResponse::ok(load_presets(&st.paths.presets_file()))
}

#[tauri::command]
pub fn presets_save(st: State<'_, AppState>, value: Value) -> IpcResponse<ProjectPreset> {
    IpcResponse::from_result(save_preset(&st.paths.presets_file(), &value))
}

#[tauri::command]
pub fn presets_remove(st: State<'_, AppState>, id: String) -> IpcResponse<Vec<ProjectPreset>> {
    IpcResponse::from_result(remove_preset(&st.paths.presets_file(), &id))
}

#[tauri::command]
pub fn project_detail(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let dir = PathBuf::from(&site.directory);
    let env = read_project_env(&dir).unwrap_or(Value::Null);
    let size_bytes = safe_dir_size(&dir, 15_000);
    let git = if site.has_git {
        git_status(&dir).ok()
    } else {
        None
    };
    let nasani = if site.site_type == "nasani" {
        nasani_inspect(&dir).ok()
    } else {
        None
    };
    let backups: Vec<_> = list_backups(&st.paths)
        .into_iter()
        .filter(|b| b.project == site.name)
        .collect();
    let settings = st.settings.read().unwrap().clone();
    let tables = if !site.db_name.is_empty() {
        DatabaseClient::from_workspace(&st.paths, &settings)
            .and_then(|c| c.tables(&site.db_name))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    IpcResponse::ok(json!({
        "site": site,
        "env": env,
        "sizeBytes": size_bytes,
        "gitStatus": git.map(|g| serde_json::to_value(g).unwrap_or(Value::Null)).unwrap_or(json!({ "isRepo": false, "branch": "", "files": [] })),
        "nasaniInfo": nasani,
        "backups": backups,
        "tables": tables
    }))
}

#[tauri::command]
pub fn project_env_read(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(read_project_env(&PathBuf::from(&site.directory)))
}

#[tauri::command]
pub fn project_env_write(
    st: State<'_, AppState>,
    name: String,
    content: String,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    match write_project_env(&PathBuf::from(&site.directory), &content) {
        Ok(res) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "project",
                "Cập nhật .env",
                &site.name,
                "ok",
                "",
            );
            IpcResponse::ok(res)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub async fn project_clone(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let do_db = value.get("cloneDb").and_then(|v| v.as_bool()).unwrap_or(false);
    let client = if do_db {
        DatabaseClient::from_workspace(&st.paths, &settings).ok()
    } else {
        None
    };
    let res = clone_project(
        &st.paths,
        &settings,
        &by_id,
        value.get("sourceName").and_then(|v| v.as_str()).unwrap_or(""),
        value.get("targetName").and_then(|v| v.as_str()).unwrap_or(""),
        value.get("targetParent").and_then(|v| v.as_str()).unwrap_or(""),
        do_db,
        value.get("speedMode").and_then(|v| v.as_str()).unwrap_or("turbo"),
        client.as_ref(),
    );
    st.emit_status(&app);
    IpcResponse::from_result(res)
}

#[tauri::command]
pub async fn project_rename(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let res = rename_project(
        &st.paths,
        &settings,
        &by_id,
        value.get("oldName").and_then(|v| v.as_str()).unwrap_or(""),
        value.get("newName").and_then(|v| v.as_str()).unwrap_or(""),
        value
            .get("renameFolder")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    );
    st.emit_status(&app);
    IpcResponse::from_result(res)
}

#[tauri::command]
pub async fn project_composer(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
    args: Option<Vec<String>>,
) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let cmd_args = args.unwrap_or_else(|| vec!["install".into()]);
    let res = run_composer_command(&st.paths, &settings, &by_id, &name, &cmd_args, |chunk| {
        let _ = app.emit(
            "scaffold-progress",
            json!({
                "stage": "composer",
                "label": chunk.trim().chars().take(140).collect::<String>(),
                "percent": 95
            }),
        );
    });
    IpcResponse::from_result(res)
}

#[tauri::command]
pub fn project_mark_opened(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let patch = json!({
        "name": name,
        "lastOpenedAt": chrono::Utc::now().to_rfc3339()
    });
    match set_site(&st.paths, &settings, &by_id, &patch) {
        Ok(list) => IpcResponse::ok(serde_json::to_value(list).unwrap_or(Value::Null)),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn project_bulk_action(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Vec<Value>> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let names: Vec<String> = value
        .get("names")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let action = value.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let php = value.get("php").and_then(|v| v.as_str()).unwrap_or("");
    let mut results = Vec::new();
    for name in &names {
        let out = match action {
            "clearCache" => find_site(&st, name)
                .and_then(|s| clear_site_cache(&PathBuf::from(&s.directory)).map_err(|e| e.to_string()))
                .map(|(d, f)| json!({ "name": name, "clearedDirs": d, "removedFiles": f })),
            "enable" => set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "enabled": true }))
                .map(|_| json!({ "name": name, "ok": true }))
                .map_err(|e| e.to_string()),
            "disable" => set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "enabled": false }))
                .map(|_| json!({ "name": name, "ok": true }))
                .map_err(|e| e.to_string()),
            "archive" => set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "archived": true }))
                .map(|_| json!({ "name": name, "ok": true }))
                .map_err(|e| e.to_string()),
            "unarchive" => set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "archived": false }))
                .map(|_| json!({ "name": name, "ok": true }))
                .map_err(|e| e.to_string()),
            "setPhp" if !php.is_empty() => {
                set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "php": php }))
                    .map(|_| json!({ "name": name, "ok": true }))
                    .map_err(|e| e.to_string())
            }
            _ => Ok(json!({ "name": name, "ok": false })),
        };
        match out {
            Ok(v) => results.push(v),
            Err(e) => results.push(json!({ "name": name, "ok": false, "error": e })),
        }
    }
    st.emit_status(&app);
    IpcResponse::ok(results)
}

#[tauri::command]
pub fn project_php_env_inspect(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    IpcResponse::from_result(inspect_site_php_environment(&st.paths, &settings, &by_id, &site))
}

#[tauri::command]
pub fn project_php_env_enable_ext(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    if value.get("confirmed").and_then(|v| v.as_bool()) != Some(true) {
        return IpcResponse::err("Cần xác nhận trước khi sửa file php.ini dùng chung.");
    }
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let ext = value.get("extension").and_then(|v| v.as_str()).unwrap_or("");
    let site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let php_id = value
        .get("phpId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&site.php);
    let php_dir = by_id
        .get(php_id)
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| st.paths.root.join(d))
        .unwrap_or_else(|| st.paths.bin.join("php").join(php_id));
    if let Err(e) = set_php_extension(&php_dir, ext, true) {
        return IpcResponse::err(e.to_string());
    }
    IpcResponse::from_result(inspect_site_php_environment(&st.paths, &settings, &by_id, &site))
}

#[tauri::command]
pub fn project_workspace_prefs_get(
    st: State<'_, AppState>,
    name: String,
) -> IpcResponse<WorkspacePrefs> {
    IpcResponse::ok(get_site_workspace_prefs(&st.paths.workspace_prefs_file(), &name))
}

#[tauri::command]
pub fn project_workspace_prefs_set(
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<WorkspacePrefs> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let prefs = value.get("prefs").cloned().unwrap_or(json!({}));
    let as_default = value
        .get("saveAsDefault")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    IpcResponse::from_result(save_workspace_prefs(
        &st.paths.workspace_prefs_file(),
        name,
        &prefs,
        as_default,
    ))
}

#[tauri::command]
pub async fn project_workspace_start(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Value> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    let prefs: WorkspacePrefs = value
        .get("prefs")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_else(|| get_site_workspace_prefs(&st.paths.workspace_prefs_file(), name));

    let req_session_id = value
        .get("sessionId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut session = if !req_session_id.is_empty() {
        st.launch_sessions
            .lock()
            .await
            .get(req_session_id)
            .cloned()
            .unwrap_or_else(|| create_launch_session(name))
    } else {
        create_launch_session(name)
    };
    session.status = "running".into();
    session.failed_step = None;
    session.error = None;

    let use_https = settings.https_all_sites || site.https;
    let scheme = if use_https { "https" } else { "http" };
    let port = if use_https {
        settings.apache_ssl_port
    } else {
        settings.apache_port
    };
    let base_url = if (scheme == "http" && port == 80) || (scheme == "https" && port == 443) {
        format!("{}://{}", scheme, site.host)
    } else {
        format!("{}://{}:{}", scheme, site.host, port)
    };

    let mut steps: Vec<(&str, bool)> = Vec::new();
    steps.push(("start_database", prefs.start_database));
    steps.push(("open_editor", prefs.open_editor));
    steps.push(("open_url", prefs.open_url));
    steps.push(("open_admin", prefs.open_admin));
    steps.push((
        "open_terminal",
        prefs.open_terminal && prefs.terminal_mode == "external",
    ));

    let mut failed = false;
    for (step, enabled) in steps {
        if !enabled || session.completed_steps.iter().any(|s| s == step) {
            continue;
        }
        let step_res: Result<(), String> = match step {
            "start_database" => {
                let db_id = settings.database_server.clone();
                let mut mgr = st.manager.lock().await;
                if mgr.state(&db_id) == ServiceState::Running {
                    Ok(())
                } else {
                    mgr.start(&db_id, &settings)
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
            }
            "open_editor" => open_in_editor(&PathBuf::from(&site.directory), &settings)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            "open_url" => app
                .opener()
                .open_url(format!("{}/", base_url), None::<&str>)
                .map_err(|e| e.to_string()),
            "open_admin" => app
                .opener()
                .open_url(format!("{}/admin", base_url), None::<&str>)
                .map_err(|e| e.to_string()),
            "open_terminal" => {
                #[cfg(target_os = "windows")]
                let r = std::process::Command::new("cmd.exe")
                    .args([
                        "/c",
                        "start",
                        "cmd.exe",
                        "/K",
                        &format!("cd /d \"{}\"", site.directory),
                    ])
                    .spawn();
                #[cfg(not(target_os = "windows"))]
                let r = std::process::Command::new("sh")
                    .args(["-c", &format!("cd '{}'", site.directory)])
                    .spawn();
                r.map(|_| ()).map_err(|e| e.to_string())
            }
            _ => Ok(()),
        };
        match step_res {
            Ok(()) => {
                session.completed_steps.push(step.to_string());
                if step == "start_database" {
                    st.track_active_processes();
                    st.emit_status(&app);
                }
            }
            Err(err) => {
                session.status = "failed".into();
                session.failed_step = Some(step.to_string());
                session.error = Some(err);
                failed = true;
                break;
            }
        }
    }

    if !failed {
        session.status = "done".into();
    }
    let out = serde_json::to_value(&session).unwrap_or_else(|_| json!({ "status": session.status }));
    st.launch_sessions
        .lock()
        .await
        .insert(session.session_id.clone(), session);
    IpcResponse::ok(out)
}

#[tauri::command]
pub async fn project_workspace_reset(
    st: State<'_, AppState>,
    session_id: String,
) -> IpcResponse<bool> {
    let mut guard = st.launch_sessions.lock().await;
    IpcResponse::from_result(reset_launch_session(&mut guard, &session_id))
}

#[tauri::command]
pub fn project_logs_snapshot(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let files = discover_project_log_files(&st.paths, &site);
    let cursors = create_log_cursors(&files);
    IpcResponse::ok(json!({
        "siteName": site.name,
        "cursors": cursors,
        "capturedAt": chrono::Utc::now().to_rfc3339()
    }))
}

#[tauri::command]
pub fn project_logs_read(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let mode = value.get("mode").and_then(|v| v.as_str()).unwrap_or("recent");
    let site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let cursors = value
        .get("cursors")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    IpcResponse::from_result(analyze_project_logs(&st.paths, &site, cursors.as_ref(), mode))
}

#[tauri::command]
pub fn project_logs_open_location(st: State<'_, AppState>, value: Value) -> IpcResponse<bool> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let file_path = value.get("filePath").and_then(|v| v.as_str()).unwrap_or("");
    let line = value.get("line").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
    let column = value.get("column").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let settings = st.settings.read().unwrap().clone();
    IpcResponse::from_result(open_file_at_line(
        &PathBuf::from(&site.directory),
        file_path,
        line,
        column,
        &settings,
    ))
}
