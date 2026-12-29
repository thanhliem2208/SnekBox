use snekbox_core::{SnekBoxError, Result};
use snekbox_storage::write_json_atomic;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListeningPort {
    pub port: u16,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessRecord {
    pub pid: u32,
    pub exe: String,
    pub created: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawProcessInfo {
    #[serde(rename = "ProcessId")]
    pub process_id: u32,
    #[serde(rename = "ParentProcessId")]
    pub parent_process_id: u32,
    #[serde(rename = "ExecutablePath")]
    pub executable_path: Option<String>,
    #[serde(rename = "CreationDate")]
    pub creation_date: Option<String>,
}

pub fn parse_netstat(output: &str) -> Vec<ListeningPort> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*TCP\s+\S+:(\d+)\s+\S+\s+LISTENING\s+(\d+)").unwrap()
    });
    output
        .lines()
        .filter_map(|line| {
            let caps = re.captures(line)?;
            let port = caps[1].parse::<u16>().ok()?;
            let pid = caps[2].parse::<u32>().ok()?;
            Some(ListeningPort { port, pid })
        })
        .collect()
}

pub fn list_listening_ports() -> Result<Vec<ListeningPort>> {
    let mut cmd = Command::new("netstat");
    cmd.args(["-ano", "-p", "tcp"]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        return Err(SnekBoxError::Process("Không đọc được danh sách cổng netstat.".into()));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_netstat(&text))
}

pub fn check_port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

