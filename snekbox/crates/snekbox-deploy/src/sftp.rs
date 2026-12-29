use crate::ftp::{missing_file_reply, parse_list_output, FtpEntry};
use snekbox_core::{Result, SnekBoxError};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn escape_batch_arg(val: &str) -> String {
    format!("\"{}\"", val.replace('\\', "/").replace('"', "\\\""))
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
    _dir: tempfile::TempDir,
    script: PathBuf,
}

impl TempAskPass {
    fn create() -> Result<Self> {
        let dir = tempfile::Builder::new().prefix("snekbox-sftp-").tempdir()?;
        #[cfg(target_os = "windows")]
        let script = {
            let bat = dir.path().join("askpass.cmd");
            fs::write(
                &bat,
                concat!(
                    "@echo off\r\n",
                    "\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" ",
                    "-NoProfile -NonInteractive -Command \"",
                    "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); ",
                    "[Console]::WriteLine([Environment]::GetEnvironmentVariable('SNEKBOX_SFTP_PASSWORD'))\"\r\n"
                ),
            )?;
            bat
        };
        #[cfg(not(target_os = "windows"))]
        let script = {
            let sh = dir.path().join("askpass.sh");
            fs::write(
                &sh,
                "#!/bin/sh\nprintf '%s\\n' \"$SNEKBOX_SFTP_PASSWORD\"\n",
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&sh, fs::Permissions::from_mode(0o700))?;
            }
            sh
        };
        Ok(Self { _dir: dir, script })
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
            return Err(SnekBoxError::Validation(
                "Vui lòng nhập đầy đủ SFTP Host và User.".into(),
            ));
        }
        if password.contains(['\r', '\n', '\0']) {
            return Err(SnekBoxError::Validation(
                "Mật khẩu SFTP chứa ký tự điều khiển không hỗ trợ.".into(),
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

    fn prepare_batch(
        &self,
        commands: &[String],
    ) -> Result<(Command, tempfile::NamedTempFile, Option<TempAskPass>)> {
        let batch_file = tempfile::NamedTempFile::new()?;
        let payload = format!("{}\n", commands.join("\n"));
        fs::write(batch_file.path(), payload.as_bytes())?;

        let ask_pass = if !self.password.is_empty() {
            Some(TempAskPass::create()?)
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
            &batch_file.path().display().to_string(),
            "--",
            &format!("{}@{}", self.user, self.host),
        ]);
        if let Some(ref ask) = ask_pass {
            cmd.env("SNEKBOX_SFTP_PASSWORD", &self.password)
                .env("SSH_ASKPASS", &ask.script)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("DISPLAY", "snekbox:0");
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        Ok((cmd, batch_file, ask_pass))
    }

    fn batch_output(output: std::io::Result<std::process::Output>) -> Result<String> {
        let output = output
            .map_err(|e| SnekBoxError::Service(format!("Không chạy được lệnh SFTP: {}", e)))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(SnekBoxError::Service(if err.is_empty() {
                format!("SFTP thoát với mã {:?}", output.status.code())
            } else {
                err
            }));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn run_batch(&self, commands: &[String]) -> Result<String> {
        let (mut command, _batch, _ask_pass) = self.prepare_batch(commands)?;
        Self::batch_output(command.output())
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
            "snekbox-sftp-dl-{}.tmp",
            &Uuid::new_v4().simple().to_string()[..12]
        ));
        let res = self.run_batch(&[format!(
            "get {} {}",
            escape_batch_arg(&norm),
            escape_batch_arg(&tmp.display().to_string())
        )]);
        let bytes = if res.is_ok() {
            fs::read(&tmp).ok()
        } else {
            None
        };
        let _ = fs::remove_file(&tmp);
        res?;
        bytes.ok_or_else(|| SnekBoxError::Service("Không đọc được file tải qua SFTP.".into()))
    }

    fn put_command(remote_path: &str, path: &Path) -> String {
        format!(
            "put {} {}",
            escape_batch_arg(&path.display().to_string()),
            escape_batch_arg(&normalize_posix(remote_path))
        )
    }

    pub fn upload_bytes(&mut self, remote_path: &str, data: &[u8]) -> Result<()> {
        let tmp = tempfile::NamedTempFile::new()?;
        fs::write(tmp.path(), data)?;
        self.upload_file(remote_path, tmp.path())
    }

    pub fn upload_file(&mut self, remote_path: &str, path: &Path) -> Result<()> {
        let norm = normalize_posix(remote_path);
        if let Some(slash) = norm.rfind('/') {
            let parent = &norm[..slash];
            if !parent.is_empty() {
                let _ = self.mkdir_p(parent);
            }
        }
        self.run_batch(&[Self::put_command(&norm, path)])?;
        Ok(())
    }

    pub async fn upload_file_atomic(&self, remote_path: &str, path: &Path) -> Result<()> {
        let staging = format!("{remote_path}.part");
        self.stage_file(
            &staging,
            path,
            true,
            &tokio_util::sync::CancellationToken::new(),
        )
        .await?;
        self.rename_staged_file(&staging, remote_path).await
    }

    pub(crate) async fn stage_file(
        &self,
        remote_path: &str,
        path: &Path,
        initialize_parent: bool,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let norm = normalize_posix(remote_path);
        let mut commands = Vec::new();
        if let Some((parent, _)) = norm.rsplit_once('/').filter(|_| initialize_parent) {
            let mut directory = String::new();
            for part in parent.split('/').filter(|part| !part.is_empty()) {
                directory.push('/');
                directory.push_str(part);
                commands.push(format!("-mkdir {}", escape_batch_arg(&directory)));
            }
        }
        commands.push(Self::put_command(&norm, path));
        self.run_transfer_batch(&commands, cancel).await
    }

    pub(crate) async fn rename_staged_file(&self, staging: &str, target: &str) -> Result<()> {
        self.run_transfer_batch(
            &[format!(
                "rename {} {}",
                escape_batch_arg(&normalize_posix(staging)),
                escape_batch_arg(&normalize_posix(target))
            )],
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
    }

    pub(crate) async fn remove_staging_file(&self, path: &str) -> Result<()> {
        self.run_transfer_batch(
            &[format!("rm {}", escape_batch_arg(&normalize_posix(path)))],
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
    }

    async fn run_transfer_batch(
        &self,
        commands: &[String],
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        use std::process::Stdio;
        use tokio::io::AsyncReadExt;

        let (command, _batch, _ask_pass) = self.prepare_batch(commands)?;
        let mut child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stderr = child.stderr.take().unwrap();
        let capture = async {
            let mut message = Vec::new();
            (&mut stderr)
                .take(16 * 1024)
                .read_to_end(&mut message)
                .await?;
            tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
            Ok::<_, std::io::Error>(message)
        };
        let output = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(SnekBoxError::Process("Đã hủy truyền tệp SFTP.".into()));
            }
            result = async { tokio::try_join!(child.wait(), capture) } => result?,
        };
        Self::batch_output(Ok(std::process::Output {
            status: output.0,
            stdout: Vec::new(),
            stderr: output.1,
        }))?;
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

    pub(crate) async fn download_into_file(
        &self,
        remote_path: &str,
        path: &Path,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let command = format!(
            "get {} {}",
            escape_batch_arg(&normalize_posix(remote_path)),
            escape_batch_arg(&path.display().to_string())
        );
        match self.run_transfer_batch(&[command], cancel).await {
            Err(SnekBoxError::Service(message)) if missing_file_reply(&message) => {
                Err(SnekBoxError::NotFound(remote_path.to_owned()))
            }
            result => result,
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn askpass_preserves_password_without_writing_it_to_disk() {
        let password = "mot-mat-khau-&|%$-tiếng Việt";
        let client = SftpClient::new("localhost", 22, "test", password).unwrap();
        let (command, _, helper) = client.prepare_batch(&["pwd".into()]).unwrap();
        let helper = helper.unwrap();
        assert!(!fs::read_to_string(&helper.script)
            .unwrap()
            .contains(password));
        assert_eq!(
            fs::read_dir(helper.script.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        assert!(command.get_envs().any(|(name, value)| {
            name == "SNEKBOX_SFTP_PASSWORD" && value.is_some_and(|value| value == password)
        }));
        let output = Command::new("cmd.exe")
            .args(["/D", "/C"])
            .arg(&helper.script)
            .env("SNEKBOX_SFTP_PASSWORD", password)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout)
                .unwrap()
                .trim_end_matches(['\r', '\n']),
            password
        );
    }
}
