use crate::AppState;
use snekbox_config::Settings;
use snekbox_core::{
    normalize_site_name, HostStatusEntry, IpcResponse, ServiceManifest, ServiceState, SiteRecord, SnekBoxError,
};
use snekbox_services::{
    extract_zip_safe, hosts_block, hosts_status, prepare_certificates,
    sync_hosts as apply_hosts_sync, trust_ca as run_trust_ca, write_vhosts,
};
use snekbox_storage::{
    apply_https, clear_site_cache as clean_cache, create_site as mk_site, load_sites,
    remove_site as rm_site, resolve_site_directory, set_site as update_site,
};
use snekbox_storage::sites::{restore_site_config, set_site_with_previous};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

fn copy_dir_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir_tree(&from, &to)?;
        } else if ft.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn unwrap_single_root(dir: &Path) -> PathBuf {
    let Ok(entries) = fs::read_dir(dir) else {
        return dir.to_path_buf();
    };
    let mut files = 0usize;
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type() {
            if ft.is_file() {
                files += 1;
            } else if ft.is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    if files == 0 && dirs.len() == 1 {
        dirs.remove(0)
    } else {
        dir.to_path_buf()
    }
}

#[tauri::command]
pub fn sites(st: State<'_, AppState>) -> IpcResponse<Vec<SiteRecord>> {
    let settings = st.settings.read().unwrap().clone();
    let sites = load_sites(&st.paths, &settings)
        .map(|sites| apply_https(sites, &settings))
        .unwrap_or_default();
    IpcResponse::ok(sites)
}

#[tauri::command]
pub fn create_site(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let existing_path = value
        .get("existingPath")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let zip_path = value
        .get("zipPath")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let source_site = value
        .get("sourceSite")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let parent_path = value
        .get("parentPath")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let raw_name = value
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    let created: Result<(String, PathBuf, bool), String> = if !existing_path.is_empty() {
        let name = normalize_site_name(raw_name);
        if name.is_empty() {
            Err("Tên site không hợp lệ.".into())
        } else {
            let dir = PathBuf::from(&existing_path);
            if !dir.exists() || !dir.is_dir() {
                Err("Không tìm thấy thư mục dự án hiện có.".into())
            } else {
                Ok((name, dir, true))
            }
        }
    } else if !zip_path.is_empty() {
        let name = normalize_site_name(raw_name);
        if name.is_empty() {
            Err("Tên site không hợp lệ.".into())
        } else {
            let zpath = PathBuf::from(&zip_path);
            if !zpath.exists() || !zpath.is_file() {
                Err("Không tìm thấy file ZIP.".into())
            } else {
                let parent_res = if !parent_path.is_empty() {
                    resolve_site_directory(&st.paths.www, &parent_path).map_err(|e| e.to_string())
                } else {
                    Ok(st.paths.www.clone())
                };
                parent_res.and_then(|parent_dir| {
                    let _ = fs::create_dir_all(&parent_dir);
                    let dest = parent_dir.join(&name);
                    if dest.exists() {
                        return Err("Thư mục site đã tồn tại.".into());
                    }
                    let staging = st
                        .paths
                        .job_tmp_dir(&format!("site-zip-{}", chrono::Utc::now().timestamp_millis()));
                    let extract_res = (|| -> Result<(), String> {
                        extract_zip_safe(&zpath, &staging).map_err(|e| e.to_string())?;
                        let root = unwrap_single_root(&staging);
                        copy_dir_tree(&root, &dest).map_err(|e| e.to_string())?;
                        Ok(())
                    })();
                    let _ = fs::remove_dir_all(&staging);
                    extract_res?;
                    Ok((name, dest, !parent_path.is_empty()))
                })
            }
        }
    } else if !source_site.is_empty() {
        let mut patched = value.clone();
        if let Ok(list) = load_sites(&st.paths, &settings) {
            if let Some(src) = list.into_iter().find(|s| s.name == source_site) {
                if let Some(obj) = patched.as_object_mut() {
                    obj.insert("sourceDir".into(), Value::String(src.directory));
                }
            }
        }
        mk_site(&st.paths.www, &patched)
            .map(|(n, d)| (n, d, !parent_path.is_empty()))
            .map_err(|e| e.to_string())
    } else {
        mk_site(&st.paths.www, &value)
            .map(|(n, d)| (n, d, !parent_path.is_empty()))
            .map_err(|e| e.to_string())
    };

    match created {
        Ok((name, dir, custom_path)) => {
            let mut patch = json!({ "name": name, "enabled": false });
            if custom_path {
                patch["path"] = Value::String(dir.display().to_string());
            }
            if let Err(e) = update_site(&st.paths, &settings, &by_id, &patch) {
                return IpcResponse::err(e.to_string());
            }
            if let Ok(list) = load_sites(&st.paths, &settings) {
                let with_https = apply_https(list, &settings);
                let _ = prepare_certificates(&st.paths, &with_https);
                let _ = write_vhosts(&st.paths, &settings, &by_id, None);
            }
            st.emit_status(&app);
            IpcResponse::ok(json!({
                "name": name,
                "directory": dir.display().to_string()
            }))
        }
        Err(e) => IpcResponse::err(e),
    }
}

#[tauri::command]
pub async fn set_site(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> Result<IpcResponse<Vec<SiteRecord>>, String> {
    if let Err(error) = st.try_begin_busy() {
        return Ok(IpcResponse::err(error));
    }
    let result = save_site_and_apply_apache(&st, &value, true).await;
    st.track_active_processes();
    st.end_busy();
    st.emit_status(&app);
    Ok(IpcResponse::from_result(result))
}

pub(crate) async fn save_site_and_apply_apache(st: &AppState, value: &Value, start_when_enabled: bool) -> snekbox_core::Result<Vec<SiteRecord>> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();

    if let Some(php_override) = value.get("php").and_then(Value::as_str) {
        let php_id = if php_override.is_empty() { settings.php_runtime.as_str() } else { php_override };
        let runtime = by_id.get(php_id).filter(|runtime| runtime.is_php())
            .ok_or_else(|| SnekBoxError::Validation("Chọn phiên bản PHP đã đăng ký.".into()))?;
        let php_dir = runtime.install_dir.as_ref().map(|dir| st.paths.root.join(dir))
            .unwrap_or_else(|| st.paths.bin.join("php").join(php_id));
        if !php_dir.join("php-cgi.exe").is_file() {
            return Err(SnekBoxError::Validation(format!("PHP '{php_id}' chưa được cài hoặc thiếu php-cgi.exe.")));
        }
    }

    let name = value.get("name").and_then(Value::as_str).unwrap_or_default();
    let mut manager = st.manager.lock().await;
    let was_running = manager.state("apache") == ServiceState::Running;
    let (updated, previous) = set_site_with_previous(&st.paths, &settings, &by_id, value)?;
    let was_disabled = previous.as_ref().and_then(|site| site.get("enabled")).and_then(Value::as_bool) == Some(false);
    let turned_on = was_disabled && value.get("enabled").and_then(Value::as_bool) == Some(true);
    let apache_installed = by_id
        .get("apache")
        .map(|m| snekbox_services::is_service_installed(m, &settings, &st.paths.root))
        .unwrap_or(false);

    let applied = async {
        let with_https = apply_https(updated.clone(), &settings);
        let certs = prepare_certificates(&st.paths, &with_https)?;
        let (_, content) = write_vhosts(&st.paths, &settings, &by_id, Some(&certs))?;
        if was_running {
            manager.apply_apache_vhosts(&settings, &content).await?;
        } else if start_when_enabled && turned_on && apache_installed {
            manager.start("apache", &settings).await?;
        }
        Ok::<_, SnekBoxError>(())
    }.await;

    if let Err(error) = applied {
        let recovery = async {
            restore_site_config(&st.paths, name, previous.as_ref())?;
            let (_, restored) = write_vhosts(&st.paths, &settings, &by_id, None)?;
            if was_running {
                if manager.state("apache") == ServiceState::Running {
                    manager.apply_apache_vhosts(&settings, &restored).await?;
                } else {
                    manager.start("apache", &settings).await?;
                }
            }
            Ok::<_, SnekBoxError>(())
        }.await;
        return match recovery {
            Ok(()) => Err(error),
            Err(recovery_error) => Err(SnekBoxError::Service(format!("{error} Không khôi phục được cấu hình site trước đó: {recovery_error}"))),
        };
    }

    Ok(updated)
}

pub(crate) async fn apply_current_site_vhosts(
    st: &AppState,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
) -> snekbox_core::Result<()> {
    let mut manager = st.manager.lock().await;
    if manager.state("apache") != ServiceState::Running {
        return Err(SnekBoxError::Service("Hãy khởi động Apache trong SnekBox trước khi mở website.".into()));
    }
    let sites = apply_https(load_sites(&st.paths, settings)?, settings);
    let certs = prepare_certificates(&st.paths, &sites)?;
    let (_, content) = write_vhosts(&st.paths, settings, services, Some(&certs))?;
    manager.apply_apache_vhosts(settings, &content).await
}

pub(crate) fn site_website_url(st: &AppState, settings: &Settings, site: &SiteRecord, admin: bool) -> snekbox_core::Result<String> {
    if !site.enabled {
        return Err(SnekBoxError::Validation(format!("Hãy bật dự án {} trước khi mở website.", site.name)));
    }
    let hosts = fs::read_to_string(&st.hosts_path)?;
    let status = hosts_status(&hosts, std::slice::from_ref(site));
    match status.first().map(|entry| entry.status.as_str()) {
        Some("ready") => (),
        Some("conflict") => return Err(SnekBoxError::Conflict(format!("Domain {} có mục hosts xung đột.", site.host))),
        _ => return Err(SnekBoxError::NotFound(format!("Hãy đồng bộ hosts để mở {}.", site.host))),
    }
    let https = settings.https_all_sites || site.https;
    let (scheme, port, standard) = if https { ("https", settings.apache_ssl_port, 443) } else { ("http", settings.apache_port, 80) };
    let address = if port == standard { site.host.clone() } else { format!("{}:{port}", site.host) };
    let path = if admin { site.admin_path.trim_start_matches('/') } else { "" };
    Ok(format!("{scheme}://{address}/{path}"))
}

#[tauri::command]
pub async fn open_site_website(app: AppHandle, st: State<'_, AppState>, name: String, admin: bool) -> Result<IpcResponse<bool>, String> {
    if let Err(error) = st.try_begin_busy() {
        return Ok(IpcResponse::err(error));
    }
    let result = async {
        let settings = st.settings.read().unwrap().clone();
        let services = st.registry.read().unwrap().by_id_map();
        let site = load_sites(&st.paths, &settings)?.into_iter().find(|site| site.name == name)
            .ok_or_else(|| SnekBoxError::NotFound(format!("Không tìm thấy dự án {name}.")))?;
        let url = site_website_url(&st, &settings, &site, admin)?;
        apply_current_site_vhosts(&st, &settings, &services).await?;
        app.opener().open_url(url, None::<&str>).map_err(|error| SnekBoxError::Service(error.to_string()))?;
        Ok(true)
    }.await;
    st.track_active_processes();
    st.end_busy();
    st.emit_status(&app);
    Ok(IpcResponse::from_result(result))
}

#[tauri::command]
pub async fn remove_site(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
) -> Result<IpcResponse<Vec<SiteRecord>>, String> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let vhosts_file = st.paths.service_runtime_dir("apache").join("vhosts.conf");
    let prev_vhosts = fs::read_to_string(&vhosts_file).ok();
    match rm_site(&st.paths, &settings, &name) {
        Ok(list) => {
            let _ = write_vhosts(&st.paths, &settings, &by_id, None);
            let next_vhosts = fs::read_to_string(&vhosts_file).ok();
            if prev_vhosts != next_vhosts {
                let mut mgr = st.manager.lock().await;
                if mgr.state("apache") == ServiceState::Running {
                    let _ = mgr.restart("apache", &settings).await;
                    drop(mgr);
                    st.track_active_processes();
                }
            }
            st.emit_status(&app);
            Ok(IpcResponse::ok(list))
        }
        Err(e) => Ok(IpcResponse::err(e.to_string())),
    }
}