pub fn is_port_listening(port: u16) -> bool {
    if !check_port_free(port) {
        return true;
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok()
}

pub async fn wait_for_port_free(port: u16, timeout_ms: u64) -> bool {
    let started = Instant::now();
    loop {
        if check_port_free(port) {
            return true;
        }
        if started.elapsed() >= Duration::from_millis(timeout_ms) {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn wait_for_port_listening(port: u16, timeout_ms: u64) -> Result<()> {
    let started = Instant::now();
    loop {
        if is_port_listening(port) {
            return Ok(());
        }
        if started.elapsed() >= Duration::from_millis(timeout_ms) {
            return Err(SnekBoxError::Service(format!(
                "Quá thời gian chờ cổng {} mở.",
                port
            )));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub fn list_system_processes() -> Result<Vec<RawProcessInfo>> {
    #[cfg(not(target_os = "windows"))]
    {
        return Ok(Vec::new());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let script = "try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch {}; @(Get-CimInstance Win32_Process -Filter \"ExecutablePath IS NOT NULL\" | Select-Object ProcessId,ParentProcessId,ExecutablePath,CreationDate) | ConvertTo-Json -Compress";
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        if !output.status.success() {
            return Ok(Vec::new());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let trimmed = text.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let val: serde_json::Value = serde_json::from_str(trimmed)?;
        if val.is_array() {
            Ok(serde_json::from_value(val)?)
        } else {
            Ok(vec![serde_json::from_value(val)?])
        }
    }
}

pub fn owned_processes(
    records: &[ProcessRecord],
    processes: &[RawProcessInfo],
    bin_dir: &Path,
) -> Vec<ProcessRecord> {
    let Ok(base_canon) = fs::canonicalize(bin_dir) else {
        return Vec::new();
    };
    let sep = std::path::MAIN_SEPARATOR;
    let base_prefix = format!(
        "{}{}",
        base_canon.to_string_lossy().to_ascii_lowercase().trim_end_matches(sep),
        sep
    );
    let self_pid = std::process::id();

    records
        .iter()
        .filter(|rec| {
            if rec.pid == 0 || rec.pid == self_pid || rec.exe.is_empty() || rec.created.is_empty() {
                return false;
            }
            let Ok(exe_canon) = fs::canonicalize(&rec.exe) else {
                return false;
            };
            let exe_lower = exe_canon.to_string_lossy().to_ascii_lowercase();
            if !exe_lower.starts_with(&base_prefix) {
                return false;
            }
            processes.iter().any(|p| {
                if p.process_id != rec.pid {
                    return false;
                }
                let Some(ref p_exe) = p.executable_path else {
                    return false;
                };
                let p_canon = fs::canonicalize(p_exe)
                    .map(|c| c.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_else(|_| p_exe.to_ascii_lowercase());
                p_canon == exe_lower && p.creation_date.as_deref() == Some(rec.created.as_str())
            })
        })
        .cloned()
        .collect()
}

pub fn cleanup_orphans(file: &Path, bin_dir: &Path) -> Result<Vec<u32>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(file)?;
    let records: Vec<ProcessRecord> = serde_json::from_str(&raw).map_err(|_| {
        SnekBoxError::Validation("Danh sách tiến trình cũ không hợp lệ.".into())
    })?;
    let snapshot = list_system_processes()?;
    let owned = owned_processes(&records, &snapshot, bin_dir);
    let mut removed = Vec::new();
    for rec in owned {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("taskkill")
                .args(["/PID", &rec.pid.to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            removed.push(rec.pid);
        }
    }
    let _ = fs::remove_file(file);
    Ok(removed)
}

pub fn remember_processes(file: &Path, bin_dir: &Path, root_pids: &[u32]) -> Result<Vec<ProcessRecord>> {
    if root_pids.is_empty() && !file.exists() {
        return Ok(Vec::new());
    }
    let snapshot = list_system_processes()?;
    let mut selected: HashSet<u32> = root_pids.iter().copied().collect();
    loop {
        let prev = selected.len();
        for p in &snapshot {
            if selected.contains(&p.parent_process_id) {
                selected.insert(p.process_id);
            }
        }
        if selected.len() == prev {
            break;
        }
    }
    let mut records: Vec<ProcessRecord> = if file.exists() {
        fs::read_to_string(file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for p in &snapshot {
        if selected.contains(&p.process_id) {
            if let (Some(exe), Some(created)) = (&p.executable_path, &p.creation_date) {
                records.push(ProcessRecord {
                    pid: p.process_id,
                    exe: exe.clone(),
                    created: created.clone(),
                });
            }
        }
    }
    let owned_vec = owned_processes(&records, &snapshot, bin_dir);
    let dedup: HashMap<u32, ProcessRecord> = owned_vec.into_iter().map(|r| (r.pid, r)).collect();
    let final_records: Vec<ProcessRecord> = dedup.into_values().collect();
    write_json_atomic(file, &final_records, false)?;
    Ok(final_records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_netstat_output() {
        let sample = "
  Proto  Local Address          Foreign Address        State           PID
  TCP    0.0.0.0:80             0.0.0.0:0              LISTENING       4120
  TCP    127.0.0.1:3306         0.0.0.0:0              LISTENING       8824
  TCP    127.0.0.1:50000        127.0.0.1:80           ESTABLISHED     9999
";
        let ports = parse_netstat(sample);
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[0], ListeningPort { port: 80, pid: 4120 });
        assert_eq!(ports[1], ListeningPort { port: 3306, pid: 8824 });
    }

    #[test]
    fn verifies_owned_processes_under_bin() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        let exe = bin.join("apache/httpd.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"bin").unwrap();
        let outside = tmp.path().join("other.exe");
        fs::write(&outside, b"bin").unwrap();

        let rec_ok = ProcessRecord {
            pid: 12345,
            exe: exe.display().to_string(),
            created: "2026-01-01T00:00:00Z".into(),
        };
        let rec_bad_time = ProcessRecord {
            pid: 12346,
            exe: exe.display().to_string(),
            created: "old-time".into(),
        };
        let rec_outside = ProcessRecord {
            pid: 12347,
            exe: outside.display().to_string(),
            created: "2026-01-01T00:00:00Z".into(),
        };
        let procs = vec![
            RawProcessInfo {
                process_id: 12345,
                parent_process_id: 1,
                executable_path: Some(exe.display().to_string()),
                creation_date: Some("2026-01-01T00:00:00Z".into()),
            },
            RawProcessInfo {
                process_id: 12346,
                parent_process_id: 1,
                executable_path: Some(exe.display().to_string()),
                creation_date: Some("reused-pid-time".into()),
            },
            RawProcessInfo {
                process_id: 12347,
                parent_process_id: 1,
                executable_path: Some(outside.display().to_string()),
                creation_date: Some("2026-01-01T00:00:00Z".into()),
            },
        ];
        let owned = owned_processes(&[rec_ok, rec_bad_time, rec_outside], &procs, &bin);
        assert_eq!(owned.len(), 1);
        assert_eq!(owned[0].pid, 12345);
    }
}
