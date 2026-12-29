use crate::ports::list_listening_ports;
use chrono::Utc;
use snekbox_core::{
    CpuMetrics, DiskMetrics, PortConflict, RamMetrics, StorageStats, SystemMetrics,
};
use snekbox_storage::{dir_size_estimate, WorkspacePaths};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::{Disks, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, CpuRefreshKind, MemoryRefreshKind};

#[derive(Default)]
struct StorageCache {
    root: PathBuf,
    at: Option<Instant>,
    data: Option<StorageStats>,
}

#[derive(Clone, Debug)]
pub struct ProcMetric {
    pub pid: u32,
    pub name: String,
    pub ram_bytes: u64,
    pub cpu_percent: Option<f64>,
}

fn system_handle() -> &'static Mutex<System> {
    static SYS: OnceLock<Mutex<System>> = OnceLock::new();
    SYS.get_or_init(|| {
        Mutex::new(System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        ))
    })
}

fn storage_cache() -> &'static Mutex<StorageCache> {
    static CACHE: OnceLock<Mutex<StorageCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(StorageCache::default()))
}

pub fn get_system_metrics(root_path: &Path) -> SystemMetrics {
    let mut sys = system_handle().lock().unwrap();
    sys.refresh_cpu_usage();
    sys.refresh_memory();

    let cpu_percent = sys.global_cpu_usage().round().clamp(0.0, 100.0) as u32;
    let cores = sys.cpus().len().max(1);

    let total_mem = sys.total_memory();
    let used_mem = sys.used_memory();
    let free_mem = total_mem.saturating_sub(used_mem);
    let ram_percent = if total_mem > 0 {
        ((used_mem as f64 / total_mem as f64) * 100.0).round() as u32
    } else {
        0
    };
    drop(sys);

    let disk = get_disk_metrics(root_path);
    SystemMetrics {
        at: Utc::now().timestamp_millis(),
        cpu: CpuMetrics {
            percent: cpu_percent,
            cores,
        },
        ram: RamMetrics {
            total_bytes: total_mem,
            used_bytes: used_mem,
            free_bytes: free_mem,
            percent: ram_percent,
        },
        disk,
    }
}

fn get_disk_metrics(root_path: &Path) -> DiskMetrics {
    static DISKS: OnceLock<Mutex<Option<(Instant, Disks)>>> = OnceLock::new();
    let mut cache = DISKS.get_or_init(|| Mutex::new(None)).lock().unwrap();
    if cache.as_ref().is_none_or(|(at, _)| at.elapsed() >= Duration::from_secs(30)) {
        *cache = Some((Instant::now(), Disks::new_with_refreshed_list()));
    }
    let disks = &cache.as_ref().unwrap().1;
    let root_lower = root_path.to_string_lossy().to_ascii_lowercase();
    let chosen = disks
        .iter()
        .filter(|d| {
            let mount = d.mount_point().to_string_lossy().to_ascii_lowercase();
            root_lower.starts_with(&mount)
        })
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .or_else(|| disks.iter().next());

    if let Some(d) = chosen {
        let total = d.total_space();
        let free = d.available_space();
        let used = total.saturating_sub(free);
        let percent = if total > 0 {
            ((used as f64 / total as f64) * 100.0).round() as u32
        } else {
            0
        };
        DiskMetrics {
            total_bytes: total,
            free_bytes: free,
            used_bytes: used,
            percent,
        }
    } else {
        DiskMetrics {
            total_bytes: 0,
            free_bytes: 0,
            used_bytes: 0,
            percent: 0,
        }
    }
}

pub fn get_storage_stats(paths: &WorkspacePaths, force: bool) -> StorageStats {
    let requested_at = Instant::now();
    let mut cache = storage_cache().lock().unwrap();
    if cache.root == paths.root {
        if let (Some(at), Some(data)) = (cache.at, &cache.data) {
            if at >= requested_at || (!force && at.elapsed() < Duration::from_secs(60)) {
                return data.clone();
            }
        }
    }
    let mut estimated = false;
    let mut measure = |path: &Path| {
        let (bytes, partial) = dir_size_estimate(path, 25_000);
        estimated |= partial;
        bytes
    };
    let db_bytes = measure(&paths.data.join("mariadb"))
        .saturating_add(measure(&paths.data.join("mysql")));
    let stats = StorageStats {
        www_bytes: measure(&paths.www),
        database_bytes: db_bytes,
        backups_bytes: measure(&paths.backups),
        logs_bytes: measure(&paths.logs),
        cache_bytes: measure(&paths.runtime),
        measured_at: Utc::now().to_rfc3339(),
        estimated,
    };
    cache.root = paths.root.clone();
    cache.at = Some(Instant::now());
    cache.data = Some(stats.clone());
    stats
}

pub fn get_process_metrics(pids: &[u32]) -> HashMap<u32, ProcMetric> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let target: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    static PROCESSES: OnceLock<Mutex<System>> = OnceLock::new();
    let mut sys = PROCESSES.get_or_init(|| Mutex::new(System::new())).lock().unwrap();
    if sys.processes().len() > 128 {
        *sys = System::new();
    }
    if sys.cpus().is_empty() {
        sys.refresh_cpu_list(CpuRefreshKind::nothing().with_cpu_usage());
    }
    let cores = sys.cpus().len().max(1) as f64;
    let previous: HashMap<_, _> = target.iter().filter_map(|pid| {
        sys.process(*pid).map(|p| (*pid, p.start_time()))
    }).collect();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&target),
        true,
        ProcessRefreshKind::nothing().with_memory().with_cpu(),
    );
    let mut out = HashMap::new();
    for raw_pid in pids {
        if let Some(proc_info) = sys.process(Pid::from_u32(*raw_pid)) {
            out.insert(
                *raw_pid,
                ProcMetric {
                    pid: *raw_pid,
                    name: proc_info.name().to_string_lossy().into_owned(),
                    ram_bytes: proc_info.memory(),
                    cpu_percent: previous.get(&proc_info.pid()).filter(|&&start| start == proc_info.start_time())
                        .map(|_| (f64::from(proc_info.cpu_usage()) / cores).clamp(0.0, 100.0)),
                },
            );
        }
    }
    out
}

pub fn get_port_conflicts(ports: &[u16]) -> Vec<PortConflict> {
    let target: HashSet<u16> = ports.iter().copied().filter(|p| *p > 0).collect();
    if target.is_empty() {
        return Vec::new();
    }
    let Ok(listening) = list_listening_ports() else {
        return Vec::new();
    };
    let matches: Vec<_> = listening
        .into_iter()
        .filter(|item| target.contains(&item.port))
        .collect();
    if matches.is_empty() {
        return Vec::new();
    }
    let pids: Vec<Pid> = matches.iter().map(|m| Pid::from_u32(m.pid)).collect();
    let mut names = System::new();
    names.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, ProcessRefreshKind::nothing());
    matches
        .into_iter()
        .map(|m| PortConflict {
            port: m.port,
            pid: m.pid,
            process_name: names
                .process(Pid::from_u32(m.pid))
                .map(|p| p.name().to_string_lossy().into_owned())
                .unwrap_or_default(),
        })
        .collect()
}
