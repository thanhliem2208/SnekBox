use crate::AppState;
use snekbox_core::{
    normalize_site_name, HostStatusEntry, IpcResponse, ServiceState, SiteRecord,
};
use snekbox_services::{
    extract_zip_safe, hosts_block, hosts_status, prepare_certificates,
    sync_hosts as apply_hosts_sync, trust_ca as run_trust_ca, write_vhosts,
};
use snekbox_storage::{
    apply_https, clear_site_cache as clean_cache, create_site as mk_site, load_sites,
    remove_site as rm_site, resolve_site_directory, set_site as update_site,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};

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
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();

    if let Some(php_id) = value.get("php").and_then(|v| v.as_str()).map(str::trim) {
        if !php_id.is_empty() {
            let php_dir = by_id
                .get(php_id)
                .and_then(|m| m.install_dir.as_deref())
                .map(|d| st.paths.root.join(d))
                .unwrap_or_else(|| st.paths.bin.join("php").join(php_id));
            if !php_dir.join("php-cgi.exe").exists() && !php_dir.join("php.exe").exists() {
                return Ok(IpcResponse::err(format!("Phiên bản PHP '{}' chưa được cài đặt.", php_id)));
            }
        }
    }

    let site_name = value
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let prev_site = load_sites(&st.paths, &settings)
        .ok()
        .and_then(|l| l.into_iter().find(|s| s.name == site_name));
    let vhosts_file = st.paths.service_runtime_dir("apache").join("vhosts.conf");
    let prev_vhosts = fs::read_to_string(&vhosts_file).ok();

    let updated = match update_site(&st.paths, &settings, &by_id, &value) {
        Ok(list) => list,
        Err(e) => return Ok(IpcResponse::err(e.to_string())),
    };

    let with_https = apply_https(updated.clone(), &settings);
    let cert_and_vhosts = prepare_certificates(&st.paths, &with_https)
        .and_then(|certs| write_vhosts(&st.paths, &settings, &by_id, Some(&certs)));
    if let Err(err) = cert_and_vhosts {
        if let Some(prev) = prev_site {
            let rollback = json!({
                "name": prev.name,
                "php": prev.php_override,
                "https": prev.https,
                "enabled": prev.enabled,
                "docroot": prev.docroot_override,
                "path": prev.path_override,
            });
            let _ = update_site(&st.paths, &settings, &by_id, &rollback);
        }
        return Ok(IpcResponse::err(err.to_string()));
    }

    let next_vhosts = fs::read_to_string(&vhosts_file).ok();
    let vhosts_changed = prev_vhosts != next_vhosts;
    let turned_on = value.get("enabled").and_then(|v| v.as_bool()) == Some(true)
        && prev_site.as_ref().map(|s| !s.enabled).unwrap_or(false);

    let apache_installed = by_id
        .get("apache")
        .map(|m| snekbox_services::is_service_installed(m, &settings, &st.paths.root))
        .unwrap_or(false);
    if apache_installed {
        let mut mgr = st.manager.lock().await;
        if mgr.state("apache") == ServiceState::Running && vhosts_changed {
            let _ = mgr.restart("apache", &settings).await;
            drop(mgr);
            st.track_active_processes();
        } else if turned_on && mgr.state("apache") != ServiceState::Running {
            let _ = mgr.start("apache", &settings).await;
            drop(mgr);
            st.track_active_processes();
        }
    }

    st.emit_status(&app);
    Ok(IpcResponse::ok(updated))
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
pub fn sync_hosts(
    app: AppHandle,
    st: State<'_, AppState>,
) -> IpcResponse<Vec<HostStatusEntry>> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    let site_list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    let with_https = apply_https(site_list.clone(), &settings);
    let _ = prepare_certificates(&st.paths, &with_https);
    let _ = write_vhosts(&st.paths, &settings, &by_id, None);
    let block = match hosts_block(&site_list, "127.0.0.1") {
        Ok(b) => b,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
    if let Err(e) = apply_hosts_sync(&st.hosts_path, &block) {
        return IpcResponse::err(e.to_string());
    }
    let content = fs::read_to_string(&st.hosts_path).unwrap_or_default();
    let status = hosts_status(&content, &site_list);
    st.emit_status(&app);
    let conflicts: Vec<String> = status
        .iter()
        .filter(|h| h.status == "conflict")
        .map(|h| h.host.clone())
        .collect();
    if !conflicts.is_empty() {
        return IpcResponse::err(format!(
            "Phát hiện mục hosts xung đột ngoài khối SnekBox: {}",
            conflicts.join(", ")
        ));
    }
    IpcResponse::ok(status)
}

#[tauri::command]
pub fn trust_ca(st: State<'_, AppState>) -> IpcResponse<String> {
    match run_trust_ca(&st.paths) {
        Ok(cert_path) => IpcResponse::ok(cert_path.display().to_string()),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}
