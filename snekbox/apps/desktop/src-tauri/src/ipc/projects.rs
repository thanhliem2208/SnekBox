use crate::AppState;
use snekbox_backup::list_backups;
use snekbox_core::{IpcResponse, ServiceState};
use snekbox_database::DatabaseClient;
use snekbox_git::get_status as git_status;
use snekbox_nasani::inspect_project as nasani_inspect;
use snekbox_projects::{
    analyze_project_logs, clone_project, create_launch_session, create_log_cursors,
    discover_project_log_files, get_site_workspace_prefs, inspect_site_php_environment,
    list_parents, list_sources, load_presets, open_file_at_line, open_in_editor, random_key,
    read_env_template, read_project_env, remove_preset, rename_project, reset_launch_session,
    run_composer_command, save_preset, save_workspace_prefs, scaffold_destination, scaffold_project, write_project_env,
    LaunchSession, ProjectPreset, WorkspacePrefs,
};
use snekbox_services::{
    ensure_apache_deps, get_port_conflicts, is_service_installed, prepare_certificates,
    set_php_extension, write_vhosts,
};
use snekbox_storage::{
    append_activity, apply_https, clear_site_cache, load_sites, safe_dir_size, set_site,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

fn find_site(st: &AppState, name: &str) -> Result<snekbox_core::SiteRecord, String> {
    let settings = st.settings.read().unwrap().clone();
    let list = load_sites(&st.paths, &settings).map_err(|e| e.to_string())?;
    list.into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("Không tìm thấy dự án \"{}\".", name))
}

fn resolve_scaffold_root(path: &std::path::Path) -> snekbox_core::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(snekbox_core::SnekBoxError::Validation("Cần chọn đường dẫn tuyệt đối.".into()));
    }
    let root = path.canonicalize()?;
    if !root.is_dir() {
        return Err(snekbox_core::SnekBoxError::Validation("Hãy chọn một thư mục.".into()));
    }
    if cfg!(windows) {
        let display = root.to_string_lossy();
        if let Some(unc) = display.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{}", unc)));
        }
        if let Some(drive) = display.strip_prefix(r"\\?\") {
            if drive.as_bytes().get(1) == Some(&b':') {
                return Ok(PathBuf::from(drive));
            }
        }
    }
    Ok(root)
}

