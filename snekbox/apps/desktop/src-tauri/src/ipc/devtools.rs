use crate::AppState;
use snekbox_assistant::{
    apply_profile as apply_prof, can_use_remote_llm, check_update as run_check_update,
    download_update_installer, export_profile as export_prof, import_profile as import_prof,
    load_ai_config, mask_ai_config, parse_local_plan, preview_profile as preview_prof,
    requires_confirmation, run_remote_agent, save_ai_config, test_llm_config, AiConfig,
};
use snekbox_backup::list_backups;
use snekbox_core::IpcResponse;
use snekbox_database::{backup_filename, DatabaseClient};
use snekbox_git::{
    checkout_branch, clone_repo, commit_changes, create_gitignore, get_branches, get_diff,
    get_log, get_status, is_git_available, pull, push,
};
use snekbox_services::{hosts_block, is_service_installed, sync_hosts, trust_ca};
use snekbox_storage::{
    append_activity, create_site, load_sites, logger::read_log_tail, set_site, storage_overview,
};
use snekbox_terminal::{load_terminal_commands, save_terminal_commands, TerminalCommandsStore};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tokio_util::sync::CancellationToken;

fn find_site(st: &AppState, name: &str) -> Result<snekbox_core::SiteRecord, String> {
    let settings = st.settings.read().unwrap().clone();
    load_sites(&st.paths, &settings)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("Không tìm thấy dự án \"{}\".", name))
}

#[tauri::command]
pub fn term_create(app: AppHandle, st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let id = value.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let site_name = value.get("siteName").and_then(|v| v.as_str()).unwrap_or("");
    let shell_type = value
        .get("shellType")
        .and_then(|v| v.as_str())
        .unwrap_or("powershell");
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let app_out = app.clone();
    let app_exit = app;
    IpcResponse::from_result(st.terminal_hub.create_session(
        id,
        site_name,
        shell_type,
        &st.paths,
        &settings,
        &by_id,
        move |payload| {
            let _ = app_out.emit("terminal-output", payload);
        },
        move |payload| {
            let _ = app_exit.emit("terminal-exit", payload);
        },
    ))
}

#[tauri::command]
pub fn term_write(st: State<'_, AppState>, id: String, data: String) -> IpcResponse<bool> {
    IpcResponse::from_result(st.terminal_hub.write_session(&id, &data))
}

#[tauri::command]
pub fn term_close(st: State<'_, AppState>, id: String) -> IpcResponse<bool> {
    IpcResponse::ok(st.terminal_hub.close_session(&id))
}

#[tauri::command]
pub fn term_commands_get(st: State<'_, AppState>) -> IpcResponse<TerminalCommandsStore> {
    IpcResponse::ok(load_terminal_commands(&st.paths.terminal_commands_file()))
}

