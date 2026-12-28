use crate::ftp::{parse_list_output, FtpEntry};
use mystack_core::{MyStackError, Result};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use uuid::Uuid;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn escape_batch_arg(val: &str) -> String {
    format!(
        "\"{}\"",
        val.replace('\\', "/").replace('"', "\\\"")
    )
}

fn normalize_posix(remote_path: &str) -> String {
    let raw = remote_path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop();
        } else {
            parts.push(seg);
        }
    }
    if parts.is_empty() {
        "/".into()
    } else {
        format!("/{}", parts.join("/"))
    }
}

struct TempAskPass {
    dir: PathBuf,
    script: PathBuf,
}

impl TempAskPass {
    fn create(password: &str) -> Result<Self> {
        let id = &Uuid::new_v4().simple().to_string()[..12];
        let dir = std::env::temp_dir().join(format!("mystack-sftp-{}", id));
        fs::create_dir_all(&dir)?;
        let pw_file = dir.join(format!("pw_{}.txt", id));
        fs::write(&pw_file, password.as_bytes())?;
        #[cfg(target_os = "windows")]
        let script = {
            let bat = dir.join(format!("ask_{}.cmd", id));
            fs::write(&bat, format!("@echo off\r\ntype \"{}\"\r\n", pw_file.display()))?;
            bat
        };
        #[cfg(not(target_os = "windows"))]
        let script = {
            let sh = dir.join(format!("ask_{}.sh", id));
            fs::write(&sh, format!("#!/bin/sh\ncat \"{}\"\n", pw_file.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(&sh)?.permissions();
                perms.set_mode(0o700);
                fs::set_permissions(&sh, perms)?;
            }
            sh
        };
        Ok(Self { dir, script })
    }
}

impl Drop for TempAskPass {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub struct SftpClient {
    host: String,
    port: u16,
    user: String,
    password: String,
    verified_dirs: HashSet<String>,
}

impl SftpClient {
    pub fn new(host: &str, port: u16, user: &str, password: &str) -> Result<Self> {
        if host.trim().is_empty() || user.trim().is_empty() {
            return Err(MyStackError::Validation(
                "Vui lòng nhập đầy đủ SFTP Host và User.".into(),
            ));
        }
        Ok(Self {
            host: host.trim().to_string(),
            port: if port == 0 { 22 } else { port },
            user: user.trim().to_string(),
            password: password.to_string(),
            verified_dirs: HashSet::new(),
        })
    }

    fn run_batch(&self, commands: &[String]) -> Result<String> {
        let batch_file = std::env::temp_dir().join(format!(
            "mystack-sftp-batch-{}.txt",
            &Uuid::new_v4().simple().to_string()[..12]
        ));
        let payload = format!("{}\n", commands.join("\n"));
        fs::write(&batch_file, payload.as_bytes())?;

        let ask_pass = if !self.password.is_empty() {
            Some(TempAskPass::create(&self.password)?)
        } else {
            None
        };

        let bin = if cfg!(target_os = "windows") {
            "sftp.exe"
        } else {
            "sftp"
        };
        let mut cmd = Command::new(bin);
        cmd.args([
            "-P",
            &self.port.to_string(),
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
            "ConnectTimeout=15",
            "-o",
            if self.password.is_empty() {
                "BatchMode=yes"
            } else {
                "BatchMode=no"
            },
            "-b",
            &batch_file.display().to_string(),
            &format!("{}@{}", self.user, self.host),
        ]);
        if let Some(ref ask) = ask_pass {
            cmd.env("SSH_ASKPASS", &ask.script)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("DISPLAY", "mystack:0");
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output = cmd.output();
        let _ = fs::remove_file(&batch_file);
        let output = output.map_err(|e| {
            MyStackError::Service(format!("Không chạy được lệnh SFTP ({}): {}", bin, e))
        })?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(MyStackError::Service(if err.is_empty() {
                format!("SFTP thoát với mã {:?}", output.status.code())
            } else {
                err
            }));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn connect(&self) -> Result<()> {
        let _ = self.run_batch(&["pwd".to_string()])?;
        Ok(())
    }

    pub fn mkdir_p(&mut self, remote_dir: &str) -> Result<()> {
        let norm = normalize_posix(remote_dir);
        if norm == "/" || self.verified_dirs.contains(&norm) {
            return Ok(());
        }
        let mut current = String::new();
        let mut cmds = Vec::new();
        for seg in norm.split('/').filter(|s| !s.is_empty()) {
            current.push('/');
            current.push_str(seg);
            if self.verified_dirs.insert(current.clone()) {
                cmds.push(format!("-mkdir {}", escape_batch_arg(&current)));
            }
        }
        if !cmds.is_empty() {
            let _ = self.run_batch(&cmds)?;
        }
        Ok(())
    }

    pub fn list(&self, remote_dir: &str) -> Result<Vec<FtpEntry>> {
        let norm = normalize_posix(remote_dir);
        let stdout = self.run_batch(&[format!("ls -la {}", escape_batch_arg(&norm))])?;
        Ok(parse_list_output(&stdout))
    }

    pub fn download_bytes(&self, remote_path: &str) -> Result<Vec<u8>> {
        let norm = normalize_posix(remote_path);
        let tmp = std::env::temp_dir().join(format!(
            "mystack-sftp-dl-{}.tmp",
            &Uuid::new_v4().simple().to_string()[..12]
        ));
        let res = self.run_batch(&[format!(
            "get {} {}",
            escape_batch_arg(&norm),
            escape_batch_arg(&tmp.display().to_string())
        )]);
        let bytes = if res.is_ok() { fs::read(&tmp).ok() } else { None };
        let _ = fs::remove_file(&tmp);
        res?;
        bytes.ok_or_else(|| MyStackError::Service("Không đọc được file tải qua SFTP.".into()))
    }

    pub fn upload_bytes(&mut self, remote_path: &str, data: &[u8]) -> Result<()> {
        let norm = normalize_posix(remote_path);
        if let Some(slash) = norm.rfind('/') {
            let parent = &norm[..slash];
            if !parent.is_empty() {
                let _ = self.mkdir_p(parent);
            }
        }
        let tmp = std::env::temp_dir().join(format!(
            "mystack-sftp-up-{}.tmp",
            &Uuid::new_v4().simple().to_string()[..12]
        ));
        fs::write(&tmp, data)?;
        let res = self.run_batch(&[format!(
            "put {} {}",
            escape_batch_arg(&tmp.display().to_string()),
            escape_batch_arg(&norm)
        )]);
        let _ = fs::remove_file(&tmp);
        res?;
        Ok(())
    }

    pub fn delete_file(&self, remote_path: &str) -> Result<()> {
        let norm = normalize_posix(remote_path);
        let _ = self.run_batch(&[format!("rm {}", escape_batch_arg(&norm))])?;
        Ok(())
    }

    pub fn remove_dir(&self, remote_dir: &str) -> Result<()> {
        let norm = normalize_posix(remote_dir);
        let _ = self.run_batch(&[format!("rmdir {}", escape_batch_arg(&norm))])?;
        Ok(())
    }
}
