use chrono::Utc;
use snekbox_core::{SnekBoxError, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LockPayload {
    pid: u32,
    created_at: String,
    workspace_id: String,
}

pub struct WorkspaceLock {
    path: PathBuf,
    pid: u32,
    _compatibility_guard: Option<Box<WorkspaceLock>>,
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {}", pid), "/NH", "/FO", "CSV"])
            .creation_flags(0x08000000)
            .output();
        if let Ok(output) = out {
            let text = String::from_utf8_lossy(&output.stdout);
            return text.contains(&format!("\"{}\"", pid));
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        Path::new(&format!("/proc/{}", pid)).exists()
    }
}

impl WorkspaceLock {
    pub fn acquire(lock_path: &Path, workspace_id: &str) -> Result<Self> {
        let compatibility_guard = if lock_path.file_name().and_then(|name| name.to_str()) == Some(".snekbox.lock") {
            Some(Box::new(Self::acquire(&lock_path.with_file_name(".mystack.lock"), workspace_id)?))
        } else {
            None
        };
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let current_pid = std::process::id();
        for _ in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(lock_path) {
                Ok(mut f) => {
                    let payload = LockPayload {
                        pid: current_pid,
                        created_at: Utc::now().to_rfc3339(),
                        workspace_id: workspace_id.to_string(),
                    };
                    f.write_all(serde_json::to_string_pretty(&payload)?.as_bytes())?;
                    f.sync_all()?;
                    return Ok(Self {
                        path: lock_path.to_path_buf(),
                        pid: current_pid,
                        _compatibility_guard: compatibility_guard,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(raw) = fs::read_to_string(lock_path) {
                        if let Ok(existing) = serde_json::from_str::<LockPayload>(&raw) {
                            if process_alive(existing.pid) {
                                return Err(SnekBoxError::Conflict(format!(
                                    "Workspace đang được mở bởi một phiên SnekBox khác (PID {}).",
                                    existing.pid
                                )));
                            }
                        }
                    }
                    let _ = fs::remove_file(lock_path);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(SnekBoxError::Conflict(
            "Không thể khóa workspace sau nhiều lần thử.".into(),
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkspaceLock {
    fn drop(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.path) {
            if let Ok(payload) = serde_json::from_str::<LockPayload>(&raw) {
                if payload.pid == self.pid {
                    let _ = fs::remove_file(&self.path);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prevents_legacy_and_current_writers_from_sharing_v1_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join(".mystack.lock");
        let current = tmp.path().join(".snekbox.lock");
        let old_guard = WorkspaceLock::acquire(&legacy, "v1").unwrap();
        assert!(WorkspaceLock::acquire(&current, "v1").is_err());
        drop(old_guard);
        let guard = WorkspaceLock::acquire(&current, "v1").unwrap();
        assert!(current.exists());
        assert!(legacy.exists());
        assert!(WorkspaceLock::acquire(&legacy, "v1").is_err());
        assert!(WorkspaceLock::acquire(&current, "v1").is_err());
        drop(guard);
        assert!(!current.exists());
        assert!(!legacy.exists());
    }

    #[test]
    fn acquires_blocks_second_writer_and_releases_on_drop() {
        let tmp = tempfile::tempdir().unwrap();
        let lock_file = tmp.path().join("workspace.lock");
        let guard = WorkspaceLock::acquire(&lock_file, "ws-1").unwrap();
        assert!(lock_file.exists());
        let second = WorkspaceLock::acquire(&lock_file, "ws-1");
        assert!(second.is_err());
        drop(guard);
        assert!(!lock_file.exists());
    }
}