#[tauri::command]
pub fn term_commands_save(
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<TerminalCommandsStore> {
    IpcResponse::from_result(save_terminal_commands(
        &st.paths.terminal_commands_file(),
        &value,
    ))
}

#[tauri::command]
pub fn git_status(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let (avail, ver) = is_git_available();
    if !avail {
        return IpcResponse::ok(json!({ "gitAvailable": false, "isRepo": false, "files": [] }));
    }
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    match get_status(&PathBuf::from(&site.directory)) {
        Ok(status) => {
            let mut val = serde_json::to_value(status).unwrap_or(json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("gitAvailable".into(), Value::Bool(true));
                obj.insert("version".into(), Value::String(ver));
            }
            IpcResponse::ok(val)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn git_diff(st: State<'_, AppState>, name: String, file: Option<String>) -> IpcResponse<String> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(get_diff(
        &PathBuf::from(&site.directory),
        file.as_deref().unwrap_or(""),
    ))
}

#[tauri::command]
pub fn git_branches(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(
        get_branches(&PathBuf::from(&site.directory))
            .map(|list| serde_json::to_value(list).unwrap_or(json!([]))),
    )
}

#[tauri::command]
pub fn git_checkout(
    st: State<'_, AppState>,
    name: String,
    branch: String,
    create_new: Option<bool>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(
        checkout_branch(
            &PathBuf::from(&site.directory),
            &branch,
            create_new.unwrap_or(false),
        )
        .map(|s| serde_json::to_value(s).unwrap_or(json!({}))),
    )
}

#[tauri::command]
pub fn git_commit(
    st: State<'_, AppState>,
    name: String,
    message: String,
    files: Option<Vec<String>>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    match commit_changes(
        &PathBuf::from(&site.directory),
        &message,
        &files.unwrap_or_default(),
    ) {
        Ok(val) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "git",
                "Git commit",
                &name,
                "ok",
                "",
            );
            IpcResponse::ok(val)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn git_pull(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(pull(&PathBuf::from(&site.directory)))
}

#[tauri::command]
pub fn git_push(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(push(&PathBuf::from(&site.directory)))
}

#[tauri::command]
pub fn git_log(st: State<'_, AppState>, name: String, limit: Option<usize>) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    IpcResponse::from_result(
        get_log(&PathBuf::from(&site.directory), limit.unwrap_or(30))
            .map(|l| serde_json::to_value(l).unwrap_or(json!([]))),
    )
}

#[tauri::command]
pub fn git_clone(
    app: AppHandle,
    st: State<'_, AppState>,
    url: String,
    folder_name: String,
) -> IpcResponse<Value> {
    let clean: String = folder_name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        return IpcResponse::err("Tên thư mục không hợp lệ.");
    }
    match clone_repo(&url, &st.paths.www.join(&clean)) {
        Ok(val) => {
            let _ = append_activity(
                &st.paths.activity_file(),
                "git",
                "Clone repository",
                &clean,
                "ok",
                "",
            );
            st.emit_status(&app);
            IpcResponse::ok(val)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn git_gitignore(
    st: State<'_, AppState>,
    name: String,
    preset: Option<String>,
) -> IpcResponse<Value> {
    let site = match find_site(&st, &name) {
        Ok(s) => s,
        Err(e) => return IpcResponse::err(e),
    };
    let eff_preset = preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&site.site_type);
    IpcResponse::from_result(create_gitignore(&PathBuf::from(&site.directory), eff_preset))
}

#[tauri::command]
pub fn assistant_config_get(st: State<'_, AppState>) -> IpcResponse<Value> {
    IpcResponse::ok(mask_ai_config(&load_ai_config(&st.paths.ai_config_file())))
}

#[tauri::command]
pub fn assistant_config_set(st: State<'_, AppState>, value: Value) -> IpcResponse<Value> {
    let file = st.paths.ai_config_file();
    let prev = load_ai_config(&file);
    let api_key = if value.get("clearKey").and_then(|v| v.as_bool()) == Some(true) {
        String::new()
    } else if let Some(k) = value.get("apiKey").and_then(|v| v.as_str()) {
        if !k.trim().is_empty() {
            k.trim().to_string()
        } else {
            prev.api_key
        }
    } else {
        prev.api_key
    };
    let next = AiConfig {
        provider: value
            .get("provider")
            .and_then(|v| v.as_str())
            .unwrap_or(&prev.provider)
            .to_string(),
        api_key,
        model: value
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or(&prev.model)
            .to_string(),
        base_url: value
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or(&prev.base_url)
            .to_string(),
    };
    match save_ai_config(&file, &next) {
        Ok(saved) => IpcResponse::ok(mask_ai_config(&saved)),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub async fn assistant_config_test(st: State<'_, AppState>, value: Value) -> Result<IpcResponse<Value>, String> {
    let prev = load_ai_config(&st.paths.ai_config_file());
    let cfg = AiConfig {
        provider: value
            .get("provider")
            .and_then(|v| v.as_str())
            .unwrap_or(&prev.provider)
            .to_string(),
        api_key: value
            .get("apiKey")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&prev.api_key)
            .to_string(),
        model: value
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or(&prev.model)
            .to_string(),
        base_url: value
            .get("baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or(&prev.base_url)
            .to_string(),
    };
    Ok(IpcResponse::from_result(test_llm_config(&cfg).await))
}

#[tauri::command]
pub fn assistant_abort(st: State<'_, AppState>) -> IpcResponse<bool> {
    let mut slot = st.active_assistant_cancel.write().unwrap();
    if let Some(tok) = slot.take() {
        tok.cancel();
        IpcResponse::ok(true)
    } else {
        IpcResponse::ok(false)
    }
}

async fn execute_assistant_tool(
    app: &AppHandle,
    st: &AppState,
    tool: &str,
    args: &Value,
    confirmed: bool,
) -> Value {
    if requires_confirmation(tool) && !confirmed {
        return json!({
            "type": "confirm",
            "tool": tool,
            "args": args,
            "message": format!("Thao tác '{}' cần xác nhận trước khi thực thi.", tool)
        });
    }
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let snap = st.build_snapshot();
    let msg = match tool {
        "diagnose_issues" => {
            let report = st.refresh_health();
            let issues: Vec<_> = report.results.iter().filter(|r| !r.ok).collect();
            if issues.is_empty() {
                "Hệ thống ổn định, không phát hiện cảnh báo.".to_string()
            } else {
                issues
                    .iter()
                    .map(|i| format!("- {}: {}", i.title, i.detail))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        "get_status" => snap
            .services
            .iter()
            .filter(|s| s.service_type == "service")
            .map(|s| format!("- {}: {}", s.name, s.state.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        "start_all" => match crate::ipc::services::run_start_all(st).await {
            Ok(()) => {
                st.emit_status(app);
                "Đã khởi động tất cả dịch vụ đã cài.".into()
            }
            Err(e) => format!("Lỗi khởi động dịch vụ: {}", e),
        },
        "stop_all" => {
            let mut mgr = st.manager.lock().await;
            let _ = mgr.stop_all(&settings).await;
            drop(mgr);
            st.track_active_processes();
            st.emit_status(app);
            "Đã dừng tất cả dịch vụ.".into()
        }
        "start_service" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let res = st.manager.lock().await.start(id, &settings).await;
            st.track_active_processes();
            st.emit_status(app);
            match res {
                Ok(_) => format!("Đã khởi động {}.", id),
                Err(e) => format!("Không khởi động được {}: {}", id, e),
            }
        }
        "stop_service" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let res = st.manager.lock().await.stop(id, &settings).await;
            st.track_active_processes();
            st.emit_status(app);
            match res {
                Ok(_) => format!("Đã dừng {}.", id),
                Err(e) => format!("Không dừng được {}: {}", id, e),
            }
        }
        "restart_service" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let res = st.manager.lock().await.restart(id, &settings).await;
            st.track_active_processes();
            st.emit_status(app);
            match res {
                Ok(_) => format!("Đã khởi động lại {}.", id),
                Err(e) => format!("Không khởi động lại được {}: {}", id, e),
            }
        }
        "get_logs" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("apache");
            let count = args.get("count").and_then(|v| v.as_u64()).unwrap_or(30) as usize;
            let lines = read_log_tail(&st.paths.service_log_file(id), count);
            if lines.is_empty() {
                format!("Chưa có log cho {}.", id)
            } else {
                lines.join("\n")
            }
        }
        "clear_logs" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("apache");
            match std::fs::write(st.paths.service_log_file(id), "") {
                Ok(_) => format!("Đã xóa log {}.", id),
                Err(e) => format!("Không xóa được log: {}", e),
            }
        }
        "list_php_versions" => snap
            .services
            .iter()
            .filter(|s| s.kind.as_deref() == Some("php"))
            .map(|s| format!("- {} ({})", s.name, if s.installed { "đã cài" } else { "chưa cài" }))
            .collect::<Vec<_>>()
            .join("\n"),
        "list_sites" => {
            if snap.sites.is_empty() {
                "Chưa có dự án nào.".into()
            } else {
                snap.sites
                    .iter()
                    .map(|s| format!("- {} ({}, {})", s.host, s.php, if s.enabled { "bật" } else { "tắt" }))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        "create_site" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            match create_site(&st.paths.www, &json!({ "name": name })) {
                Ok((n, _)) => {
                    let _ = set_site(&st.paths, &settings, &by_id, &json!({ "name": n, "enabled": false }));
                    st.emit_status(app);
                    format!("Đã tạo site '{}' (đang tắt).", n)
                }
                Err(e) => format!("Không tạo được site: {}", e),
            }
        }
        "toggle_site" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let enabled = args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
            match set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "enabled": enabled })) {
                Ok(_) => {
                    st.emit_status(app);
                    format!("Đã {} site '{}'.", if enabled { "bật" } else { "tắt" }, name)
                }
                Err(e) => format!("Không cập nhật được site: {}", e),
            }
        }
        "set_site_php" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let php = args.get("php").and_then(|v| v.as_str()).unwrap_or("");
            match set_site(&st.paths, &settings, &by_id, &json!({ "name": name, "php": php })) {
                Ok(_) => {
                    st.emit_status(app);
                    format!("Đã đổi PHP của '{}' sang {}.", name, php)
                }
                Err(e) => format!("Không đổi được PHP: {}", e),
            }
        }
        "sync_hosts" => {
            let sites_list = load_sites(&st.paths, &settings).unwrap_or_default();
            match hosts_block(&sites_list, "127.0.0.1").and_then(|b| sync_hosts(&st.hosts_path, &b)) {
                Ok(_) => {
                    st.emit_status(app);
                    "Đã đồng bộ file hosts thành công.".into()
                }
                Err(e) => format!("Không đồng bộ được hosts: {}", e),
            }
        }
        "trust_ca" => match trust_ca(&st.paths) {
            Ok(p) => format!("Đã tin cậy chứng chỉ CA: {}", p.display()),
            Err(e) => format!("Không nhập được CA: {}", e),
        },
        "list_databases" => match DatabaseClient::from_workspace(&st.paths, &settings).and_then(|c| c.list()) {
            Ok(list) => list.join("\n"),
            Err(e) => format!("Không liệt kê được database: {}", e),
        },
        "create_database" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            match DatabaseClient::from_workspace(&st.paths, &settings).and_then(|c| c.create(name)) {
                Ok(_) => format!("Đã tạo database '{}'.", name),
                Err(e) => format!("Không tạo được database: {}", e),
            }
        }
        "backup_database" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let fname = backup_filename(name).unwrap_or_else(|_| format!("{}.sql", name));
            let dest = st.paths.backup_database_dir().join(fname);
            match DatabaseClient::from_workspace(&st.paths, &settings).and_then(|c| c.backup(name, &dest, |_| {})) {
                Ok((p, b)) => format!("Đã sao lưu '{}' ra {} ({} bytes).", name, p.display(), b),
                Err(e) => format!("Không sao lưu được database: {}", e),
            }
        }
        "list_backups" => {
            let list = list_backups(&st.paths);
            if list.is_empty() {
                "Chưa có bản backup nào.".into()
            } else {
                list.iter()
                    .take(15)
                    .map(|b| format!("- {} ({}, {} bytes)", b.file, b.project, b.size_bytes))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        "storage_overview" => storage_overview(&st.paths)
            .into_iter()
            .map(|r| format!("- {}: {:.2} MB (có thể dọn {:.2} MB)", r.key, r.bytes as f64 / 1_048_576.0, r.reclaimable_bytes as f64 / 1_048_576.0))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => "Không nhận diện được công cụ yêu cầu.".into(),
    };
    json!({ "type": "result", "tool": tool, "message": msg, "suggestions": [] })
}