#[tauri::command]
pub fn scaffold_info(st: State<'_, AppState>, destination_root: Option<String>, source_root: Option<String>) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let www = destination_root.map(PathBuf::from).unwrap_or_else(|| st.paths.www.clone());
    let source = source_root.map(PathBuf::from).unwrap_or_else(|| www.clone());
    let www = match resolve_scaffold_root(&www) {
        Ok(path) => path,
        Err(err) => return IpcResponse::err(format!("Không đọc được {}. {}", www.display(), err)),
    };
    let source = match resolve_scaffold_root(&source) {
        Ok(path) => path,
        Err(err) => return IpcResponse::err(format!("Không đọc được {}. {}", source.display(), err)),
    };
    let parents = match list_parents(&www) {
        Ok(parents) => parents,
        Err(err) => return IpcResponse::err(format!("Không đọc được {}. {}", www.display(), err)),
    };
    if let Err(err) = std::fs::read_dir(&source) {
        return IpcResponse::err(format!("Không đọc được {}. {}", source.display(), err));
    }
    let sources = list_sources(
        &source,
        &source.join("toolv2"),
        &st.paths.sql_samples,
    );
    IpcResponse::ok(json!({
        "www": www.display().to_string(),
        "sourceRoot": source.display().to_string(),
        "externalRoot": www.canonicalize().ok() != st.paths.www.canonicalize().ok(),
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
pub fn scaffold_preview(
    destination_root: String,
    parent_mode: String,
    parent: String,
    project_name: String,
) -> IpcResponse<String> {
    IpcResponse::from_result(
        resolve_scaffold_root(&PathBuf::from(destination_root))
            .and_then(|root| scaffold_destination(&root, &parent_mode, &parent, &project_name))
            .map(|path| path.display().to_string()),
    )
}

#[tauri::command]
pub fn scaffold_env_template(source_path: Option<String>) -> IpcResponse<String> {
    IpcResponse::from_result(read_env_template(&source_path.unwrap_or_default()))
}

#[tauri::command]
pub async fn scaffold_create(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    st.emit_status(&app);
    let prepared = (|| -> Result<(Value, Value), String> {
        let settings = st.settings.read().unwrap().clone();
        let by_id = st.registry.read().unwrap().by_id_map();
        let string = |key| value.get(key).and_then(Value::as_str).unwrap_or("");
        let www = value.get("destinationRoot").and_then(Value::as_str).map(PathBuf::from)
            .unwrap_or_else(|| st.paths.www.clone());
        let www = resolve_scaffold_root(&www).map_err(|e| e.to_string())?;
        let project_name = string("projectName");
        let parent = string("parent");
        let parent_mode = value.get("parentMode").and_then(Value::as_str).unwrap_or_else(|| {
            if parent.is_empty() {
                "root"
            } else if www.join(snekbox_projects::normalize_parent_name(parent)).is_dir() {
                "existing"
            } else {
                "new"
            }
        });
        let destination = scaffold_destination(&www, parent_mode, parent, project_name)
            .map_err(|e| e.to_string())?;
        if (value.get("destinationRoot").is_some() || value.get("expectedDestination").is_some())
            && destination != PathBuf::from(string("expectedDestination"))
        {
            return Err("Đường dẫn đích đã thay đổi. Hãy kiểm tra lại.".into());
        }
        let access_mode = value.get("accessMode").and_then(Value::as_str).unwrap_or("path");
        if !matches!(access_mode, "path" | "vhost") {
            return Err("Kiểu đường dẫn không hợp lệ.".into());
        }
        if access_mode == "path" && www.canonicalize().ok() != st.paths.www.canonicalize().ok() {
            return Err("Hãy dùng domain ảo cho dự án nằm ngoài gốc SnekBox.".into());
        }
        let site_name = snekbox_core::normalize_site_name(project_name);
        let existing_destination = destination.canonicalize().ok();
        if load_sites(&st.paths, &settings).map_err(|e| e.to_string())?.iter().any(|site| {
            site.name == site_name && (existing_destination.is_none()
                || PathBuf::from(&site.directory).canonicalize().ok() != existing_destination)
        }) {
            return Err(format!("Domain của {} đã dùng cho thư mục khác.", site_name));
        }
        let php: &str = if access_mode == "path" || string("phpRuntime").is_empty() {
            &settings.php_runtime
        } else {
            string("phpRuntime")
        };
        if !by_id.get(php).is_some_and(|service| {
            service.is_php() && is_service_installed(service, &settings, &st.paths.root)
        })
        {
            return Err("Chọn phiên bản PHP đã cài đặt trước khi tạo dự án.".into());
        }
        let source_type = value.get("sourceType").and_then(Value::as_str).unwrap_or("folder");
        if source_type == "folder" {
            if let Some(path) = value.get("sourceRoot").and_then(Value::as_str) {
                let source_root = resolve_scaffold_root(&PathBuf::from(path)).map_err(|e| e.to_string())?;
                let source = resolve_scaffold_root(&PathBuf::from(string("sourcePath"))).map_err(|e| e.to_string())?;
                if !source.starts_with(source_root) {
                    return Err("Thư mục nguồn đã thay đổi. Hãy quét lại gốc nguồn.".into());
                }
            }
        }
        let db_mode = value.get("dbMode").and_then(|v| v.as_str()).unwrap_or("none");
        let db_client = if db_mode != "none" {
            Some(DatabaseClient::from_workspace(&st.paths, &settings).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let mut env_vars = HashMap::new();
        if let Some(obj) = value.get("envVars").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                env_vars.insert(k.clone(), v.as_str().unwrap_or("").to_string());
            }
        }
        if db_mode == "none" {
            env_vars.remove("dbDatabase");
            env_vars.remove("DB_DATABASE");
        }
        let app_clone = app.clone();
        let created = scaffold_project(
            &www,
            parent_mode,
            parent,
            project_name,
            source_type,
            value.get("sourcePath").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("gitUrl").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("speedMode").and_then(|v| v.as_str()).unwrap_or("turbo"),
            value.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(false),
            value.get("overwriteDb").and_then(|v| v.as_bool()).unwrap_or(false),
            &env_vars,
            db_client.as_ref(),
            if db_mode == "none" { "" } else { string("dbName") },
            db_mode,
            value.get("sqlFile").and_then(|v| v.as_str()).unwrap_or(""),
            value.get("cloneFromDb").and_then(|v| v.as_str()).unwrap_or(""),
            &st.paths.job_tmp_dir("scaffold"),
            &st.paths.backups.join("database/scaffold"),
            |p| {
                let _ = app_clone.emit("scaffold-progress", p);
            },
        )
        .map_err(|e| e.to_string())?;
        let mut patch = json!({
            "name": created["siteName"],
            "enabled": access_mode == "vhost",
            "path": created["destDir"],
            "php": php
        });
        if db_mode != "none" {
            patch["dbName"] = created["dbName"].clone();
        }
        if let Some(https) = value.get("https").and_then(|v| v.as_bool()) {
            patch["https"] = Value::Bool(https);
        }
        Ok((created, patch))
    })();
    let res = match prepared {
        Ok((created, patch)) => {
            let reply = super::sites::set_site(app.clone(), st.clone(), patch.clone()).await;
            let (sites, error) = match reply {
                Ok(IpcResponse::Ok { data, .. }) => (Some(data), None),
                Ok(IpcResponse::Err { error, .. }) => (None, Some(error)),
                Err(error) => (None, Some(error)),
            };
            let _ = append_activity(
                &st.paths.activity_file(),
                "scaffold",
                "Tạo nhanh dự án",
                created["siteName"].as_str().unwrap_or(""),
                if error.is_some() { "warning" } else { "ok" },
                error.as_deref().unwrap_or(""),
            );
            Ok(json!({ "result": created, "sites": sites, "siteError": error, "sitePatch": patch }))
        }
        Err(error) => Err(error),
    };
    st.end_busy();
    st.emit_status(&app);
    match res {
        Ok(v) => Ok(IpcResponse::ok(v)),
        Err(e) => Ok(IpcResponse::err(e)),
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
) -> Result<IpcResponse<Value>, String> {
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
    if let Ok(ref v) = res {
        let target = v["siteName"].as_str().unwrap_or("");
        let _ = append_activity(
            &st.paths.activity_file(),
            "project",
            "Nhân bản dự án",
            target,
            "ok",
            "",
        );
    }
    st.emit_status(&app);
    Ok(IpcResponse::from_result(res))
}

#[tauri::command]
pub async fn project_rename(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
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
    if let Ok(ref v) = res {
        let target = v["newName"].as_str().unwrap_or("");
        let _ = append_activity(
            &st.paths.activity_file(),
            "project",
            "Đổi tên dự án",
            target,
            "ok",
            "",
        );
    }
    st.emit_status(&app);
    Ok(IpcResponse::from_result(res))
}

#[tauri::command]
pub async fn project_composer(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
    args: Option<Vec<String>>,
) -> Result<IpcResponse<Value>, String> {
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
    Ok(IpcResponse::from_result(res))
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
    if matches!(action, "enable" | "disable" | "setPhp") {
        if let Ok(list) = load_sites(&st.paths, &settings) {
            let with_https = apply_https(list, &settings);
            let _ = prepare_certificates(&st.paths, &with_https);
            let _ = write_vhosts(&st.paths, &settings, &by_id, None);
        }
    }
    let _ = append_activity(
        &st.paths.activity_file(),
        "project",
        &format!("Thao tác hàng loạt ({})", action),
        &format!("{} dự án", names.len()),
        "ok",
        "",
    );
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
pub async fn project_php_env_enable_ext(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if value.get("confirmed").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(IpcResponse::err("Cần xác nhận trước khi sửa file php.ini dùng chung."));
    }
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let ext = value.get("extension").and_then(|v| v.as_str()).unwrap_or("");
    let site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let php_id = value
        .get("phpId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&site.php)
        .to_string();
    let php_dir = by_id
        .get(&php_id)
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| st.paths.root.join(d))
        .unwrap_or_else(|| st.paths.bin.join("php").join(&php_id));
    if let Err(e) = set_php_extension(&php_dir, ext, true) {
        return Ok(IpcResponse::err(e.to_string()));
    }
    let mut mgr = st.manager.lock().await;
    if mgr.state("apache") == ServiceState::Running {
        let _ = mgr.restart("apache", &settings).await;
        drop(mgr);
        st.track_active_processes();
        st.emit_status(&app);
    } else {
        drop(mgr);
    }
    let _ = append_activity(
        &st.paths.activity_file(),
        "php",
        "Bật extension PHP",
        &format!("{}: {}", php_id, ext),
        "ok",
        "",
    );
    Ok(IpcResponse::from_result(inspect_site_php_environment(&st.paths, &settings, &by_id, &site)))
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

fn take_workspace_retry(sessions: &mut HashMap<String, LaunchSession>, session_id: &str, site: &str) -> Option<LaunchSession> {
    let cutoff = chrono::Utc::now() - chrono::Duration::minutes(30);
    sessions.retain(|_, entry| chrono::DateTime::parse_from_rfc3339(&entry.created_at)
        .is_ok_and(|created| created.with_timezone(&chrono::Utc) >= cutoff));
    if sessions.get(session_id).is_some_and(|entry| entry.site_name == site) {
        sessions.remove(session_id)
    } else {
        None
    }
}

fn remember_workspace_failure(sessions: &mut HashMap<String, LaunchSession>, session: LaunchSession) {
    if sessions.len() >= 32 {
        if let Some(oldest) = sessions.values().min_by(|a, b| a.created_at.cmp(&b.created_at))
            .map(|session| session.session_id.clone())
        {
            sessions.remove(&oldest);
        }
    }
    sessions.insert(session.session_id.clone(), session);
}

#[tauri::command]
pub async fn project_workspace_start(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let mut site = match find_site(&st, name) {
        Ok(s) => s,
        Err(e) => return Ok(IpcResponse::err(e)),
    };
    if let Err(e) = st.try_begin_busy() {
        return Ok(IpcResponse::err(e));
    }
    let settings = st.settings.read().unwrap().clone();
    let registry = st.registry.read().unwrap().clone();
    let by_id = registry.by_id_map();

    let save_as_default = value
        .get("saveAsDefault")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let skip_env_check = value
        .get("skipEnvCheck")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let prefs: WorkspacePrefs = if let Some(raw_prefs) = value.get("prefs") {
        save_workspace_prefs(
            &st.paths.workspace_prefs_file(),
            name,
            raw_prefs,
            save_as_default,
        )
        .unwrap_or_else(|_| {
            serde_json::from_value(raw_prefs.clone()).unwrap_or_default()
        })
    } else {
        get_site_workspace_prefs(&st.paths.workspace_prefs_file(), name)
    };

    let req_session_id = value
        .get("sessionId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut session = {
        let mut sessions = st.launch_sessions.lock().await;
        take_workspace_retry(&mut sessions, req_session_id, name)
            .unwrap_or_else(|| create_launch_session(name))
    };
    session.status = "running".into();
    session.failed_step = None;
    session.error = None;
    session.steps.clear();
    session.ui_actions.clear();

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

    let db_id = settings.database_server.clone();
    let apache_installed = by_id
        .get("apache")
        .map(|m| is_service_installed(m, &settings, &st.paths.root))
        .unwrap_or(false);
    let db_installed = by_id
        .get(&db_id)
        .map(|m| is_service_installed(m, &settings, &st.paths.root))
        .unwrap_or(false);

    let plan: Vec<(&str, &str, bool)> = vec![
        ("env_check", "Kiểm tra môi trường PHP", !skip_env_check),
        ("site_enable", "Bật dự án & vhost", !site.enabled),
        ("service_apache", "Khởi động Apache", apache_installed),
        (
            "start_database",
            "Khởi động Database",
            prefs.start_database && !site.db_name.is_empty() && db_installed,
        ),
        ("open_editor", "Mở Editor", prefs.open_editor),
        ("open_terminal", "Mở Terminal", prefs.open_terminal),
        ("open_url", "Mở Website", prefs.open_url),
        (
            "open_admin",
            "Mở trang quản trị",
            prefs.open_admin && !site.admin_path.trim().is_empty(),
        ),
    ];

    let mut failed = false;
    for (step_id, label, enabled) in plan {
        if !enabled {
            continue;
        }
        if session.completed_steps.iter().any(|s| s == step_id) {
            session.steps.push(json!({
                "id": step_id,
                "label": label,
                "status": "done",
                "detail": "Đã hoàn tất trước đó",
                "error": "",
                "remediation": Value::Null
            }));
            continue;
        }
        let step_res: Result<(String, Value), (String, Value)> = match step_id {
            "env_check" => match inspect_site_php_environment(&st.paths, &settings, &by_id, &site) {
                Ok(report) => {
                    session.env_report = Some(report.clone());
                    if report["ok"].as_bool() == Some(true) {
                        Ok(("Tương thích".into(), Value::Null))
                    } else {
                        let count = report["issues"]
                            .as_array()
                            .map(|a| a.len())
                            .unwrap_or(0);
                        Err((
                            format!("Phát hiện {} vấn đề môi trường PHP.", count),
                            json!({ "type": "php_env", "envReport": report }),
                        ))
                    }
                }
                Err(e) => Err((e.to_string(), Value::Null)),
            },
            "site_enable" => {
                let patch = json!({ "name": site.name, "enabled": true });
                match set_site(&st.paths, &settings, &by_id, &patch) {
                    Ok(list) => {
                        let with_https = apply_https(list, &settings);
                        let _ = prepare_certificates(&st.paths, &with_https)
                            .and_then(|certs| write_vhosts(&st.paths, &settings, &by_id, Some(&certs)));
                        site.enabled = true;
                        Ok(("Đã bật".into(), Value::Null))
                    }
                    Err(e) => Err((e.to_string(), Value::Null)),
                }
            }
            "service_apache" => {
                let already_running = st.manager.lock().await.state("apache") == ServiceState::Running;
                if already_running {
                    Ok(("Đang chạy".into(), Value::Null))
                } else if let Err(e) = ensure_apache_deps(&st.paths, &settings, &registry) {
                    Err((e.to_string(), Value::Null))
                } else {
                    let mut mgr = st.manager.lock().await;
                    match mgr.start("apache", &settings).await {
                        Ok(_) => {
                            drop(mgr);
                            st.track_active_processes();
                            st.emit_status(&app);
                            Ok(("Đã khởi động".into(), Value::Null))
                        }
                        Err(e) => {
                            drop(mgr);
                            let busy_ports = get_port_conflicts(&[
                                settings.apache_port,
                                settings.apache_ssl_port,
                            ]);
                            Err((
                                e.to_string(),
                                json!({ "busyPorts": busy_ports }),
                            ))
                        }
                    }
                }
            }
            "start_database" => {
                let already_running = st.manager.lock().await.state(&db_id) == ServiceState::Running;
                if already_running {
                    Ok(("Đang chạy".into(), Value::Null))
                } else {
                    let mut mgr = st.manager.lock().await;
                    match mgr.start(&db_id, &settings).await {
                        Ok(_) => {
                            drop(mgr);
                            st.track_active_processes();
                            st.emit_status(&app);
                            Ok(("Đã khởi động".into(), Value::Null))
                        }
                        Err(e) => {
                            drop(mgr);
                            let busy_ports = get_port_conflicts(&[settings.mysql_port]);
                            Err((
                                e.to_string(),
                                json!({ "busyPorts": busy_ports }),
                            ))
                        }
                    }
                }
            }
            "open_editor" => open_in_editor(&PathBuf::from(&site.directory), &settings)
                .map(|_| ("Đã mở".into(), Value::Null))
                .map_err(|e| (e.to_string(), Value::Null)),
            "open_terminal" => {
                if prefs.terminal_mode == "external" {
                    snekbox_terminal::open_external_terminal(&st.paths, &settings, &by_id, &site.name)
                        .map(|_| ("Đã mở ngoài".into(), Value::Null))
                        .map_err(|e| (e.to_string(), Value::Null))
                } else {
                    session.ui_actions.push(json!({
                        "type": "open_integrated_terminal",
                        "siteName": site.name,
                        "phpId": site.php
                    }));
                    Ok(("Mở terminal tích hợp".into(), Value::Null))
                }
            }
            "open_url" => app
                .opener()
                .open_url(format!("{}/", base_url), None::<&str>)
                .map(|_| ("Đã mở".into(), Value::Null))
                .map_err(|e| (e.to_string(), Value::Null)),
            "open_admin" => {
                let admin_path = if site.admin_path.starts_with('/') {
                    site.admin_path.clone()
                } else {
                    format!("/{}", site.admin_path)
                };
                app.opener()
                    .open_url(format!("{}{}", base_url, admin_path), None::<&str>)
                    .map(|_| ("Đã mở".into(), Value::Null))
                    .map_err(|e| (e.to_string(), Value::Null))
            }
            _ => Ok(("Xong".into(), Value::Null)),
        };

        match step_res {
            Ok((detail, remediation)) => {
                session.completed_steps.push(step_id.to_string());
                session.steps.push(json!({
                    "id": step_id,
                    "label": label,
                    "status": "done",
                    "detail": detail,
                    "error": "",
                    "remediation": remediation
                }));
            }
            Err((err, remediation)) => {
                session.status = "failed".into();
                session.failed_step = Some(step_id.to_string());
                session.error = Some(err.clone());
                session.steps.push(json!({
                    "id": step_id,
                    "label": label,
                    "status": "failed",
                    "detail": "Lỗi",
                    "error": err,
                    "remediation": remediation
                }));
                failed = true;
                break;
            }
        }
    }

    if !failed {
        session.status = "done".into();
        let _ = set_site(
            &st.paths,
            &settings,
            &by_id,
            &json!({ "name": site.name, "lastOpenedAt": chrono::Utc::now().to_rfc3339() }),
        );
        let _ = append_activity(
            &st.paths.activity_file(),
            "workspace",
            "Mở không gian làm việc",
            &site.name,
            "ok",
            "",
        );
    }

    let out = serde_json::to_value(&session).unwrap_or_else(|_| json!({ "status": session.status }));
    if failed {
        let mut sessions = st.launch_sessions.lock().await;
        remember_workspace_failure(&mut sessions, session);
    }
    st.end_busy();
    st.emit_status(&app);
    Ok(IpcResponse::ok(out))
}

#[tauri::command]
pub async fn project_workspace_reset(
    st: State<'_, AppState>,
    session_id: String,
) -> Result<IpcResponse<bool>, String> {
    let mut guard = st.launch_sessions.lock().await;
    Ok(IpcResponse::from_result(reset_launch_session(&mut guard, &session_id)))
}

#[cfg(test)]
mod workspace_session_tests {
    use super::*;

    #[test]
    fn retries_are_bounded_expire_and_belong_to_the_original_site() {
        let mut sessions = HashMap::new();
        let mut expired = create_launch_session("expired");
        expired.created_at = (chrono::Utc::now() - chrono::Duration::minutes(31)).to_rfc3339();
        let expired_id = expired.session_id.clone();
        remember_workspace_failure(&mut sessions, expired);
        assert!(take_workspace_retry(&mut sessions, &expired_id, "expired").is_none());
        assert!(sessions.is_empty());

        for _ in 0..100 {
            remember_workspace_failure(&mut sessions, create_launch_session("shop"));
        }
        assert_eq!(sessions.len(), 32);
        let retry_id = sessions.keys().next().unwrap().clone();
        assert!(take_workspace_retry(&mut sessions, &retry_id, "another-shop").is_none());
        assert_eq!(sessions.len(), 32);
        assert!(take_workspace_retry(&mut sessions, &retry_id, "shop").is_some());
        assert_eq!(sessions.len(), 31);
    }
}

#[tauri::command]
pub async fn project_logs_snapshot(app: AppHandle, name: String) -> Result<IpcResponse<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        let sites = match st.project_log_sites(true) {
            Ok(sites) => sites,
            Err(error) => return IpcResponse::err(error.to_string()),
        };
        let Some(site) = sites.iter().find(|site| site.name == name) else {
            return IpcResponse::err(format!("Không tìm thấy dự án \"{}\".", name));
        };
        let files = discover_project_log_files(&st.paths, site);
        IpcResponse::ok(json!({
            "siteName": site.name,
            "cursors": create_log_cursors(&files),
            "capturedAt": chrono::Utc::now().to_rfc3339()
        }))
    }).await.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn project_logs_read(app: AppHandle, value: Value) -> Result<IpcResponse<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<AppState>();
        let name = value.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let mode = value.get("mode").and_then(|v| v.as_str()).unwrap_or("recent");
        let refresh = mode != "since" || value.get("refresh").and_then(Value::as_bool).unwrap_or(false);
        let all_sites = match st.project_log_sites(refresh) {
            Ok(sites) => sites,
            Err(error) => return IpcResponse::err(error.to_string()),
        };
        let Some(site) = all_sites.iter().find(|s| s.name == name) else {
            return IpcResponse::err(format!("Không tìm thấy dự án \"{}\".", name));
        };
        let cursors = value.get("cursors").and_then(|v| serde_json::from_value(v.clone()).ok());
        let result = analyze_project_logs(&st.paths, site, &all_sites, cursors.as_ref(), mode);
        if let Ok(data) = &result {
            snekbox_storage::performance::record_project_log_payload(data);
        }
        IpcResponse::from_result(result)
    }).await.map_err(|error| error.to_string())
}

#[tauri::command]
pub fn project_logs_open_location(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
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
