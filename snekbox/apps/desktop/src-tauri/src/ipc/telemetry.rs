use crate::AppState;
use snekbox_core::{
    ActivityEntry, IpcResponse, JobSummary, PortConflict, ServiceRuntimeMetrics, StorageStats,
    SystemMetrics,
};
use snekbox_services::{
    get_port_conflicts, get_process_metrics, get_storage_stats, get_system_metrics,
};
use snekbox_storage::{clear_activities, list_activities, performance, write_json_atomic};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use tauri::State;

pub(crate) fn start_benchmark_report(directory: PathBuf) {
    let pid = std::process::id();
    let file = directory.join(format!("snekbox-counters-{pid}.json"));
    tauri::async_runtime::spawn(async move {
        loop {
            let file = file.clone();
            let write = tauri::async_runtime::spawn_blocking(move || {
                write_json_atomic(&file, &serde_json::json!({
                    "processId": pid,
                    "timestampMs": chrono::Utc::now().timestamp_millis(),
                    "metrics": performance::snapshot()
                }), false)
            }).await;
            if let Err(error) = write.map_err(|error| error.to_string()).and_then(|result| result.map_err(|error| error.to_string())) {
                eprintln!("Không ghi được bộ đếm benchmark: {error}");
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

#[tauri::command]
pub fn benchmark_view_ready(milliseconds: f64, startup: bool) {
    performance::record_view(milliseconds, startup);
}

#[tauri::command]
pub async fn telemetry_system(st: State<'_, AppState>) -> Result<IpcResponse<SystemMetrics>, String> {
    let root = st.paths.root.clone();
    let metrics = tauri::async_runtime::spawn_blocking(move || get_system_metrics(&root))
        .await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::ok(metrics))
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
    let procs = tauri::async_runtime::spawn_blocking(move || get_process_metrics(&pids))
        .await.map_err(|error| error.to_string())?;
    for rt in meta.values_mut() {
        if let Some(pid) = rt.pid {
            if let Some(m) = procs.get(&pid) {
                rt.ram_bytes = m.ram_bytes;
                rt.cpu_percent = m.cpu_percent;
            }
        }
    }
    Ok(IpcResponse::ok(meta))
}

#[tauri::command]
pub async fn telemetry_storage(st: State<'_, AppState>, force: Option<bool>) -> Result<IpcResponse<StorageStats>, String> {
    let paths = st.paths.clone();
    let stats = tauri::async_runtime::spawn_blocking(move || get_storage_stats(&paths, force.unwrap_or(false)))
        .await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::ok(stats))
}

#[tauri::command]
pub async fn telemetry_ports(st: State<'_, AppState>) -> Result<IpcResponse<Vec<PortConflict>>, String> {
    let ports = {
        let s = st.settings.read().unwrap();
        [s.apache_port, s.apache_ssl_port, s.mysql_port, 1025, 8025, 6379, 8088]
    };
    let conflicts = tauri::async_runtime::spawn_blocking(move || get_port_conflicts(&ports))
        .await.map_err(|error| error.to_string())?;
    Ok(IpcResponse::ok(conflicts))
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
pub fn jobs_list(st: State<'_, AppState>) -> IpcResponse<Vec<JobSummary>> {
    IpcResponse::ok(st.job_queue.summaries(50))
}

#[tauri::command]
pub fn jobs_logs(st: State<'_, AppState>, id: String) -> IpcResponse<Vec<String>> {
    let lines = st.job_queue.get_logs(&id);
    performance::record(|metrics| metrics.log_bytes += lines.iter().map(|line| line.len() as u64).sum::<u64>());
    IpcResponse::ok(lines)
}

#[tauri::command]
pub async fn jobs_cancel(st: State<'_, AppState>, id: String) -> Result<IpcResponse<bool>, String> {
    let queue = st.job_queue.clone();
    tauri::async_runtime::spawn_blocking(move || IpcResponse::from_result(queue.cancel(&id)))
        .await.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn jobs_clear(st: State<'_, AppState>) -> Result<IpcResponse<Vec<JobSummary>>, String> {
    let queue = st.job_queue.clone();
    tauri::async_runtime::spawn_blocking(move || IpcResponse::from_result(queue.clear_finished()))
        .await.map_err(|error| error.to_string())
}
