use crate::AppState;
use snekbox_core::{
    ActivityEntry, IpcResponse, JobRecord, PortConflict, ServiceRuntimeMetrics, StorageStats,
    SystemMetrics,
};
use snekbox_services::{
    get_port_conflicts, get_process_metrics, get_storage_stats, get_system_metrics,
};
use snekbox_storage::{clear_activities, list_activities};
use std::collections::HashMap;
use tauri::State;

#[tauri::command]
pub fn telemetry_system(st: State<'_, AppState>) -> IpcResponse<SystemMetrics> {
    IpcResponse::ok(get_system_metrics(&st.paths.root))
}

#[tauri::command]
pub async fn telemetry_services(
    st: State<'_, AppState>,
) -> Result<IpcResponse<HashMap<String, ServiceRuntimeMetrics>>, String> {
    let reg = st.registry.read().unwrap().clone();
    let mut meta: HashMap<String, ServiceRuntimeMetrics> = HashMap::new();
    let mut pids: Vec<u32> = Vec::new();
    {
        let mgr = st.manager.lock().await;
        for svc in &reg.services {
            let rt = mgr.get_service_runtime(&svc.id);
            if let Some(pid) = rt.pid {
                pids.push(pid);
            }
            meta.insert(svc.id.clone(), rt);
        }
    }
    let procs = get_process_metrics(&pids);
    for rt in meta.values_mut() {
        if let Some(pid) = rt.pid {
            if let Some(m) = procs.get(&pid) {
                rt.ram_bytes = m.ram_bytes;
                rt.cpu_sec = m.cpu_sec;
            }
        }
    }
    Ok(IpcResponse::ok(meta))
}

#[tauri::command]
pub fn telemetry_storage(st: State<'_, AppState>, force: Option<bool>) -> IpcResponse<StorageStats> {
    IpcResponse::ok(get_storage_stats(&st.paths, force.unwrap_or(false)))
}

#[tauri::command]
pub fn telemetry_ports(st: State<'_, AppState>) -> IpcResponse<Vec<PortConflict>> {
    let s = st.settings.read().unwrap();
    let ports = vec![
        s.apache_port,
        s.apache_ssl_port,
        s.mysql_port,
        1025,
        8025,
        6379,
        8088,
    ];
    IpcResponse::ok(get_port_conflicts(&ports))
}

#[tauri::command]
pub fn activity_list(st: State<'_, AppState>, limit: Option<usize>) -> IpcResponse<Vec<ActivityEntry>> {
    IpcResponse::ok(list_activities(&st.paths.activity_file(), limit.unwrap_or(50)))
}

#[tauri::command]
pub fn activity_clear(st: State<'_, AppState>) -> IpcResponse<Vec<ActivityEntry>> {
    IpcResponse::from_result(clear_activities(&st.paths.activity_file()))
}

#[tauri::command]
pub fn jobs_list(st: State<'_, AppState>) -> IpcResponse<Vec<JobRecord>> {
    IpcResponse::ok(st.job_queue.list(50))
}

#[tauri::command]
pub fn jobs_logs(st: State<'_, AppState>, id: String) -> IpcResponse<Vec<String>> {
    IpcResponse::ok(st.job_queue.get_logs(&id))
}

#[tauri::command]
pub fn jobs_cancel(st: State<'_, AppState>, id: String) -> IpcResponse<bool> {
    IpcResponse::from_result(st.job_queue.cancel(&id))
}

#[tauri::command]
pub fn jobs_clear(st: State<'_, AppState>) -> IpcResponse<Vec<JobRecord>> {
    IpcResponse::from_result(st.job_queue.clear_finished())
}
