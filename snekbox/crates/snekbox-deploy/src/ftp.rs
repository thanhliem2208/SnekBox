use regex::Regex;
use serde::{Deserialize, Serialize};
use snekbox_core::{Result, SnekBoxError};
use std::path::Path;
use std::sync::OnceLock;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FtpEntry {
    pub name: String,
    pub is_directory: bool,
    pub size: u64,
    pub modified: String,
}

pub fn parse_list_output(raw: &str) -> Vec<FtpEntry> {
    static UNIX_RE: OnceLock<Regex> = OnceLock::new();
    static WIN_RE: OnceLock<Regex> = OnceLock::new();
    let unix_re = UNIX_RE.get_or_init(|| {
        Regex::new(
            r"^([dlrwxstST-]{10})\s+\d+\s+\S+\s+\S+\s+(\d+)\s+([A-Za-z]{3}\s+\d+\s+[\d:]+)\s+(.+)$",
        )
        .unwrap()
    });
    let win_re = WIN_RE.get_or_init(|| {
        Regex::new(r"^(\d{2}-\d{2}-\d{2,4}\s+\d{2}:\d{2}(?:AM|PM)?)\s+(<DIR>|\d+)\s+(.+)$").unwrap()
    });

    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(caps) = unix_re.captures(trimmed) {
            let perms = &caps[1];
            let name = caps[4].trim().to_string();
            if name == "." || name == ".." {
                continue;
            }
            entries.push(FtpEntry {
                name,
                is_directory: perms.starts_with('d'),
                size: caps[2].parse::<u64>().unwrap_or(0),
                modified: caps[3].to_string(),
            });
            continue;
        }
        if let Some(caps) = win_re.captures(trimmed) {
            let kind_or_size = &caps[2];
            let name = caps[3].trim().to_string();
            if name == "." || name == ".." {
                continue;
            }
            let is_dir = kind_or_size.eq_ignore_ascii_case("<DIR>");
            entries.push(FtpEntry {
                name,
                is_directory: is_dir,
                size: if is_dir {
                    0
                } else {
                    kind_or_size.parse::<u64>().unwrap_or(0)
                },
                modified: caps[1].to_string(),
            });
        }
    }
    entries.sort_by(|a, b| {
        b.is_directory.cmp(&a.is_directory).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    entries
}

pub struct FtpClient {
    reader: BufReader<TcpStream>,
    host: String,
}

impl FtpClient {
    pub async fn connect(host: &str, port: u16) -> Result<Self> {
        let addr = format!("{}:{}", host.trim(), port);
        let stream = TcpStream::connect(&addr).await.map_err(|e| {
            SnekBoxError::Service(format!("Không kết nối được FTP {}: {}", addr, e))
        })?;
        let mut client = Self {
            reader: BufReader::new(stream),
            host: host.trim().to_string(),
        };
        let (code, msg) = client.read_reply().await?;
        if code != 220 {
            return Err(SnekBoxError::Service(format!(
                "FTP lỗi chào: {} {}",
                code, msg
            )));
        }
        Ok(client)
    }

    async fn read_reply(&mut self) -> Result<(u16, String)> {
        let mut first = String::new();
        let n = self.reader.read_line(&mut first).await?;
        if n == 0 {
            return Err(SnekBoxError::Service(
                "Kết nối FTP đã đóng đột ngột.".into(),
            ));
        }
        let code = first
            .get(0..3)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let mut full = first.clone();
        if !(100..600).contains(&code) {
            return Err(SnekBoxError::Service("Phản hồi FTP không hợp lệ.".into()));
        }
        if first.as_bytes().get(3) == Some(&b'-') {
            let end_prefix = format!("{:03} ", code);
            loop {
                let mut line = String::new();
                let r = self.reader.read_line(&mut line).await?;
                if r == 0 {
                    break;
                }
                full.push_str(&line);
                if line.starts_with(&end_prefix) {
                    break;
                }
            }
        }
        Ok((code, full.trim().to_string()))
    }

    async fn send_cmd(&mut self, cmd: &str) -> Result<(u16, String)> {
        if cmd.chars().any(char::is_control) {
            return Err(SnekBoxError::Validation(
                "Tham số FTP chứa ký tự điều khiển.".into(),
            ));
        }
        let line = format!("{}\r\n", cmd);
        self.reader.get_mut().write_all(line.as_bytes()).await?;
        self.read_reply().await
    }

    pub async fn login(&mut self, user: &str, pass: &str) -> Result<()> {
        let (code, _) = self.send_cmd(&format!("USER {}", user)).await?;
        let code = if code == 331 {
            self.send_cmd(&format!("PASS {}", pass)).await?.0
        } else {
            code
        };
        if code != 230 {
            return Err(SnekBoxError::Service(format!(
                "Đăng nhập FTP thất bại ({code})."
            )));
        }
        let (code, _) = self.send_cmd("TYPE I").await?;
        if code != 200 {
            return Err(SnekBoxError::Service(
                "Host không chấp nhận truyền tệp FTP nhị phân.".into(),
            ));
        }
        Ok(())
    }

    async fn open_pasv(&mut self) -> Result<TcpStream> {
        let (code, msg) = self.send_cmd("PASV").await?;
        if code != 227 {
            return Err(SnekBoxError::Service(format!(
                "FTP PASV lỗi: {} {}",
                code, msg
            )));
        }
        static PASV_RE: OnceLock<Regex> = OnceLock::new();
        let re =
            PASV_RE.get_or_init(|| Regex::new(r"\((\d+),(\d+),(\d+),(\d+),(\d+),(\d+)\)").unwrap());
        let caps = re
            .captures(&msg)
            .ok_or_else(|| SnekBoxError::Service("Không phân tích được phản hồi PASV.".into()))?;
        let bad_port = |_| SnekBoxError::Service("Cổng PASV không hợp lệ.".into());
        let p1 = caps[5].parse::<u8>().map_err(bad_port)?;
        let p2 = caps[6].parse::<u8>().map_err(bad_port)?;
        let port = u16::from_be_bytes([p1, p2]);
        let ip = format!("{}.{}.{}.{}", &caps[1], &caps[2], &caps[3], &caps[4]);
        let target = if ip == "0.0.0.0" || ip.starts_with("127.") {
            format!("{}:{}", self.host, port)
        } else {
            format!("{}:{}", ip, port)
        };
        TcpStream::connect(&target).await.map_err(|e| {
            SnekBoxError::Service(format!("Lỗi mở kênh dữ liệu FTP {}: {}", target, e))
        })
    }

    pub async fn list(&mut self, dir: &str) -> Result<Vec<FtpEntry>> {
        let raw = self.list_raw(dir, None).await?;
        Ok(parse_list_output(&String::from_utf8_lossy(&raw)))
    }

    async fn list_raw(&mut self, args: &str, limit: Option<u64>) -> Result<Vec<u8>> {
        let mut data = self.open_pasv().await?;
        let (code, msg) = self.send_cmd(&format!("LIST {}", args)).await?;
        if code >= 400 {
            return Err(SnekBoxError::Service(format!("LIST lỗi: {} {}", code, msg)));
        }
        let mut raw = Vec::new();
        if let Some(limit) = limit {
            (&mut data).take(limit + 1).read_to_end(&mut raw).await?;
            tokio::io::copy(&mut data, &mut tokio::io::sink()).await?;
        } else {
            data.read_to_end(&mut raw).await?;
        }
        drop(data);
        let (done_code, done_msg) = self.read_reply().await?;
        if !(200..300).contains(&done_code) {
            return Err(SnekBoxError::Service(format!(
                "LIST: {} {}",
                done_code, done_msg
            )));
        }
        if limit.is_some_and(|limit| raw.len() as u64 > limit) {
            return Err(SnekBoxError::Service(
                "Danh sách FTP vượt giới hạn xác nhận bản sao.".into(),
            ));
        }
        Ok(raw)
    }

    pub async fn size(&mut self, remote_path: &str) -> Result<Option<u64>> {
        let (code, msg) = self.send_cmd(&format!("SIZE {}", remote_path)).await?;
        if code == 213 {
            let val = msg
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u64>().ok());
            Ok(val)
        } else {
            Ok(None)
        }
    }

    pub async fn download_bytes(&mut self, remote_path: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.download_to(remote_path, &mut bytes).await?;
        Ok(bytes)
    }

    async fn download_to(
        &mut self,
        remote_path: &str,
        mut output: impl AsyncWrite + Unpin,
    ) -> Result<()> {
        let mut data = self.open_pasv().await?;
        let (code, msg) = self.send_cmd(&format!("RETR {}", remote_path)).await?;
        if !matches!(code, 125 | 150) {
            drop(data);
            if code == 550 && missing_file_reply(&msg) {
                return Err(SnekBoxError::NotFound(remote_path.to_owned()));
            }
            return Err(SnekBoxError::Service(format!("RETR lỗi: {} {}", code, msg)));
        }
        let copied = tokio::io::copy(&mut data, &mut output).await;
        drop(data);
        let (done_code, done_msg) = self.read_reply().await?;
        copied?;
        if !matches!(done_code, 226 | 250) {
            return Err(SnekBoxError::Service(format!(
                "RETR kết thúc lỗi: {} {}",
                done_code, done_msg
            )));
        }
        output.flush().await?;
        Ok(())
    }

    pub async fn upload_bytes(&mut self, remote_path: &str, bytes: &[u8]) -> Result<()> {
        self.upload_reader(remote_path, bytes).await
    }

    async fn upload_reader(
        &mut self,
        remote_path: &str,
        mut source: impl AsyncRead + Unpin,
    ) -> Result<()> {
        let mut data = self.open_pasv().await?;
        let (code, msg) = self.send_cmd(&format!("STOR {}", remote_path)).await?;
        if !matches!(code, 125 | 150) {
            return Err(SnekBoxError::Service(format!("STOR lỗi: {} {}", code, msg)));
        }
        tokio::io::copy(&mut source, &mut data).await?;
        data.shutdown().await?;
        drop(data);
        let (done_code, done_msg) = self.read_reply().await?;
        if !matches!(done_code, 226 | 250) {
            return Err(SnekBoxError::Service(format!(
                "STOR kết thúc lỗi: {} {}",
                done_code, done_msg
            )));
        }
        Ok(())
    }

    pub async fn mkdir(&mut self, remote_dir: &str) -> Result<()> {
        let _ = self.send_cmd(&format!("MKD {}", remote_dir)).await?;
        Ok(())
    }

    pub async fn mkdir_p(&mut self, remote_dir: &str) -> Result<()> {
        let mut acc = String::new();
        for seg in remote_dir
            .replace('\\', "/")
            .split('/')
            .filter(|s| !s.is_empty())
        {
            acc.push('/');
            acc.push_str(seg);
            let _ = self.mkdir(&acc).await;
        }
        Ok(())
    }

    pub async fn delete_file(&mut self, remote_path: &str) -> Result<()> {
        let (code, msg) = self.send_cmd(&format!("DELE {}", remote_path)).await?;
        if code >= 400 {
            return Err(SnekBoxError::Service(format!("DELE lỗi: {} {}", code, msg)));
        }
        Ok(())
    }

    pub async fn remove_dir(&mut self, remote_dir: &str) -> Result<()> {
        let (code, msg) = self.send_cmd(&format!("RMD {}", remote_dir)).await?;
        if code >= 400 {
            return Err(SnekBoxError::Service(format!("RMD lỗi: {} {}", code, msg)));
        }
        Ok(())
    }

    pub async fn quit(&mut self) {
        let _ = self.send_cmd("QUIT").await;
    }
}

