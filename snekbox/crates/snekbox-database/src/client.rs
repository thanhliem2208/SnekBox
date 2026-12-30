use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{SnekBoxError, Result};
use snekbox_storage::WorkspacePaths;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const SYSTEM_DBS: &[&str] = &[
    "information_schema",
    "mysql",
    "performance_schema",
    "sys",
    "phpmyadmin",
];

fn default_db_host() -> String {
    "127.0.0.1".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConnectionOptions {
    pub client_exe: PathBuf,
    pub dump_exe: PathBuf,
    #[serde(default = "default_db_host")]
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

type DatabaseTarget = (String, u16, String);
static ACTIVE_WRITES: Mutex<BTreeSet<DatabaseTarget>> = Mutex::new(BTreeSet::new());

pub struct DatabaseWriteGuard(DatabaseTarget);

impl Drop for DatabaseWriteGuard {
    fn drop(&mut self) {
        ACTIVE_WRITES.lock().unwrap().remove(&self.0);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSummary {
    pub name: String,
    pub table_count: u64,
    pub size_bytes: u64,
    pub is_system: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub row_count: usize,
    pub truncated: bool,
    pub duration_ms: u64,
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaCompareResult {
    pub db_a: String,
    pub db_b: String,
    pub only_in_a: Vec<String>,
    pub only_in_b: Vec<String>,
    pub common_count: usize,
    pub diffs: Vec<Value>,
}

pub fn validate_db_name(name: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]{1,64}$").unwrap());
    if !re.is_match(name) {
        return Err(SnekBoxError::Validation(
            "Tên database chỉ được chứa chữ, số, dấu gạch dưới và gạch ngang (tối đa 64 ký tự).".into(),
        ));
    }
    Ok(name.to_string())
}

pub fn validate_sql_file(file: &str) -> Result<PathBuf> {
    if file.trim().is_empty() {
        return Err(SnekBoxError::Validation("Chỉ chấp nhận file .sql.".into()));
    }
    let p = PathBuf::from(file);
    let is_sql = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("sql"))
        .unwrap_or(false);
    if !is_sql {
        return Err(SnekBoxError::Validation("Chỉ chấp nhận file .sql.".into()));
    }
    if !p.exists() || !p.is_file() {
        return Err(SnekBoxError::NotFound("Không tìm thấy file SQL.".into()));
    }
    Ok(fs::canonicalize(&p).unwrap_or(p))
}

fn database_directive() -> &'static regex::bytes::Regex {
    static DIRECTIVE: OnceLock<regex::bytes::Regex> = OnceLock::new();
    DIRECTIVE.get_or_init(|| regex::bytes::Regex::new(
        r"(?i-u)^\s*(?:(?:CREATE|DROP|ALTER)\s+(?:DATABASE|SCHEMA)\b[^;]*|USE\s+`?[^\s`;]+`?)\s*;\s*$"
    ).unwrap())
}

pub fn strip_database_directives(line: &str) -> Option<String> {
    let line = line.trim_start_matches('\u{feff}');
    (!database_directive().is_match(line.as_bytes())).then(|| line.to_string())
}

pub fn prepare_single_database_sql(source: &Path, destination: &Path) -> Result<()> {
    let mut input = BufReader::new(File::open(source)?);
    let mut output = File::create(destination)?;
    let mut buffer = Vec::new();
    let mut first_line = true;
    while input.read_until(b'\n', &mut buffer)? > 0 {
        let line = if first_line {
            buffer.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buffer)
        } else {
            &buffer
        };
        if !database_directive().is_match(line) {
            output.write_all(line)?;
        }
        first_line = false;
        buffer.clear();
    }
    output.sync_all()?;
    Ok(())
}

pub fn validate_read_only_sql(sql: &str) -> Result<String> {
    let cleaned = sql.trim().trim_end_matches(';').trim();
    if cleaned.is_empty() || cleaned.len() > 1000 {
        return Err(SnekBoxError::Validation(
            "Truy vấn SQL trống hoặc vượt quá 1000 ký tự.".into(),
        ));
    }
    if cleaned.contains(';') || cleaned.contains("--") || cleaned.contains("/*") {
        return Err(SnekBoxError::Validation(
            "Chỉ cho phép một câu lệnh SELECT/SHOW/DESCRIBE/EXPLAIN an toàn.".into(),
        ));
    }
    static START_RE: OnceLock<Regex> = OnceLock::new();
    static FORBIDDEN_RE: OnceLock<Regex> = OnceLock::new();
    let start_re = START_RE
        .get_or_init(|| Regex::new(r"(?i)^(?:SELECT|SHOW|DESCRIBE|DESC|EXPLAIN)\b").unwrap());
    let forbidden_re = FORBIDDEN_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(INSERT|UPDATE|DELETE|DROP|ALTER|TRUNCATE|CREATE|REPLACE|GRANT|REVOKE|SET|CALL|EXEC|HANDLER|LOAD_FILE|INTO\s+OUTFILE|INTO\s+DUMPFILE)\b").unwrap()
    });
    if !start_re.is_match(cleaned) {
        return Err(SnekBoxError::Validation(
            "Chỉ hỗ trợ truy vấn đọc dữ liệu (SELECT, SHOW, DESCRIBE, EXPLAIN).".into(),
        ));
    }
    if forbidden_re.is_match(cleaned) {
        return Err(SnekBoxError::Validation(
            "Truy vấn chứa từ khóa ghi/thay đổi dữ liệu không được phép.".into(),
        ));
    }
    Ok(cleaned.to_string())
}