#[tauri::command]
pub fn clear_site_cache(st: State<'_, AppState>, name: String) -> IpcResponse<Value> {
    let settings = st.settings.read().unwrap().clone();
    let list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let Some(site) = list.into_iter().find(|s| s.name == name) else {
        return IpcResponse::err(format!("Không tìm thấy dự án \"{}\".", name));
    };
    match clean_cache(&PathBuf::from(&site.directory)) {
        Ok((cleared_dirs, removed_files)) => IpcResponse::ok(json!({
            "clearedDirs": cleared_dirs,
            "removedFiles": removed_files
        })),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub async fn sync_hosts(
    app: AppHandle,
    st: State<'_, AppState>,
) -> Result<IpcResponse<Vec<HostStatusEntry>>, String> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let site_list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let block = match hosts_block(&site_list, "127.0.0.1") {
        Ok(b) => b,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };
    let hosts_path = st.hosts_path.clone();
    match tauri::async_runtime::spawn_blocking(move || apply_hosts_sync(&hosts_path, &block)).await {
        Ok(Ok(())) => (),
        Ok(Err(error)) => return Ok(IpcResponse::err(error.to_string())),
        Err(error) => return Ok(IpcResponse::err(error.to_string())),
    }
    let applied = async {
        let mut manager = st.manager.lock().await;
        let with_https = apply_https(load_sites(&st.paths, &settings)?, &settings);
        let certs = prepare_certificates(&st.paths, &with_https)?;
        let (_, vhosts) = write_vhosts(&st.paths, &settings, &by_id, Some(&certs))?;
        manager.apply_apache_vhosts(&settings, &vhosts).await
    }.await;
    st.track_active_processes();
    let content = fs::read_to_string(&st.hosts_path).unwrap_or_default();
    let status = hosts_status(&content, &site_list);
    st.emit_status(&app);
    if let Err(error) = applied {
        return Ok(IpcResponse::err(error.to_string()));
    }
    let conflicts: Vec<String> = status
        .iter()
        .filter(|h| h.status == "conflict")
        .map(|h| h.host.clone())
        .collect();
    if !conflicts.is_empty() {
        return Ok(IpcResponse::err(format!(
            "Phát hiện mục hosts xung đột ngoài khối SnekBox: {}",
            conflicts.join(", ")
        )));
    }
    Ok(IpcResponse::ok(status))
}

#[tauri::command]
pub fn trust_ca(st: State<'_, AppState>) -> IpcResponse<String> {
    match run_trust_ca(&st.paths) {
        Ok(cert_path) => IpcResponse::ok(cert_path.display().to_string()),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}