pub(crate) fn missing_file_reply(message: &str) -> bool {
    let line = message.trim().lines().last().unwrap_or_default();
    let message = line
        .strip_prefix("550 ")
        .unwrap_or(line)
        .trim_end_matches('.')
        .to_ascii_lowercase();
    message.ends_with("no such file")
        || message.ends_with("no such file or directory")
        || message.ends_with("cannot find the file specified")
        || message.ends_with("file not found")
        || message.ends_with("not found") && message.starts_with("file ")
}

pub enum RemoteClient {
    Ftp(FtpClient),
    Sftp(crate::sftp::SftpClient),
}

pub(crate) fn normalize_protocol(protocol: &str) -> Result<&'static str> {
    match protocol.trim().to_ascii_lowercase().as_str() {
        "ftp" => Ok("ftp"),
        "sftp" => Ok("sftp"),
        "ftps" => Err(SnekBoxError::Validation("FTPS chưa được hỗ trợ.".into())),
        _ => Err(SnekBoxError::Validation(
            "Giao thức deploy không hợp lệ.".into(),
        )),
    }
}

impl RemoteClient {
    pub async fn connect_from(
        protocol: &str,
        host: &str,
        port: u16,
        user: &str,
        pass: &str,
    ) -> Result<Self> {
        if normalize_protocol(protocol)? == "sftp" {
            let eff_port = if port == 0 { 22 } else { port };
            let sftp = crate::sftp::SftpClient::new(host, eff_port, user, pass)?;
            tokio::task::spawn_blocking(move || {
                sftp.connect()?;
                Ok(Self::Sftp(sftp))
            })
            .await
            .map_err(|error| SnekBoxError::Process(error.to_string()))?
        } else {
            let eff_port = if port == 0 { 21 } else { port };
            let mut ftp = FtpClient::connect(host, eff_port).await?;
            ftp.login(user, pass).await?;
            Ok(Self::Ftp(ftp))
        }
    }