pub fn escape_sql_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

pub fn escape_like_pattern(value: &str) -> String {
    escape_sql_string(value)
        .replace('%', "\\%")
        .replace('_', "\\_")
}

pub fn backup_filename(name: &str) -> Result<String> {
    let valid = validate_db_name(name)?;
    let stamp = Utc::now().format("%Y%m%d-%H%M%SZ");
    Ok(format!("{}-{}.sql", valid, stamp))
}

pub fn parse_tsv(raw: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let lines: Vec<&str> = raw.lines().filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let columns = lines[0].split('\t').map(|s| s.to_string()).collect();
    let rows = lines[1..]
        .iter()
        .map(|line| line.split('\t').map(|s| s.to_string()).collect())
        .collect();
    (columns, rows)
}

fn drain_database_stderr(child: &mut Child) -> JoinHandle<io::Result<String>> {
    let mut stderr = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        let mut message = Vec::new();
        (&mut stderr).take(16 * 1024).read_to_end(&mut message)?;
        io::copy(&mut stderr, &mut io::sink())?;
        Ok(String::from_utf8_lossy(&message).trim().to_owned())
    })
}

fn finish_database_command<T>(
    child: &mut Child,
    stderr: JoinHandle<io::Result<String>>,
    result: Result<T>,
    operation: &str,
) -> Result<T> {
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let message = stderr.join().map_err(|_| SnekBoxError::Process("Không đọc được stderr của database.".into()))?;
    let status = status?;
    let value = result?;
    let message = message?;
    if !status.success() {
        return Err(SnekBoxError::Service(if message.is_empty() {
            format!("{} thất bại (mã {:?}).", operation, status.code())
        } else {
            message
        }));
    }
    Ok(value)
}

fn read_query_preview(mut input: impl BufRead, limit: usize) -> io::Result<QueryResult> {
    const ROW_BYTES: usize = 64 * 1024;
    let mut result = QueryResult {
        columns: Vec::new(), rows: Vec::new(), row_count: 0, truncated: false,
        duration_ms: 0, raw: String::new(),
    };
    let mut line = Vec::new();
    let mut clipped = false;
    let mut has_columns = false;
    let mut preview_chars = 0;
    loop {
        let chunk = input.fill_buf()?;
        let newline = chunk.iter().position(|byte| *byte == b'\n');
        let consumed = newline.map_or(chunk.len(), |i| i + 1);
        let content_len = newline.unwrap_or(consumed);
        let keep = content_len.min(ROW_BYTES - line.len());
        line.extend_from_slice(&chunk[..keep]);
        clipped |= keep < content_len;
        input.consume(consumed);
        if newline.is_none() && consumed != 0 { continue; }
        if line.last() == Some(&b'\r') { line.pop(); }
        if !line.is_empty() {
            let is_row = has_columns;
            if !has_columns || result.row_count < limit {
                if clipped {
                    if let Err(error) = std::str::from_utf8(&line) {
                        if error.error_len().is_none() { line.truncate(error.valid_up_to()); }
                    }
                }
                let text = String::from_utf8_lossy(&line);
                if preview_chars < 8000 {
                    if !result.raw.is_empty() {
                        result.raw.push('\n');
                        preview_chars += 1;
                    }
                    for character in text.chars().take(8000 - preview_chars) {
                        result.raw.push(character);
                        preview_chars += 1;
                    }
                }
                let mut fields = text.split('\t').map(str::to_owned).collect::<Vec<_>>();
                if clipped {
                    if let Some(last) = fields.last_mut() { last.push('…'); }
                    result.truncated = true;
                }
                if !has_columns {
                    result.columns = fields;
                    has_columns = true;
                } else {
                    result.rows.push(fields);
                }
            } else {
                result.truncated = true;
            }
            if is_row { result.row_count += 1; }
        }
        line.clear();
        clipped = false;
        if consumed == 0 { break; }
    }
    Ok(result)
}

pub fn connection_options(
    paths: &WorkspacePaths,
    settings: &Settings,
) -> Result<DatabaseConnectionOptions> {
    let server = settings.database_server.as_str();
    if !matches!(server, "mysql" | "mariadb") {
        return Err(SnekBoxError::Validation(
            "Kiểu máy chủ database không hợp lệ.".into(),
        ));
    }
    let (client_name, dump_name, bases) = if server == "mysql" {
        (
            "mysql.exe",
            "mysqldump.exe",
            vec![
                paths.bin.join("mysql").join(&settings.mysql_version),
                paths.bin.join("mysql"),
            ],
        )
    } else {
        (
            "mariadb.exe",
            "mariadb-dump.exe",
            vec![
                paths.bin.join("mariadb").join("mariadb11"),
                paths.bin.join("mariadb").join("mariadb-11"),
                paths.bin.join("mariadb"),
            ],
        )
    };
    let find_bin = |exe: &str| -> PathBuf {
        for base in &bases {
            for sub in ["bin", ""] {
                let p = if sub.is_empty() {
                    base.join(exe)
                } else {
                    base.join(sub).join(exe)
                };
                if p.exists() {
                    return p;
                }
            }
        }
        bases[0].join("bin").join(exe)
    };

    Ok(DatabaseConnectionOptions {
        client_exe: find_bin(client_name),
        dump_exe: find_bin(dump_name),
        host: "127.0.0.1".to_string(),
        port: settings.mysql_port,
        user: "root".to_string(),
        password: String::new(),
    })
}

