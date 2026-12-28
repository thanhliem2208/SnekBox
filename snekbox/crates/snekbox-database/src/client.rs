use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{SnekBoxError, Result};
use snekbox_storage::WorkspacePaths;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Instant;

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
        let valid_db = validate_db_name(name)?;
        let valid_sql = validate_read_only_sql(sql)?;
        let raw = self.run_sql_text(Some(&valid_db), &valid_sql, false)?;
        let lines: Vec<&str> = raw.lines().filter(|l| !l.is_empty()).collect();
        let mut truncated = lines.len() > 31;
        let mut text = lines[..lines.len().min(31)].join("\n");
        if text.len() > 4000 {
            text.truncate(4000);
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
        let raw = self.run_sql_text(Some(&valid_db), &query_to_run, false)?;
        let duration_ms = started.elapsed().as_millis() as u64;
        let (columns, rows) = parse_tsv(&raw);
        let row_count = rows.len();
        let truncated = row_count > limit;
        let limited_rows = rows.into_iter().take(limit).collect();
        let raw_preview: String = raw.chars().take(8000).collect();
        Ok(QueryResult {
            columns,
            rows: limited_rows,
            row_count,
            truncated,
            duration_ms,
            raw: raw_preview,
        })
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
        let valid = validate_db_name(name)?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = destination.with_extension("sql.part");
        let mut args = vec!["--single-transaction".to_string()];
        match mode {
            "schema" => {
                args.push("--no-data".to_string());
                args.push("--databases".to_string());
            }
            "data" => args.push("--no-create-info".to_string()),
            _ => args.push("--databases".to_string()),
        }
        args.push(valid);

        let mut cmd = self.build_cmd(&self.opts.dump_exe, &args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            SnekBoxError::Service(format!(
                "Không chạy được công cụ dump ({}): {}",
                self.opts.dump_exe.display(),
                e
            ))
        })?;

        let mut bytes_written = 0u64;
        let copy_res = (|| -> Result<()> {
            let mut stdout = child.stdout.take().unwrap();
            let mut out = File::create(&temp)?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = stdout.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                bytes_written += n as u64;
                on_progress(bytes_written);
            }
            out.sync_all()?;
            Ok(())
        })();

        let status = child.wait()?;
        let mut stderr_text = String::new();
        if let Some(mut err_stream) = child.stderr.take() {
            let _ = err_stream.read_to_string(&mut stderr_text);
        }

        if copy_res.is_err() || !status.success() {
            let _ = fs::remove_file(&temp);
            if let Err(e) = copy_res {
                return Err(e);
            }
            return Err(SnekBoxError::Service(if stderr_text.trim().is_empty() {
                format!("Xuất database thất bại (mã {:?}).", status.code())
            } else {
                stderr_text.trim().to_string()
            }));
        }

        fs::rename(&temp, destination)?;
        Ok((destination.to_path_buf(), bytes_written))
    }

    pub fn backup<F>(&self, name: &str, destination: &Path, on_progress: F) -> Result<(PathBuf, u64)>
    where
        F: FnMut(u64),
    {
        self.export_database(name, destination, "both", on_progress)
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

        let status = child.wait()?;
        let mut stderr_text = String::new();
        if let Some(mut err_stream) = child.stderr.take() {
            let _ = err_stream.read_to_string(&mut stderr_text);
        }

        if write_res.is_err() || !status.success() {
            if let Err(e) = write_res {
                return Err(e);
            }
            return Err(SnekBoxError::Service(if stderr_text.trim().is_empty() {
                format!("Import SQL thất bại (mã {:?}).", status.code())
            } else {
                stderr_text.trim().to_string()
            }));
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
        if valid_src == valid_dst {
            return Err(SnekBoxError::Validation(
                "Database đích phải khác database nguồn.".into(),
            ));
        }
        self.create(&valid_dst).or_else(|_| {
            self.run_sql_text(
                None,
                &format!(
                    "CREATE DATABASE IF NOT EXISTS `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
                    valid_dst
                ),
                true,
            )
        })?;
        fs::create_dir_all(tmp_dir)?;
        let temp_sql = tmp_dir.join(format!("clone-{}-{}.sql", valid_src, Utc::now().timestamp_millis()));
        let res = (|| -> Result<u64> {
            let (_, bytes) = self.export_database(&valid_src, &temp_sql, "both", |b| {
                on_progress("dump", b, 0);
            })?;
            self.restore(&valid_dst, &temp_sql, |b, total| {
                on_progress("import", b, total);
            })?;
            Ok(bytes)
        })();
        let _ = fs::remove_file(&temp_sql);
        res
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
            "SELECT TABLE_NAME, COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = '{}' AND DATA_TYPE IN ('char','varchar','tinytext','text','mediumtext','longtext')",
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
        let old_trimmed = old_domain.trim();
        let new_trimmed = new_domain.trim();
        if old_trimmed.is_empty() {
            return Err(SnekBoxError::Validation(
                "Domain cũ không được để trống.".into(),
            ));
        }
        if old_trimmed == new_trimmed {
            return Err(SnekBoxError::Validation(
                "Domain mới phải khác domain cũ.".into(),
            ));
        }
        let cols = self.find_text_columns(&valid)?;
        let like_escaped = escape_like_pattern(old_trimmed);
        let mut matches = Vec::new();
        let mut total_rows = 0u64;
        for (tbl, col) in cols {
            let sql = format!(
                "SELECT COUNT(*) FROM `{}`.`{}` WHERE `{}` LIKE '%{}%'",
                valid, tbl, col, like_escaped
            );
            if let Ok(raw) = self.run_sql_text(None, &sql, true) {
                let count = raw.trim().parse::<u64>().unwrap_or(0);
                if count > 0 {
                    total_rows += count;
                    matches.push(json!({ "table": tbl, "column": col, "count": count }));
                }
            }
        }
        Ok(json!({
            "database": valid,
            "oldDomain": old_trimmed,
            "newDomain": new_trimmed,
            "totalRows": total_rows,
            "matches": matches
        }))
    }

    pub fn replace_domain(&self, name: &str, old_domain: &str, new_domain: &str) -> Result<Value> {
        let valid = validate_db_name(name)?;
        let old_trimmed = old_domain.trim();
        let new_trimmed = new_domain.trim();
        let preview = self.preview_domain_replace(&valid, old_trimmed, new_trimmed)?;
        let old_esc = escape_sql_string(old_trimmed);
        let like_esc = escape_like_pattern(old_trimmed);
        let new_esc = escape_sql_string(new_trimmed);
        let mut updated_tables = Vec::new();
        let mut total_rows = 0u64;
        if let Some(arr) = preview.get("matches").and_then(|v| v.as_array()) {
            for item in arr {
                let tbl = item.get("table").and_then(|v| v.as_str()).unwrap_or("");
                let col = item.get("column").and_then(|v| v.as_str()).unwrap_or("");
                let cnt = item.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                if tbl.is_empty() || col.is_empty() {
                    continue;
                }
                let sql = format!(
                    "UPDATE `{}`.`{}` SET `{}` = REPLACE(`{}`, '{}', '{}') WHERE `{}` LIKE '%{}%'",
                    valid, tbl, col, col, old_esc, new_esc, col, like_esc
                );
                self.run_sql_text(None, &sql, true)?;
                total_rows += cnt;
                updated_tables.push(json!({ "table": tbl, "column": col, "rows": cnt }));
            }
        }
        let updated_columns = updated_tables.len();
        Ok(json!({
            "database": valid,
            "oldDomain": old_trimmed,
            "newDomain": new_trimmed,
            "totalRows": total_rows,
            "matches": preview["matches"],
            "updatedColumns": updated_columns,
            "updated": updated_tables
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
