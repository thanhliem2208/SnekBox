use crate::AppState;
use mystack_core::{HostStatusEntry, IpcResponse, SiteRecord};
use mystack_services::{
    hosts_block, hosts_status, prepare_certificates, sync_hosts as apply_hosts_sync, trust_ca as run_trust_ca,
    write_vhosts,
};
use mystack_storage::{
    apply_https, clear_site_cache as clean_cache, create_site as mk_site, load_sites,
    remove_site as rm_site, set_site as update_site,
};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn sites(st: State<'_, AppState>) -> IpcResponse<Vec<SiteRecord>> {
    IpcResponse::ok(st.build_snapshot().sites)
}

#[tauri::command]
pub fn create_site(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Value> {
    match mk_site(&st.paths.www, &value) {
        Ok((name, dir)) => {
            st.emit_status(&app);
            IpcResponse::ok(json!({
                "name": name,
                "directory": dir.display().to_string()
            }))
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn set_site(
    app: AppHandle,
    st: State<'_, AppState>,
    value: Value,
) -> IpcResponse<Vec<SiteRecord>> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    match update_site(&st.paths, &settings, &by_id, &value) {
        Ok(list) => {
            let with_https = apply_https(list.clone(), &settings);
            let _ = prepare_certificates(&st.paths, &with_https);
            let _ = write_vhosts(&st.paths, &settings, &by_id, None);
            st.emit_status(&app);
            IpcResponse::ok(list)
        }
        Err(e) => IpcResponse::err(e.to_string()),
    }
}

#[tauri::command]
pub fn remove_site(
    app: AppHandle,
    st: State<'_, AppState>,
    name: String,
) -> IpcResponse<Vec<SiteRecord>> {
    let settings = st.settings.read().unwrap().clone();
    let by_id = st.registry.read().unwrap().by_id_map();
    match rm_site(&st.paths, &settings, &name) {
        Ok(list) => {
            let _ = write_vhosts(&st.paths, &settings, &by_id, None);
            st.emit_status(&app);
            IpcResponse::ok(list)
        }
        Err(e) => IpcResponse::err(e.to_string()),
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
    let site_list = match load_sites(&st.paths, &settings) {
        Ok(l) => l,
        Err(e) => return IpcResponse::err(e.to_string()),
    };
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
    IpcResponse::ok(status)
}

#[tauri::command]
pub fn trust_ca(st: State<'_, AppState>) -> IpcResponse<String> {
    match run_trust_ca(&st.paths) {
        Ok(cert_path) => IpcResponse::ok(cert_path.display().to_string()),
        Err(e) => IpcResponse::err(e.to_string()),
    }
}