#[derive(Clone)]
pub struct DatabaseClient {
    pub opts: DatabaseConnectionOptions,
}

impl DatabaseClient {
    pub fn new(opts: DatabaseConnectionOptions) -> Result<Self> {
        if opts.port == 0 {
            return Err(SnekBoxError::Validation("Cổng database không hợp lệ.".into()));
        }
        Ok(Self { opts })
    }

    pub fn from_workspace(paths: &WorkspacePaths, settings: &Settings) -> Result<Self> {
        Self::new(connection_options(paths, settings)?)
    }

    pub fn endpoint(&self) -> String {
        format!("{}:{}", self.opts.host, self.opts.port)
    }

    pub fn begin_write(&self, name: &str) -> Result<DatabaseWriteGuard> {
        let name = validate_db_name(name)?;
        let key = (self.opts.host.to_ascii_lowercase(), self.opts.port, name.to_ascii_lowercase());
        if !ACTIVE_WRITES.lock().unwrap().insert(key.clone()) {
            return Err(SnekBoxError::Conflict(format!("Database {name} đang có thao tác ghi.")));
        }
        Ok(DatabaseWriteGuard(key))
    }

    fn common_args(&self) -> Vec<String> {
        let host = if self.opts.host.trim().is_empty() {
            "127.0.0.1"
        } else {
            self.opts.host.trim()
        };
        vec![
            "--no-defaults".into(),
            "--protocol=TCP".into(),
            "--default-character-set=utf8mb4".into(),
            format!("--host={}", host),
            format!("--port={}", self.opts.port),
            format!("--user={}", self.opts.user),
        ]
    }