#[tauri::command]
pub async fn assistant_chat(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Value>, String> {
    if let Some(confirm_tool) = value.get("confirmTool").and_then(|v| v.as_str()) {
        let confirm_args = value.get("confirmArgs").cloned().unwrap_or(json!({}));
        return Ok(IpcResponse::ok(execute_assistant_tool(&app, &st, confirm_tool, &confirm_args, true).await));
    }
    let cfg = load_ai_config(&st.paths.ai_config_file());
    let prompt = value
        .get("prompt")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if can_use_remote_llm(&cfg) {
        let snap = st.build_snapshot();
        let token = CancellationToken::new();
        *st.active_assistant_cancel.write().unwrap() = Some(token.clone());
        let ctx_summary = json!({
            "services": snap.services,
            "sitesCount": snap.sites.len(),
            "workspace": snap.workspace
        })
        .to_string();
        let app_clone = app.clone();
        let res = run_remote_agent(&cfg, &prompt, &ctx_summary, token, move |p| {
            let _ = app_clone.emit("assistant-progress", p);
        })
        .await;
        *st.active_assistant_cancel.write().unwrap() = None;
        return Ok(IpcResponse::from_result(res));
    }
    let plan = parse_local_plan(&prompt);
    if plan["type"] == "reply" {
        return Ok(IpcResponse::ok(plan));
    }
    let tool = plan["tool"].as_str().unwrap_or("");
    let args = plan.get("args").cloned().unwrap_or(json!({}));
    Ok(IpcResponse::ok(execute_assistant_tool(&app, &st, tool, &args, false).await))
}

#[tauri::command]
pub async fn export_profile(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<Option<String>>, String> {
    let picked = app
        .dialog()
        .file()
        .set_directory(&st.paths.root)
        .set_file_name("snekbox-profile.json")
        .add_filter("SnekBox profile", &["json"])
        .blocking_save_file();
    let Some(target) = picked else {
        return Ok(IpcResponse::ok(None));
    };
    let settings = st.settings.read().unwrap().clone();
    let reg = st.registry.read().unwrap().clone();
    let mut sites_map = serde_json::Map::new();
    for site in load_sites(&st.paths, &settings).unwrap_or_default() {
        sites_map.insert(
            site.name,
            json!({
                "php": site.php,
                "https": site.https,
                "enabled": site.enabled,
                "path": site.directory
            }),
        );
    }
    let svc_ids: Vec<Value> = reg
        .services
        .iter()
        .map(|s| Value::String(s.id.clone()))
        .collect();
    match export_prof(
        &PathBuf::from(target.to_string()),
        &settings,
        &Value::Object(sites_map),
        svc_ids,
    ) {
        Ok(_) => Ok(IpcResponse::ok(Some(target.to_string()))),
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub async fn preview_profile(app: AppHandle, st: State<'_, AppState>) -> Result<IpcResponse<Option<Value>>, String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("SnekBox profile", &["json"])
        .blocking_pick_file();
    let Some(file) = picked else {
        return Ok(IpcResponse::ok(None));
    };
    let profile = match import_prof(&PathBuf::from(file.to_string())) {
        Ok(p) => p,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let settings = st.settings.read().unwrap().clone();
    let reg = st.registry.read().unwrap().clone();
    let installed: HashSet<String> = reg
        .services
        .iter()
        .filter(|s| is_service_installed(s, &settings, &st.paths.root))
        .map(|s| s.id.clone())
        .collect();
    let preview = preview_prof(&profile, &installed);
    *st.pending_profile.write().unwrap() = Some(profile);
    Ok(IpcResponse::ok(Some(preview)))
}

#[tauri::command]
pub async fn apply_profile(
    app: AppHandle,
    st: State<'_, AppState>,
    approved: Vec<String>,
) -> Result<IpcResponse<Value>, String> {
    let _settings_write = st.settings_write.lock().await;
    if st.manager.lock().await.active_count() > 0 {
        return Ok(IpcResponse::err("Dừng dịch vụ trước khi nhập profile."));
    }
    let Some(profile) = st.pending_profile.write().unwrap().take() else {
        return Ok(IpcResponse::err("Chọn và xem trước profile trước khi nhập."));
    };
    let current = st.settings.read().unwrap().clone();
    let apply_all = approved.is_empty()
        || approved.iter().any(|k| k == "all" || k == "settings");
    let result = if apply_all {
        apply_prof(&st.paths.settings_file(), &current, &profile)
    } else {
        let mut filtered_patch = serde_json::Map::new();
        if let Some(src_obj) = profile.settings.as_object() {
            for key in &approved {
                if let Some(v) = src_obj.get(key) {
                    filtered_patch.insert(key.clone(), v.clone());
                }
            }
        }
        current
            .merge_patch(&Value::Object(filtered_patch))
            .and_then(|merged| {
                snekbox_config::save_settings(&st.paths.settings_file(), &merged)
            })
    };
    match result {
        Ok(next) => {
            *st.settings.write().unwrap() = next;
            let _ = st.refresh_health();
            let snap = st.emit_status(&app);
            Ok(IpcResponse::ok(serde_json::to_value(snap).unwrap_or(Value::Null)))
        }
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<IpcResponse<Value>, String> {
    let version = app.package_info().version.to_string();
    Ok(IpcResponse::from_result(run_check_update(&version).await))
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    url: String,
    file_name: Option<String>,
) -> Result<IpcResponse<Value>, String> {
    let name = file_name.unwrap_or_else(|| "snekbox-update-setup.exe".into());
    let installer_path = match download_update_installer(&url, &name).await {
        Ok(p) => p,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    if let Err(e) = std::process::Command::new(&installer_path).spawn() {
        return Ok(IpcResponse::err(format!("Không thể mở bộ cài: {}", e)));
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let st = handle.state::<AppState>();
        st.shutdown_and_exit(&handle).await;
    });
    Ok(IpcResponse::ok(json!({
        "installerPath": installer_path.display().to_string(),
        "launching": true
    })))
}