    pub async fn list(&mut self, dir: &str) -> Result<Vec<FtpEntry>> {
        match self {
            Self::Ftp(c) => c.list(dir).await,
            Self::Sftp(c) => c.list(dir),
        }
    }

    pub async fn download_bytes(&mut self, remote_path: &str) -> Result<Vec<u8>> {
        match self {
            Self::Ftp(c) => c.download_bytes(remote_path).await,
            Self::Sftp(c) => c.download_bytes(remote_path),
        }
    }

    pub async fn upload_bytes(&mut self, remote_path: &str, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Ftp(c) => c.upload_bytes(remote_path, bytes).await,
            Self::Sftp(c) => c.upload_bytes(remote_path, bytes),
        }
    }

    pub async fn upload_file(&mut self, remote_path: &str, path: &Path) -> Result<()> {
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
        &mut self,
        staging: &str,
        path: &Path,
        initialize_parent: bool,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        match self {
            Self::Ftp(client) => tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(SnekBoxError::Process("Đã hủy truyền tệp FTP.".into())),
                result = async {
                    if let Some((parent, _)) = staging.rsplit_once('/').filter(|_| initialize_parent) {
                        client.mkdir_p(parent).await?;
                    }
                    client.upload_reader(staging, tokio::fs::File::open(path).await?).await
                } => result,
            },
            Self::Sftp(client) => {
                client
                    .stage_file(staging, path, initialize_parent, cancel)
                    .await
            }
        }
    }

    pub(crate) async fn rename_staged_file(&mut self, staging: &str, target: &str) -> Result<()> {
        match self {
            Self::Ftp(client) => {
                let (code, message) = client.send_cmd(&format!("RNFR {}", staging)).await?;
                if code != 350 {
                    return Err(SnekBoxError::Service(format!(
                        "RNFR lỗi: {} {}",
                        code, message
                    )));
                }
                let (code, message) = client.send_cmd(&format!("RNTO {}", target)).await?;
                if !(200..300).contains(&code) {
                    return Err(SnekBoxError::Service(format!(
                        "RNTO lỗi: {} {}",
                        code, message
                    )));
                }
                Ok(())
            }
            Self::Sftp(client) => client.rename_staged_file(staging, target).await,
        }
    }

    pub(crate) async fn remove_staging_file(&mut self, staging: &str) -> Result<()> {
        match self {
            Self::Ftp(client) => client.delete_file(staging).await,
            Self::Sftp(client) => client.remove_staging_file(staging).await,
        }
    }

    pub async fn mkdir_p(&mut self, remote_dir: &str) -> Result<()> {
        match self {
            Self::Ftp(c) => c.mkdir_p(remote_dir).await,
            Self::Sftp(c) => c.mkdir_p(remote_dir),
        }
    }

    pub async fn delete_file(&mut self, remote_path: &str) -> Result<()> {
        match self {
            Self::Ftp(c) => c.delete_file(remote_path).await,
            Self::Sftp(c) => c.delete_file(remote_path),
        }
    }

    pub async fn remove_dir(&mut self, remote_dir: &str) -> Result<()> {
        match self {
            Self::Ftp(c) => c.remove_dir(remote_dir).await,
            Self::Sftp(c) => c.remove_dir(remote_dir),
        }
    }

    pub async fn quit(&mut self) {
        if let Self::Ftp(c) = self {
            c.quit().await;
        }
    }

    pub(crate) async fn download_into_file(
        &mut self,
        remote_path: &str,
        path: &Path,
        cancel: &CancellationToken,
    ) -> Result<()> {
        match self {
            Self::Ftp(client) => tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(SnekBoxError::Process("Đã hủy tải bản sao FTP.".into())),
                result = async {
                    let file = tokio::fs::File::create(path).await?;
                    client.download_to(remote_path, file).await
                } => result,
            },
            Self::Sftp(client) => client.download_into_file(remote_path, path, cancel).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unix_and_windows_ftp_list_output() {
        let unix = "drwxr-xr-x 2 user group 4096 Dec 01 10:00 public_html\n-rw-r--r-- 1 user group 1234 Dec 01 10:01 index.php\n";
        let u = parse_list_output(unix);
        assert_eq!(u.len(), 2);
        assert!(u[0].is_directory && u[0].name == "public_html");
        assert!(!u[1].is_directory && u[1].size == 1234);

        let win = "12-01-26  10:00AM       <DIR>          assets\n12-01-26  10:01AM                 5120 config.php\n";
        let w = parse_list_output(win);
        assert_eq!(w.len(), 2);
        assert!(w[0].is_directory && w[0].name == "assets");
        assert_eq!(w[1].size, 5120);
    }
}