    fn build_cmd(&self, exe: &Path, extra_args: &[String]) -> Command {
        let mut cmd = Command::new(exe);
        cmd.args(self.common_args()).args(extra_args);
        if !self.opts.password.is_empty() {
            cmd.env("MYSQL_PWD", &self.opts.password);
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    fn run_sql_text(&self, db: Option<&str>, sql: &str, skip_col_names: bool) -> Result<String> {
        let mut args = vec!["--batch".to_string()];
        if skip_col_names {
            args.push("--skip-column-names".to_string());
        }
        if let Some(d) = db {
            args.push(validate_db_name(d)?);
        }
        args.push("-e".to_string());
        args.push(sql.to_string());
        let mut cmd = self.build_cmd(&self.opts.client_exe, &args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = cmd.output().map_err(|e| {
            SnekBoxError::Service(format!(
                "Không chạy được client database ({}): {}",
                self.opts.client_exe.display(),
                e
            ))
        })?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(SnekBoxError::Service(if err.is_empty() {
                format!("Database client thoát với mã {:?}", output.status.code())
            } else {
                err
            }));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn list(&self) -> Result<Vec<String>> {
        let out = self.run_sql_text(None, "SHOW DATABASES", true)?;
        Ok(out
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    pub fn list_detailed(&self) -> Result<Vec<DatabaseSummary>> {
        let sql = "SELECT s.SCHEMA_NAME, COALESCE(COUNT(t.TABLE_NAME), 0), COALESCE(SUM(t.DATA_LENGTH + t.INDEX_LENGTH), 0) FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME GROUP BY s.SCHEMA_NAME ORDER BY s.SCHEMA_NAME";
        let raw = self.run_sql_text(None, sql, true)?;
        let mut out = Vec::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let mut parts = line.split('\t');
            let name = parts.next().unwrap_or("").trim().to_string();
            let table_count = parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let size_bytes = parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let is_system = SYSTEM_DBS.contains(&name.to_ascii_lowercase().as_str());
            out.push(DatabaseSummary {
                name,
                table_count,
                size_bytes,
                is_system,
            });
        }
        Ok(out)
    }

    pub fn exists(&self, name: &str) -> Result<bool> {
        let valid = validate_db_name(name)?;
        let list = self.list()?;
        Ok(list.iter().any(|item| item.eq_ignore_ascii_case(&valid)))
    }

    pub fn tables(&self, name: &str) -> Result<Vec<String>> {
        let valid = validate_db_name(name)?;
        let out = self.run_sql_text(None, &format!("SHOW TABLES FROM `{}`", valid), true)?;
        Ok(out
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    pub fn query_read_only(&self, name: &str, sql: &str) -> Result<String> {
        let result = self.execute_query(name, sql, false, 30)?;
        let mut truncated = result.truncated;
        let mut text = result.raw;
        if text.len() > 4000 {
            let boundary = (0..=4000).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
            text.truncate(boundary);
            truncated = true;
        }
        if truncated {
            Ok(format!("{}\n… (đã cắt bớt kết quả)", text))
        } else {
            Ok(text)
        }
    }

    pub fn execute_query(
        &self,
        name: &str,
        sql: &str,
        allow_write: bool,
        limit: usize,
    ) -> Result<QueryResult> {
        let valid_db = validate_db_name(name)?;
        let trimmed = sql.trim();
        if trimmed.is_empty() {
            return Err(SnekBoxError::Validation(
                "Truy vấn SQL không được để trống.".into(),
            ));
        }
        let query_to_run = if allow_write {
            trimmed.to_string()
        } else {
            validate_read_only_sql(trimmed)?
        };
        let started = Instant::now();
        let args = ["--batch".into(), "--quick".into(), valid_db, "-e".into(), query_to_run];
        let mut child = self.build_cmd(&self.opts.client_exe, &args)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let stderr = drain_database_stderr(&mut child);
        let stdout = child.stdout.take().unwrap();
        let result = read_query_preview(BufReader::new(stdout), limit).map_err(SnekBoxError::from);
        let mut result = finish_database_command(&mut child, stderr, result, "Truy vấn database")?;
        result.duration_ms = started.elapsed().as_millis() as u64;
        Ok(result)
    }

    pub fn create(&self, name: &str) -> Result<String> {
        let valid = validate_db_name(name)?;
        self.run_sql_text(
            None,
            &format!(
                "CREATE DATABASE `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
                valid
            ),
            true,
        )
    }

    pub fn recreate(&self, name: &str) -> Result<String> {
        let valid = validate_db_name(name)?;
        self.run_sql_text(None, &format!("DROP DATABASE IF EXISTS `{}`", valid), true)?;
        self.create(&valid)
    }

    pub fn drop(&self, name: &str, confirmation: &str) -> Result<String> {
        let valid = validate_db_name(name)?;
        if confirmation != valid {
            return Err(SnekBoxError::Validation(
                "Nhập đúng tên database để xác nhận xóa.".into(),
            ));
        }
        self.run_sql_text(None, &format!("DROP DATABASE `{}`", valid), true)
    }

    pub fn export_database<F>(
        &self,
        name: &str,
        destination: &Path,
        mode: &str,
        mut on_progress: F,
    ) -> Result<(PathBuf, u64)>
    where
        F: FnMut(u64),
    {
        self.export_database_checked(name, destination, mode, |bytes| {
            if bytes > 0 { on_progress(bytes); }
            Ok(())
        })
    }

    pub fn export_database_checked<F>(
        &self,
        name: &str,
        destination: &Path,
        mode: &str,
        mut on_progress: F,
    ) -> Result<(PathBuf, u64)>
    where
        F: FnMut(u64) -> Result<()>,
    {
        let mut cmd = self.dump_command(name, mode)?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = destination.with_extension("sql.part");
        let mut child = cmd.spawn().map_err(|e| {
            SnekBoxError::Service(format!(
                "Không chạy được công cụ dump ({}): {}",
                self.opts.dump_exe.display(),
                e
            ))
        })?;

        let stderr = drain_database_stderr(&mut child);
        let mut bytes_written = 0u64;
        let copy_res = (|| -> Result<()> {
            let mut stdout = child.stdout.take().unwrap();
            let mut out = File::create(&temp)?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                on_progress(bytes_written)?;
                let n = stdout.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                bytes_written += n as u64;
            }
            out.sync_all()?;
            Ok(())
        })();

        if let Err(error) = finish_database_command(&mut child, stderr, copy_res, "Xuất database") {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }

        fs::rename(&temp, destination)?;
        Ok((destination.to_path_buf(), bytes_written))
    }

    fn dump_command(&self, name: &str, mode: &str) -> Result<Command> {
        let mut args = vec!["--single-transaction".to_owned()];
        match mode {
            "schema" => args.extend(["--no-data".to_owned(), "--databases".to_owned()]),
            "data" => args.push("--no-create-info".to_owned()),
            "portable" => {}
            _ => args.push("--databases".to_owned()),
        }
        args.push(validate_db_name(name)?);
        let mut command = self.build_cmd(&self.opts.dump_exe, &args);
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        Ok(command)
    }

    pub async fn export_database_cancellable(
        &self,
        name: &str,
        destination: &Path,
        mode: &str,
        cancel: &CancellationToken,
    ) -> Result<u64> {
        let command = self.dump_command(name, mode)?;
        Self::write_cancellable_dump(command, destination, cancel).await
    }

    async fn write_cancellable_dump(command: Command, destination: &Path, cancel: &CancellationToken) -> Result<u64> {
        let cancelled = || SnekBoxError::Process("Đã hủy xuất cơ sở dữ liệu.".into());
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let parent = destination.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        tokio::fs::create_dir_all(parent).await?;
        let temp = tempfile::Builder::new().suffix(".sql.part").tempfile_in(parent)?.into_temp_path();
        let mut output = tokio::fs::File::create(temp.to_path_buf()).await?;
        let mut child = tokio::process::Command::from(command).kill_on_drop(true).spawn()?;
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let capture_stderr = async {
            use tokio::io::AsyncReadExt;
            let mut message = Vec::new();
            (&mut stderr).take(16 * 1024).read_to_end(&mut message).await?;
            tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
            Ok::<_, io::Error>(message)
        };
        let captured = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(cancelled()),
            result = async { tokio::try_join!(tokio::io::copy(&mut stdout, &mut output), capture_stderr, child.wait()) } => {
                result.map_err(SnekBoxError::from)
            }
        };
        let (bytes, message, status) = match captured {
            Ok(captured) => captured,
            Err(error) => {
                let _ = child.kill().await;
                return Err(error);
            }
        };
        if !status.success() {
            let message = String::from_utf8_lossy(&message);
            return Err(SnekBoxError::Service(if message.trim().is_empty() {
                format!("Xuất database thất bại (mã {:?}).", status.code())
            } else {
                message.trim().to_owned()
            }));
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(cancelled()),
            result = output.sync_all() => result?,
        }
        drop(output);
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        temp.persist_noclobber(destination).map_err(|error| error.error)?;
        Ok(bytes)
    }

    pub fn backup<F>(&self, name: &str, destination: &Path, on_progress: F) -> Result<(PathBuf, u64)>
    where
        F: FnMut(u64),
    {
        self.export_database(name, destination, "both", on_progress)
    }

    pub fn safety_backup(&self, name: &str, dir: &Path) -> Result<PathBuf> {
        let name = validate_db_name(name)?;
        let id = uuid::Uuid::new_v4().simple();
        let destination = dir.join(format!("pre-write-{id}-{}", backup_filename(&name)?));
        let result = self.export_database(&name, &destination, "portable", |_| {}).and_then(|(file, bytes)| {
            let mut source = File::open(&file)?;
            let mut first_byte = [0];
            source.read_exact(&mut first_byte)?;
            if source.metadata()?.len() != bytes {
                return Err(SnekBoxError::Storage("Kích thước bản sao không khớp.".into()));
            }
            Ok(file)
        });
        result.map_err(|error| SnekBoxError::Storage(format!(
            "Không sao lưu được {name} tại {}. Chưa ghi dữ liệu. {error}",
            self.endpoint()
        )))
    }

    pub fn import_existing<F>(
        &self,
        name: &str,
        sql_file: &Path,
        backup_dir: Option<&Path>,
        on_progress: F,
    ) -> Result<(u64, Option<PathBuf>)>
    where
        F: FnMut(u64, u64),
    {
        let _write = self.begin_write(name)?;
        if !self.exists(name)? {
            return Err(SnekBoxError::NotFound(format!("Không tìm thấy database {name} tại {}.", self.endpoint())));
        }
        let info = fs::metadata(sql_file)?;
        if !info.is_file() || info.len() == 0 {
            return Err(SnekBoxError::Validation("Chọn tệp SQL có nội dung.".into()));
        }
        let prepared = tempfile::NamedTempFile::new()?;
        prepare_single_database_sql(sql_file, prepared.path())?;
        if fs::metadata(prepared.path())?.len() == 0 {
            return Err(SnekBoxError::Validation("Tệp SQL không có nội dung để nhập vào database đã chọn.".into()));
        }
        let backup = backup_dir.map(|dir| self.safety_backup(name, dir)).transpose()?;
        let bytes = self.restore(name, prepared.path(), on_progress).map_err(|error| {
            let backup_note = backup.as_ref()
                .map(|file| format!(" Bản sao trước khi ghi: {}.", file.display()))
                .unwrap_or_default();
            SnekBoxError::Service(format!("Nhập SQL vào {name} thất bại. Dữ liệu có thể đã thay đổi.{backup_note} {error}"))
        })?;
        Ok((bytes, backup))
    }

    pub fn restore<F>(&self, name: &str, sql_file: &Path, mut on_progress: F) -> Result<u64>
    where
        F: FnMut(u64, u64),
    {
        let valid = validate_db_name(name)?;
        if !sql_file.exists() {
            return Err(SnekBoxError::NotFound("Không tìm thấy file SQL.".into()));
        }
        let total = fs::metadata(sql_file)?.len();
        let mut cmd = self.build_cmd(&self.opts.client_exe, &[valid]);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            SnekBoxError::Service(format!("Không chạy được client import: {}", e))
        })?;

        let stderr = drain_database_stderr(&mut child);
        let mut sent = 0u64;
        let write_res = (|| -> Result<()> {
            let mut stdin = child.stdin.take().unwrap();
            let mut input = File::open(sql_file)?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                if let Err(e) = stdin.write_all(&buf[..n]) {
                    if e.kind() == io::ErrorKind::BrokenPipe {
                        break;
                    }
                    return Err(e.into());
                }
                sent += n as u64;
                on_progress(sent, total);
            }
            let _ = stdin.flush();
            Ok(())
        })();

        finish_database_command(&mut child, stderr, write_res, "Import SQL")?;
        if sent < total {
            return Err(SnekBoxError::Service("Database đã đóng luồng trước khi đọc hết tệp SQL.".into()));
        }
        Ok(sent)
    }

    pub fn clone_database<F>(
        &self,
        source: &str,
        target: &str,
        tmp_dir: &Path,
        mut on_progress: F,
    ) -> Result<u64>
    where
        F: FnMut(&str, u64, u64),
    {
        let valid_src = validate_db_name(source)?;
        let valid_dst = validate_db_name(target)?;
        if valid_src.eq_ignore_ascii_case(&valid_dst) {
            return Err(SnekBoxError::Validation(
                "Database đích phải khác database nguồn.".into(),
            ));
        }
        let _write = self.begin_write(&valid_dst)?;
        if self.exists(&valid_dst)? {
            return Err(SnekBoxError::Conflict(format!("Database đích {valid_dst} đã tồn tại.")));
        }
        fs::create_dir_all(tmp_dir)?;
        let staging = tempfile::tempdir_in(tmp_dir)?;
        let temp_sql = staging.path().join("clone.sql");
        let (_, bytes) = self.export_database(&valid_src, &temp_sql, "portable", |b| on_progress("dump", b, 0))?;
        self.create(&valid_dst)?;
        if let Err(error) = self.restore(&valid_dst, &temp_sql, |b, total| on_progress("import", b, total)) {
            if let Err(cleanup) = self.drop(&valid_dst, &valid_dst) {
                return Err(SnekBoxError::Service(format!("Nhân bản lỗi: {error}. Cần kiểm tra database mới {valid_dst}: {cleanup}")));
            }
            return Err(error);
        }
        Ok(bytes)
    }

    fn schema_columns(&self, db_name: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        let valid = validate_db_name(db_name)?;
        let sql = format!(
            "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}' ORDER BY TABLE_NAME, ORDINAL_POSITION",
            escape_sql_string(&valid)
        );
        let raw = self.run_sql_text(None, &sql, true)?;
        let mut map: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let mut parts = line.split('\t');
            let tbl = parts.next().unwrap_or("").to_string();
            let col = parts.next().unwrap_or("").to_string();
            let typ = parts.next().unwrap_or("").to_string();
            let nullable = parts.next().unwrap_or("").to_string();
            let sig = if nullable.is_empty() {
                typ
            } else {
                format!("{}|{}", typ, nullable)
            };
            map.entry(tbl).or_default().insert(col, sig);
        }
        Ok(map)
    }

    pub fn compare_schemas(&self, db_a: &str, db_b: &str) -> Result<SchemaCompareResult> {
        let map_a = self.schema_columns(db_a)?;
        let map_b = self.schema_columns(db_b)?;
        let keys_a: BTreeSet<&String> = map_a.keys().collect();
        let keys_b: BTreeSet<&String> = map_b.keys().collect();
        let only_in_a: Vec<String> = keys_a.difference(&keys_b).map(|s| (*s).clone()).collect();
        let only_in_b: Vec<String> = keys_b.difference(&keys_a).map(|s| (*s).clone()).collect();
        let mut diffs = Vec::new();
        let mut common_count = 0usize;
        for tbl in keys_a.intersection(&keys_b) {
            common_count += 1;
            let cols_a = &map_a[*tbl];
            let cols_b = &map_b[*tbl];
            if cols_a != cols_b {
                let mut missing_in_b = Vec::new();
                let mut missing_in_a = Vec::new();
                let mut type_diffs = Vec::new();
                for (c, t) in cols_a {
                    match cols_b.get(c) {
                        None => missing_in_b.push(c.clone()),
                        Some(tb) if tb != t => type_diffs.push(json!({ "column": c, "a": t, "b": tb })),
                        _ => {}
                    }
                }
                for c in cols_b.keys() {
                    if !cols_a.contains_key(c) {
                        missing_in_a.push(c.clone());
                    }
                }
                diffs.push(json!({
                    "table": tbl,
                    "missingInB": missing_in_b,
                    "missingInA": missing_in_a,
                    "typeDiffs": type_diffs
                }));
            }
        }
        Ok(SchemaCompareResult {
            db_a: db_a.to_string(),
            db_b: db_b.to_string(),
            only_in_a,
            only_in_b,
            common_count,
            diffs,
        })
    }

    fn find_text_columns(&self, db_name: &str) -> Result<Vec<(String, String)>> {
        let valid = validate_db_name(db_name)?;
        let sql = format!(
            "SELECT c.TABLE_NAME, c.COLUMN_NAME FROM information_schema.COLUMNS c JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME WHERE c.TABLE_SCHEMA = '{}' AND t.TABLE_TYPE = 'BASE TABLE' AND c.DATA_TYPE IN ('char','varchar','tinytext','text','mediumtext','longtext') AND c.EXTRA NOT LIKE '%VIRTUAL GENERATED%' AND c.EXTRA NOT LIKE '%STORED GENERATED%'",
            escape_sql_string(&valid)
        );
        let raw = self.run_sql_text(None, &sql, true)?;
        Ok(raw
            .lines()
            .filter_map(|l| {
                let mut parts = l.split('\t');
                let t = parts.next()?.trim().to_string();
                let c = parts.next()?.trim().to_string();
                if t.is_empty() || c.is_empty() {
                    None
                } else {
                    Some((t, c))
                }
            })
            .collect())
    }

    pub fn preview_domain_replace(&self, name: &str, old_domain: &str, new_domain: &str) -> Result<Value> {
        let valid = validate_db_name(name)?;
        let old = old_domain.trim();
        let new = new_domain.trim();
        if old.is_empty() || old == new {
            return Err(SnekBoxError::Validation("Nhập domain cũ và giá trị thay thế khác nhau.".into()));
        }
        if !self.exists(&valid)? {
            return Err(SnekBoxError::NotFound(format!("Không tìm thấy database {valid}.")));
        }
        let mut columns = self.find_text_columns(&valid)?;
        columns.sort();
        let mut matches = Vec::new();
        let mut total = 0u64;
        let mut skipped_serialized = 0u64;
        for (table, column) in columns {
            let (target, _, matching, serialized) = domain_replace_conditions(&valid, &table, &column, old);
            let sql = format!("SELECT COUNT(*), COALESCE(SUM({serialized}), 0) FROM {target} WHERE {matching}");
            let raw = self.run_sql_text(None, &sql, true)
                .map_err(|error| SnekBoxError::Service(format!("Không quét được {table}.{column}: {error}")))?;
            let (found, skipped) = raw.trim().split_once('\t')
                .and_then(|(found, skipped)| Some((found.parse::<u64>().ok()?, skipped.parse::<u64>().ok()?)))
                .filter(|(found, skipped)| found >= skipped)
                .ok_or_else(|| SnekBoxError::Service(format!("Kết quả quét {table}.{column} không hợp lệ.")))?;
            skipped_serialized += skipped;
            if found > 0 {
                let count = found - skipped;
                total += count;
                matches.push(json!({ "table": table, "column": column, "count": count, "skippedSerialized": skipped }));
            }
        }
        Ok(json!({
            "database": valid,
            "endpoint": self.endpoint(),
            "oldDomain": old,
            "newDomain": new,
            "totalRows": total,
            "skippedSerialized": skipped_serialized,
            "matches": matches
        }))
    }

    pub fn replace_domain(&self, name: &str, old_domain: &str, new_domain: &str, expected: &Value, backup_dir: &Path) -> Result<Value> {
        let _write = self.begin_write(name)?;
        let mut preview = self.preview_domain_replace(name, old_domain, new_domain)?;
        if &preview != expected {
            return Err(SnekBoxError::Conflict("Phạm vi hoặc kết nối đã thay đổi. Hãy xem trước lại.".into()));
        }
        let matches = preview["matches"].as_array().unwrap();
        let changes: Vec<_> = matches.iter().filter(|item| item["count"].as_u64().unwrap_or(0) > 0).collect();
        if changes.is_empty() {
            return Err(SnekBoxError::Validation("Không có lượt khớp có thể thay thế.".into()));
        }
        let backup = self.safety_backup(name, backup_dir)?;
        if self.preview_domain_replace(name, old_domain, new_domain)? != preview {
            return Err(SnekBoxError::Conflict("Phạm vi đã thay đổi trong lúc sao lưu. Hãy xem trước lại.".into()));
        }
        let old = escape_sql_string(old_domain.trim());
        let new = escape_sql_string(new_domain.trim());
        let mut sql = "START TRANSACTION;\n".to_string();
        for item in &changes {
            let (target, field, matching, serialized) = domain_replace_conditions(
                name.trim(), item["table"].as_str().unwrap(), item["column"].as_str().unwrap(), old_domain.trim()
            );
            sql.push_str(&format!("UPDATE {target} SET {field} = REPLACE({field}, '{old}', '{new}') WHERE {matching} AND NOT ({serialized});\n"));
        }
        sql.push_str("COMMIT;");
        let mut input = tempfile::NamedTempFile::new()?;
        input.write_all(sql.as_bytes())?;
        input.flush()?;
        self.restore(name, input.path(), |_, _| {}).map_err(|error| SnekBoxError::Service(format!(
            "Thay domain thất bại. Kiểm tra dữ liệu tại {name}. Bản sao: {}. {error}", backup.display()
        )))?;
        let updated_columns = changes.len();
        preview["updatedColumns"] = json!(updated_columns);
        preview["backupFile"] = json!(backup);
        Ok(preview)
    }
}

fn domain_replace_conditions(database: &str, table: &str, column: &str, old: &str) -> (String, String, String, String) {
    let quote = |name: &str| format!("`{}`", name.replace('`', "``"));
    let target = format!("{}.{}", quote(database), quote(table));
    let field = quote(column);
    let matching = format!("LOCATE(BINARY '{}', BINARY {field}) > 0", escape_sql_string(old));
    let serialized = format!("{field} REGEXP '(^|[^[:alnum:]_])(a|s|O|C|E):[0-9]+:'");
    (target, field, matching, serialized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_guard_rejects_in_flight_database_but_allows_other_targets() {
        let client = |port| DatabaseClient::new(DatabaseConnectionOptions {
            client_exe: PathBuf::new(), dump_exe: PathBuf::new(), host: "127.0.0.1".into(),
            port, user: "root".into(), password: String::new(),
        }).unwrap();
        let first = client(3306);
        let second = client(3307);
        let guard = first.begin_write("Demo").unwrap();
        assert!(first.begin_write("demo").is_err());
        assert!(first.begin_write("other").is_ok());
        assert!(second.begin_write("demo").is_ok());
        drop(guard);
        assert!(first.begin_write("demo").is_ok());
    }

    #[test]
    #[ignore = "requires an isolated MySQL or MariaDB instance"]
    fn guarded_import_domain_replace_and_clone_on_live_database() {
        let port = std::env::var("SNEKBOX_TEST_DB_PORT").unwrap().parse().unwrap();
        let client = DatabaseClient::new(DatabaseConnectionOptions {
            client_exe: std::env::var("SNEKBOX_TEST_DB_CLIENT").unwrap().into(),
            dump_exe: std::env::var("SNEKBOX_TEST_DB_DUMP").unwrap().into(),
            host: "127.0.0.1".into(),
            port,
            user: "root".into(),
            password: String::new(),
        }).unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let source = format!("sb_{id}");
        let target = format!("sb_{id}_copy");
        let temp = tempfile::tempdir().unwrap();
        let sql = temp.path().join("import.sql");
        fs::write(&sql, format!("CREATE DATABASE IF NOT EXISTS `{target}`;\nUSE `{target}`;\nINSERT INTO pages VALUES ('https://old.test/path');")).unwrap();
        client.create(&source).unwrap();
        let run = || {
            client.run_sql_text(Some(&source), "CREATE TABLE pages (body TEXT); INSERT INTO pages VALUES ('https://old.test'), ('s:16:\"https://old.test\";');", true).unwrap();
            client.create(&target).unwrap();
            let blocked = temp.path().join("blocked");
            fs::write(&blocked, "regular file").unwrap();
            assert!(client.import_existing(&source, &sql, Some(&blocked), |_, _| {}).is_err());
            assert_eq!(client.run_sql_text(Some(&source), "SELECT COUNT(*) FROM pages", true).unwrap().trim(), "2");
            let (_, backup) = client.import_existing(&source, &sql, Some(temp.path()), |_, _| {}).unwrap();
            let backup = backup.unwrap();
            assert!(client.tables(&target).unwrap().is_empty());
            client.restore(&target, &backup, |_, _| {}).unwrap();
            assert_eq!(client.run_sql_text(Some(&target), "SELECT COUNT(*) FROM pages", true).unwrap().trim(), "2");
            assert!(client.clone_database(&source, &target, temp.path(), |_, _, _| {}).is_err());
            client.drop(&target, &target).unwrap();
            client.clone_database(&source, &target, temp.path(), |_, _, _| {}).unwrap();
            assert_eq!(client.run_sql_text(Some(&target), "SELECT COUNT(*) FROM pages", true).unwrap().trim(), "3");

            let preview = client.preview_domain_replace(&source, "old.test", "new.example").unwrap();
            assert_eq!(preview["totalRows"], 2);
            assert_eq!(preview["skippedSerialized"], 1);
            assert!(client.replace_domain(&source, "old.test", "different.example", &preview, temp.path()).is_err());
            client.replace_domain(&source, "old.test", "new.example", &preview, temp.path()).unwrap();
            assert_eq!(client.run_sql_text(Some(&source), "SELECT COUNT(*) FROM pages WHERE body LIKE '%new.example%'", true).unwrap().trim(), "2");
            assert_eq!(client.run_sql_text(Some(&source), "SELECT COUNT(*) FROM pages WHERE body LIKE 's:%old.test%'", true).unwrap().trim(), "1");
        };
        let result = std::panic::catch_unwind(run);
        if client.exists(&target).unwrap_or(false) {
            client.drop(&target, &target).unwrap();
        }
        client.drop(&source, &source).unwrap();
        result.unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn cancelling_a_stalled_database_export_removes_the_partial_dump() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("dump.sql");
        fs::write(&target, "existing dump").unwrap();
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::Out.WriteLine(('x' * 131072)); Start-Sleep -Seconds 60"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let token = CancellationToken::new();
        let output = target.clone();
        let job_token = token.clone();
        let mut task = tokio::spawn(async move { DatabaseClient::write_cancellable_dump(command, &output, &job_token).await });
        let partial_written = async {
            loop {
                if fs::read_dir(directory.path()).unwrap().filter_map(|entry| entry.ok()).any(|entry| {
                    let path = entry.path();
                    path != target
                        && fs::File::open(path)
                            .and_then(|file| file.metadata())
                            .is_ok_and(|metadata| metadata.len() > 0)
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            result = &mut task => panic!("Export ended before writing a partial dump: {result:?}"),
            result = tokio::time::timeout(std::time::Duration::from_secs(15), partial_written) => result.unwrap(),
        }
        token.cancel();
        let error = tokio::time::timeout(std::time::Duration::from_secs(5), task).await.unwrap().unwrap().unwrap_err();
        assert!(error.to_string().contains("Đã hủy"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "existing dump");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn query_preview_counts_rows_and_limits_retained_output() {
        let mut input = String::from("col\n");
        input.push_str(&"a".repeat(65535));
        input.push_str("ế\n");
        input.push_str(&"x\n".repeat(99_999));
        for limit in [0, 200, 201] {
            let result = read_query_preview(BufReader::new(input.as_bytes()), limit).unwrap();
            assert_eq!(result.columns, ["col"]);
            assert_eq!(result.row_count, 100_000);
            assert_eq!(result.rows.len(), limit);
            assert!(result.truncated);
            if limit > 0 {
                assert!(result.rows[0][0].ends_with('…'));
                assert!(!result.rows[0][0].contains('�'));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn database_stderr_is_drained_while_stdout_is_read() {
        let mut child = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::Error.Write(('e' * 131072)); [Console]::Out.WriteLine('ready')"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = drain_database_stderr(&mut child);
        let mut text = String::new();
        child.stdout.take().unwrap().read_to_string(&mut text).unwrap();
        finish_database_command(&mut child, stderr, Ok(()), "Test database").unwrap();
        assert_eq!(text.trim(), "ready");
    }

    #[test]
    fn validates_db_names_and_readonly_sql() {
        assert!(validate_db_name("shop_dev-1").is_ok());
        assert!(validate_db_name("bad;drop").is_err());
        assert!(validate_read_only_sql("SELECT * FROM users LIMIT 10;").is_ok());
        assert!(validate_read_only_sql("DROP TABLE users").is_err());
        assert!(validate_read_only_sql("SELECT 1; DELETE FROM users").is_err());
    }

    #[test]
    fn parses_tsv_and_builds_backup_filename() {
        let (cols, rows) = parse_tsv("id\tname\n1\tShop\n2\tBlog\n");
        assert_eq!(cols, vec!["id", "name"]);
        assert_eq!(rows.len(), 2);
        let fname = backup_filename("shop_dev").unwrap();
        assert!(fname.starts_with("shop_dev-") && fname.ends_with(".sql"));
    }
}
