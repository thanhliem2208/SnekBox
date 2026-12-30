#[path = "recovery.rs"]
mod recovery;
pub use recovery::{prepare_rollback, reconcile_deploy};

use crate::conflicts::{
    classify_conflict, load_baseline, store_preview_diff, update_baseline_entries, BaselineEntry,
    ConflictCase,
};
use crate::ftp::{normalize_protocol, RemoteClient};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use snekbox_core::{Result, SnekBoxError};
use snekbox_database::DatabaseClient;
use snekbox_storage::write_json_atomic;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDeployFile {
    pub rel_path: String,
    pub abs_path: String,
    pub size: u64,
    pub sha256: String,
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn ftp_creds(cfg: &Value) -> (String, u16, String, String, String, String) {
    let host = cfg
        .get("host")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let default_port = if protocol_value(cfg).trim().eq_ignore_ascii_case("sftp") {
        22
    } else {
        21
    };
    let port = cfg
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
        .unwrap_or(default_port);
    let user = cfg
        .get("user")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let pass = cfg
        .get("password")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let remote = cfg
        .get("remotePath")
        .and_then(|v| v.as_str())
        .unwrap_or("/public_html")
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    let env = cfg
        .get("environment")
        .and_then(|v| v.as_str())
        .unwrap_or("demo")
        .to_string();
    (
        host,
        port,
        user,
        pass,
        if remote.is_empty() {
            "/".into()
        } else {
            remote
        },
        env,
    )
}

fn protocol_value(cfg: &Value) -> &str {
    cfg.get("protocol")
        .map_or("ftp", |value| value.as_str().unwrap_or(""))
}

async fn connect_ftp(cfg: &Value) -> Result<(RemoteClient, String, String, u16, String)> {
    let (_, _, _, pass, _, _) = ftp_creds(cfg);
    let target = DeployTarget::from_config(cfg)?;
    if crate::profiles::is_legacy_encrypted_secret(&pass) {
        return Err(SnekBoxError::Validation(
            "Mật khẩu của profile này được mã hóa từ bản Electron (enc:). Vui lòng nhập lại mật khẩu để sử dụng trên SnekBox 2.0.".into(),
        ));
    }
    let client = tokio::time::timeout(
        Duration::from_secs(20),
        RemoteClient::connect_from(
            &target.protocol,
            &target.host,
            target.port,
            &target.user,
            &pass,
        ),
    )
    .await
    .map_err(|_| SnekBoxError::Service("Hết thời gian kết nối host.".into()))??;
    Ok((
        client,
        target.host,
        target.remote_base,
        target.port,
        target.environment,
    ))
}

pub fn transform_env_content(raw_env: &str, db_config: &Value, ftp_config: &Value) -> String {
    let mut updates: Vec<(String, String)> = Vec::new();
    let get_s = |obj: &Value, k: &str| -> String {
        obj.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let db_host = get_s(db_config, "host");
    let db_name = get_s(db_config, "name");
    let db_user = get_s(db_config, "user");
    let db_pass = get_s(db_config, "password");
    let demo_url = get_s(ftp_config, "demoUrl");

    if !db_host.is_empty() {
        updates.push(("DB_HOST".into(), db_host));
    }
    if !db_name.is_empty() {
        updates.push(("DB_DATABASE".into(), db_name));
    }
    if !db_user.is_empty() {
        updates.push(("DB_USERNAME".into(), db_user));
    }
    if !db_pass.is_empty() && !crate::profiles::is_legacy_encrypted_secret(&db_pass) {
        updates.push((
            "DB_PASSWORD".into(),
            format!("\"{}\"", db_pass.replace('"', "\\\"")),
        ));
    }
    if !demo_url.is_empty() {
        updates.push(("APP_URL".into(), format!("\"{}\"", demo_url)));
    }
    if get_s(ftp_config, "environment").eq_ignore_ascii_case("production") {
        updates.push(("ENVIRONMENT".into(), "production".into()));
    }

    let mut applied = std::collections::HashSet::new();
    let mut out = Vec::new();
    for line in raw_env.lines() {
        let trimmed = line.trim();
        if let Some((k, _)) = trimmed.split_once('=') {
            let key = k.trim();
            if !key.starts_with('#') {
                if let Some((_, val)) = updates.iter().find(|(uk, _)| uk == key) {
                    applied.insert(key.to_string());
                    out.push(format!("{}={}", key, val));
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }
    for (k, v) in updates {
        if !applied.contains(&k) {
            out.push(format!("{}={}", k, v));
        }
    }
    format!("{}\n", out.join("\n"))
}

pub fn resolve_import_method(db_config: &Value, has_mysql_cli: bool) -> &'static str {
    let host = db_config
        .get("host")
        .and_then(|v| v.as_str())
        .unwrap_or("localhost")
        .trim()
        .to_ascii_lowercase();
    let is_remote = !matches!(host.as_str(), "" | "localhost" | "127.0.0.1");
    if has_mysql_cli && is_remote {
        "direct_mysql"
    } else {
        "php_bridge"
    }
}

pub fn build_remote_check_db_php(token: &str, db_config: &Value) -> String {
    let host = db_config
        .get("host")
        .and_then(|v| v.as_str())
        .unwrap_or("localhost")
        .replace('\'', "");
    let name = db_config
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .replace('\'', "");
    let user = db_config
        .get("user")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .replace('\'', "");
    let pass = db_config
        .get("password")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .replace('\'', "\\'");
    format!(
        "<?php\nheader('Content-Type: application/json; charset=utf-8');\nif (($_GET['token'] ?? '') !== '{}') {{ http_response_code(403); echo json_encode(['ok'=>false]); exit; }}\n$m = @new mysqli('{}', '{}', '{}', '{}');\nif ($m->connect_error) {{ echo json_encode(['ok'=>false,'error'=>$m->connect_error]); exit; }}\n$res = $m->query('SHOW TABLES');\n$tables = [];\nif ($res) {{ while ($r = $res->fetch_row()) {{ $tables[] = $r[0]; }} }}\necho json_encode(['ok'=>true,'tables'=>$tables,'count'=>count($tables)]);\n",
        token, host, user, pass, name
    )
}

pub fn sanitize_sql_for_remote_import(sql: &str) -> String {
    sql.lines()
        .filter_map(sanitize_sql_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn sanitize_sql_line(line: &str) -> Option<std::borrow::Cow<'_, str>> {
    let trimmed = line.trim_start();
    if is_database_statement(trimmed) {
        return None;
    }
    if is_data_statement(trimmed) {
        return Some(line.into());
    }
    Some(sql_definer_pattern().replace_all(line, ""))
}

fn sql_definer_pattern() -> &'static Regex {
    static DEFINER_RE: OnceLock<Regex> = OnceLock::new();
    DEFINER_RE.get_or_init(|| {
        Regex::new(
            r"(?i)DEFINER[ \t]{0,256}=[ \t]{0,256}`[^`\r\n]{0,512}`@`[^`\r\n]{0,512}`[ \t]{0,256}",
        )
        .unwrap()
    })
}

fn write_sql_structure(
    output: &mut impl Write,
    structure: &mut String,
    complete: bool,
) -> io::Result<()> {
    let mut cutoff = if complete {
        structure.len()
    } else {
        structure.len().saturating_sub(8 * 1024)
    };
    while !structure.is_char_boundary(cutoff) {
        cutoff -= 1;
    }
    let mut written = 0;
    for clause in sql_definer_pattern()
        .find_iter(structure)
        .take_while(|found| found.start() < cutoff)
    {
        output.write_all(&structure.as_bytes()[written..clause.start()])?;
        written = clause.end();
    }
    let consumed = cutoff.max(written);
    output.write_all(&structure.as_bytes()[written..consumed])?;
    structure.drain(..consumed);
    Ok(())
}

fn is_database_statement(line: &str) -> bool {
    ["CREATE DATABASE ", "DROP DATABASE ", "USE "]
        .iter()
        .any(|prefix| {
            line.as_bytes()
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
        })
}

fn is_data_statement(line: &str) -> bool {
    ["INSERT INTO ", "REPLACE INTO "].iter().any(|prefix| {
        line.as_bytes()
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
    })
}

fn filter_sql_dump(source: &Path, target: &Path, cancel: &CancellationToken) -> Result<u64> {
    const CHUNK: u64 = 256 * 1024;
    enum LineKind {
        Data,
        Database,
        Structure,
    }
    let mut input = BufReader::new(File::open(source)?);
    let mut output = BufWriter::new(File::create(target)?);
    let mut bytes = Vec::with_capacity(CHUNK as usize + 4);
    let mut kind = None;
    let mut structure = String::new();
    loop {
        if cancel.is_cancelled() {
            return Err(SnekBoxError::Process(
                "Đã hủy đồng bộ cơ sở dữ liệu.".into(),
            ));
        }
        let read = (&mut input).take(CHUNK).read_until(b'\n', &mut bytes)?;
        if bytes.is_empty() {
            if matches!(kind, Some(LineKind::Structure)) {
                write_sql_structure(&mut output, &mut structure, true)?;
            }
            break;
        }
        let long = read == CHUNK as usize && bytes.last() != Some(&b'\n');
        let utf8_end = match std::str::from_utf8(&bytes) {
            Ok(_) => bytes.len(),
            Err(error) if long && error.error_len().is_none() => error.valid_up_to(),
            Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error).into()),
        };
        let text = std::str::from_utf8(&bytes[..utf8_end])
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if !long && kind.is_none() {
            if let Some(filtered) = sanitize_sql_line(text) {
                output.write_all(filtered.as_bytes())?;
            }
        } else {
            match kind.get_or_insert_with(|| {
                let trimmed = text.trim_start();
                if is_data_statement(trimmed) {
                    LineKind::Data
                } else if is_database_statement(trimmed) {
                    LineKind::Database
                } else {
                    LineKind::Structure
                }
            }) {
                LineKind::Data => output.write_all(text.as_bytes())?,
                LineKind::Database => {}
                LineKind::Structure => {
                    structure.push_str(text);
                    write_sql_structure(&mut output, &mut structure, !long)?;
                }
            }
        }
        bytes.drain(..utf8_end);
        if !long {
            kind = None;
        }
    }
    output.flush()?;
    let size = output.get_ref().metadata()?.len();
    if size == 0 {
        return Err(SnekBoxError::Validation(
            "Tệp SQL sau khi lọc không còn nội dung.".into(),
        ));
    }
    Ok(size)
}

pub fn read_project_deploy_meta(project_dir: &Path) -> Result<Value> {
    if !project_dir.exists() {
        return Err(SnekBoxError::NotFound(
            "Không tìm thấy thư mục dự án.".into(),
        ));
    }
    let env_file = project_dir.join(".env");
    let mut db_name = String::new();
    let mut app_url = String::new();
    if env_file.exists() {
        if let Ok(raw) = fs::read_to_string(&env_file) {
            for line in raw.lines() {
                if let Some((k, v)) = line.trim().split_once('=') {
                    let key = k.trim();
                    let val = v.trim().trim_matches(['"', '\'']);
                    if key == "DB_DATABASE" {
                        db_name = val.to_string();
                    }
                    if key == "APP_URL" {
                        app_url = val.to_string();
                    }
                }
            }
        }
    }
    Ok(json!({
        "directory": project_dir.display().to_string(),
        "name": project_dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        "dbDatabase": db_name,
        "appUrl": app_url,
        "hasEnv": env_file.exists(),
        "hasGit": project_dir.join(".git").exists()
    }))
}

pub fn collect_upload_files(project_dir: &Path, options: &Value) -> Result<Vec<LocalDeployFile>> {
    let skip_thumbs_cache = options
        .get("skipThumbsCache")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let quick = options
        .get("quickMode")
        .and_then(Value::as_str)
        .unwrap_or("full");
    if quick == "database" {
        return Ok(Vec::new());
    }
    if !matches!(
        quick,
        "changed" | "full" | "assets" | "upload" | "templates" | "config"
    ) {
        return Err(SnekBoxError::Validation(
            "Chế độ deploy không hợp lệ.".into(),
        ));
    }
    let patterns = options.get("excludePatterns").unwrap_or(&Value::Null);
    let patterns = match patterns {
        Value::Null => Vec::new(),
        Value::String(text) => text.lines().collect(),
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => {
            return Err(SnekBoxError::Validation(
                "Danh sách loại trừ không hợp lệ.".into(),
            ))
        }
    };
    let excludes: Vec<_> = patterns
        .into_iter()
        .filter(|pattern| !pattern.trim().is_empty())
        .map(|pattern| {
            let pattern = pattern.trim().replace('\\', "/").to_ascii_lowercase();
            let pattern = pattern.trim_start_matches("./").trim_matches('/');
            let start = if pattern.contains('/') {
                "^"
            } else {
                "(?:^|/)"
            };
            let pattern = regex::escape(pattern)
                .replace(r"\*\*", ".*")
                .replace(r"\*", "[^/]*")
                .replace(r"\?", "[^/]");
            Regex::new(&format!("{start}{pattern}(?:/|$)"))
        })
        .collect::<std::result::Result<_, _>>()
        .map_err(|err| SnekBoxError::Validation(err.to_string()))?;
    let project_dir = project_dir.canonicalize()?;
    let mut out = Vec::new();
    walk_upload_dir(
        &project_dir,
        &project_dir,
        skip_thumbs_cache,
        &excludes,
        quick,
        options
            .get("includeVendor")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        &mut out,
    )?;
    out.sort_unstable_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(out)
}

fn walk_upload_dir(
    root: &Path,
    current: &Path,
    skip_cache: bool,
    excludes: &[Regex],
    quick: &str,
    include_vendor: bool,
    out: &mut Vec<LocalDeployFile>,
) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| SnekBoxError::Validation("Tên tệp không phải UTF-8.".into()))?;
        if name.chars().any(char::is_control) || name.contains('\\') {
            return Err(SnekBoxError::Validation(
                "Tên tệp chứa ký tự không hỗ trợ.".into(),
            ));
        }
        let lower_name = name.to_ascii_lowercase();
        if skip_cache && matches!(lower_name.as_str(), "thumbs" | "caches" | "compiled") {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let lower_rel = rel.to_ascii_lowercase();
        if matches!(
            lower_name.as_str(),
            ".git"
                | "node_modules"
                | ".snekbox"
                | ".ssh"
                | ".aws"
                | ".npmrc"
                | ".netrc"
                | "id_rsa"
                | "id_ed25519"
        ) || (!include_vendor && lower_name == "vendor")
            || lower_name == ".env"
            || lower_name.starts_with(".env.")
            || [".pem", ".key", ".pfx", ".p12", ".sql", ".sql.gz", ".bak"]
                .iter()
                .any(|ext| lower_name.ends_with(ext))
            || excludes.iter().any(|pattern| pattern.is_match(&lower_rel))
        {
            continue;
        }
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() || !path.canonicalize()?.starts_with(root) {
            continue;
        }
        if meta.is_dir() {
            walk_upload_dir(
                root,
                &path,
                skip_cache,
                excludes,
                quick,
                include_vendor,
                out,
            )?;
        } else if meta.is_file() && matches_quick_mode(&rel, quick) {
            let sha = sha256_file(&path)?;
            out.push(LocalDeployFile {
                rel_path: rel,
                abs_path: path.display().to_string(),
                size: meta.len(),
                sha256: sha,
            });
        }
    }
    Ok(())
}

fn matches_quick_mode(path: &str, quick: &str) -> bool {
    match quick {
        "templates" => ["templates/", "resources/views/", "assets/"]
            .iter()
            .any(|prefix| path.starts_with(prefix)),
        "config" => path.starts_with("config/"),
        "assets" => path.starts_with("assets/") || path.starts_with("public/"),
        "upload" => path.starts_with("upload/"),
        "changed" | "full" => true,
        _ => false,
    }
}

pub fn filter_by_quick_mode(files: Vec<LocalDeployFile>, quick_mode: &str) -> Vec<LocalDeployFile> {
    files
        .into_iter()
        .filter(|file| matches_quick_mode(&file.rel_path, quick_mode))
        .collect()
}

pub fn preview_deploy(
    project_dir: &Path,
    ftp_config: &Value,
    baselines_dir: &Path,
    options: &Value,
) -> Result<Value> {
    let project_dir = project_dir.canonicalize()?;
    let files = if ftp_config["host"]
        .as_str()
        .is_some_and(|host| !host.trim().is_empty())
    {
        collect_target_files(
            &project_dir,
            &DeployTarget::from_config(ftp_config)?,
            options,
            baselines_dir,
        )?
        .0
    } else {
        collect_upload_files(&project_dir, options)?
    };
    let total_bytes: u64 = files.iter().map(|file| file.size).sum();
    Ok(json!({ "fileCount": files.len(), "totalBytes": total_bytes, "files": files }))
}

pub fn compare_project_files(
    project_dir: &Path,
    ftp_config: &Value,
    options: &Value,
    baselines_dir: &Path,
) -> Result<Value> {
    let project_dir = project_dir.canonicalize()?;
    let target = DeployTarget::from_config(ftp_config)?;
    let baseline = load_baseline(baselines_dir, &target.baseline_key(&project_dir));
    let manifest = baseline
        .files
        .into_iter()
        .map(|(path, entry)| (path, entry.sha256))
        .collect();
    let files = collect_upload_files(&project_dir, options)?;
    let mut result = compare_local_remote(&files, &manifest);
    result["hasManifest"] = json!(!manifest.is_empty());
    Ok(result)
}

pub fn run_pre_deploy_checks(
    project_dir: &Path,
    ftp_config: &Value,
    options: &Value,
    baselines_dir: &Path,
) -> Result<Value> {
    let target = DeployTarget::from_config(ftp_config)?;
    let project_dir = project_dir.canonicalize()?;
    let (files, _) = collect_target_files(&project_dir, &target, options, baselines_dir)?;
    let checks = json!([
        { "id": "ftp_host", "ok": true, "label": format!("{} {}:{}", target.protocol.to_uppercase(), target.host, target.port) },
        { "id": "remote_path", "ok": true, "label": format!("Đường dẫn đích {}", target.remote_base) },
        { "id": "files_ready", "ok": true, "label": format!("{} tệp trong phạm vi xem trước cục bộ", files.len()) }
    ]);
    Ok(json!({ "ok": true, "checks": checks }))
}

pub fn compare_local_remote(
    files: &[LocalDeployFile],
    manifest: &HashMap<String, String>,
) -> Value {
    let mut new_files = Vec::new();
    let mut changed_files = Vec::new();
    let mut unchanged_count = 0usize;
    for f in files {
        match manifest.get(&f.rel_path) {
            None => new_files.push(&f.rel_path),
            Some(prev) if prev != &f.sha256 => changed_files.push(&f.rel_path),
            Some(_) => unchanged_count += 1,
        }
    }
    json!({
        "newCount": new_files.len(),
        "changedCount": changed_files.len(),
        "unchangedCount": unchanged_count,
        "newFiles": new_files,
        "changedFiles": changed_files
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeployTarget {
    protocol: String,
    host: String,
    port: u16,
    user: String,
    remote_base: String,
    environment: String,
}

impl DeployTarget {
    fn from_config(cfg: &Value) -> Result<Self> {
        let protocol = normalize_protocol(protocol_value(cfg))?.to_string();
        let (host, port, user, _, remote_base, environment) = ftp_creds(cfg);
        if cfg.get("port").is_some_and(|port| {
            !port.is_null() && port.as_u64().is_none_or(|port| port > u16::MAX.into())
        }) {
            return Err(SnekBoxError::Validation("Cổng deploy không hợp lệ.".into()));
        }
        if host.is_empty()
            || user.is_empty()
            || !remote_base.starts_with('/')
            || remote_base.chars().any(char::is_control)
            || remote_base
                .split('/')
                .any(|part| matches!(part, "." | ".."))
        {
            return Err(SnekBoxError::Validation(
                "Thông tin đích FTP/SFTP không hợp lệ.".into(),
            ));
        }
        let remote_base = format!(
            "/{}",
            remote_base
                .split('/')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("/")
        );
        Ok(Self {
            protocol,
            host: host.to_ascii_lowercase(),
            port,
            user,
            remote_base,
            environment,
        })
    }

    fn baseline_key(&self, project_dir: &Path) -> String {
        json!([project_dir.to_string_lossy(), self]).to_string()
    }

    fn remote_path(&self, relative: &str) -> String {
        format!("{}/{}", self.remote_base.trim_end_matches('/'), relative)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum DeployFileStatus {
    NewFile,
    SafeUpdate,
    SameAsRemote,
    RemoteModified,
    RemoteDeleted,
    NoBaseline,
    Unreadable,
}

impl DeployFileStatus {
    fn needs_overwrite(self) -> bool {
        matches!(
            self,
            Self::RemoteModified | Self::RemoteDeleted | Self::NoBaseline
        )
    }

    fn auto_upload(self) -> bool {
        matches!(self, Self::NewFile | Self::SafeUpdate)
    }
}

struct PlannedFile {
    local: LocalDeployFile,
    remote_sha: Option<String>,
    status: DeployFileStatus,
}

struct DeployPlan {
    issued_at: Instant,
    project_dir: PathBuf,
    target: DeployTarget,
    files: Vec<PlannedFile>,
    backup_source: Option<String>,
    parent_deploy_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeployDecisions {
    preview_id: String,
    overwrite_files: Vec<String>,
    skip_files: Vec<String>,
}

const PREVIEW_TTL: Duration = Duration::from_secs(600);

fn deploy_plans() -> &'static Mutex<HashMap<String, DeployPlan>> {
    static PLANS: OnceLock<Mutex<HashMap<String, DeployPlan>>> = OnceLock::new();
    PLANS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn keep_plan(id: String, plan: DeployPlan) {
    let mut plans = deploy_plans().lock().unwrap();
    plans.retain(|_, plan| plan.issued_at.elapsed() < PREVIEW_TTL);
    if plans.len() >= 8 {
        if let Some(oldest) = plans
            .iter()
            .min_by_key(|(_, plan)| plan.issued_at)
            .map(|(id, _)| id.clone())
        {
            plans.remove(&oldest);
        }
    }
    plans.insert(id, plan);
}

fn choose_files(
    files: Vec<PlannedFile>,
    decisions: &DeployDecisions,
) -> Result<(Vec<PlannedFile>, Vec<String>)> {
    let skip: HashSet<_> = decisions.skip_files.iter().map(String::as_str).collect();
    let overwrite: HashSet<_> = decisions
        .overwrite_files
        .iter()
        .map(String::as_str)
        .collect();
    let statuses: HashMap<_, _> = files
        .iter()
        .map(|file| (file.local.rel_path.as_str(), file.status))
        .collect();
    if skip.len() != decisions.skip_files.len()
        || overwrite.len() != decisions.overwrite_files.len()
        || skip.iter().any(|path| !statuses.contains_key(path))
        || overwrite.iter().any(|path| {
            skip.contains(path)
                || !statuses
                    .get(path)
                    .is_some_and(|status| status.needs_overwrite())
        })
    {
        return Err(SnekBoxError::Validation(
            "Quyết định deploy không khớp danh sách đã xem.".into(),
        ));
    }
    let mut blocked = Vec::new();
    let selected = files
        .into_iter()
        .filter(|file| {
            let path = file.local.rel_path.as_str();
            if skip.contains(path) {
                return false;
            }
            if file.status == DeployFileStatus::Unreadable {
                blocked.push(path.to_string());
            }
            file.status.auto_upload() || overwrite.contains(path)
        })
        .collect();
    Ok((selected, blocked))
}

async fn download_remote_snapshot(
    client: &mut RemoteClient,
    remote_path: &str,
    cancel: &CancellationToken,
) -> Result<Option<(tempfile::TempPath, String, u64)>> {
    let snapshot = tempfile::NamedTempFile::new()?.into_temp_path();
    let transfer = tokio::time::timeout(
        Duration::from_secs(600),
        client.download_into_file(remote_path, snapshot.as_ref(), cancel),
    )
    .await
    .map_err(|_| SnekBoxError::Service("Hết thời gian đọc tệp trên host.".into()))?;
    match transfer {
        Ok(()) => {
            let path: &Path = snapshot.as_ref();
            let size = fs::metadata(path)?.len();
            let path = path.to_path_buf();
            let sha = tokio::task::spawn_blocking(move || sha256_file(&path))
                .await
                .map_err(|err| SnekBoxError::Process(err.to_string()))??;
            Ok(Some((snapshot, sha, size)))
        }
        Err(SnekBoxError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn collect_target_files(
    project_dir: &Path,
    target: &DeployTarget,
    options: &Value,
    baselines_dir: &Path,
) -> Result<(Vec<LocalDeployFile>, crate::conflicts::BaselineDoc)> {
    let baseline = load_baseline(baselines_dir, &target.baseline_key(project_dir));
    let mut files = collect_upload_files(project_dir, options)?;
    let incremental = options
        .get("incremental")
        .and_then(Value::as_bool)
        .unwrap_or(options["quickMode"] == "changed");
    if incremental {
        files.retain(|file| {
            baseline
                .files
                .get(&file.rel_path)
                .is_none_or(|entry| entry.sha256 != file.sha256)
        });
    }
    Ok((files, baseline))
}

pub async fn inspect_remote_changes(
    project_dir: &Path,
    ftp_config: &Value,
    options: &Value,
    _profile_id: &str,
    baselines_dir: &Path,
) -> Result<Value> {
    let target = DeployTarget::from_config(ftp_config)?;
    let project_dir = project_dir.canonicalize()?;
    let (files, baseline) = {
        let project_dir = project_dir.clone();
        let target = target.clone();
        let options = options.clone();
        let baselines_dir = baselines_dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            collect_target_files(&project_dir, &target, &options, &baselines_dir)
        })
        .await
        .map_err(|err| SnekBoxError::Process(err.to_string()))??
    };
    let preview_id = format!("prev_{}", Uuid::new_v4().simple());
    let mut items = Vec::with_capacity(files.len());
    let mut planned = Vec::with_capacity(files.len());
    let mut upload = 0;
    let mut same = 0;
    let mut decisions = 0;
    let mut blocked = 0;
    let mut cached_diffs = 0;
    let cancel = CancellationToken::new();
    let mut client = if files.is_empty() {
        None
    } else {
        Some(connect_ftp(ftp_config).await?.0)
    };

    for local in files {
        let snapshot = download_remote_snapshot(
            client.as_mut().unwrap(),
            &target.remote_path(&local.rel_path),
            &cancel,
        )
        .await;
        let base_sha = baseline
            .files
            .get(&local.rel_path)
            .map(|entry| entry.sha256.as_str());
        let mut can_diff = false;
        let (status, reason, remote_sha, remote_size) = match snapshot {
            Ok(Some((snapshot, sha, size))) => {
                let case = classify_conflict(base_sha, &local.sha256, Some(&sha));
                let (status, reason) = match case {
                    ConflictCase::Unchanged | ConflictCase::BothModifiedSame => {
                        (DeployFileStatus::SameAsRemote, "Nội dung giống host.")
                    }
                    ConflictCase::LocalModifiedOnly => {
                        (DeployFileStatus::SafeUpdate, "Host còn khớp mốc deploy.")
                    }
                    _ if base_sha.is_none() => (
                        DeployFileStatus::NoBaseline,
                        "Host đã có tệp và chưa có mốc so sánh.",
                    ),
                    _ => (
                        DeployFileStatus::RemoteModified,
                        "Host đã thay đổi từ lần deploy trước.",
                    ),
                };
                let extension = Path::new(&local.rel_path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("");
                if status.needs_overwrite()
                    && cached_diffs < 32
                    && matches!(extension, "css" | "html" | "js" | "md" | "txt" | "php")
                    && !local.rel_path.starts_with("config/")
                    && local.size <= 32 * 1024
                    && size <= 32 * 1024
                {
                    let read_text = |path: &Path| -> Option<String> {
                        let file = File::open(path).ok()?;
                        let mut value = String::new();
                        file.take(32 * 1024 + 1).read_to_string(&mut value).ok()?;
                        (value.len() <= 32 * 1024 && !value.contains('\0')).then_some(value)
                    };
                    if let (Some(local_text), Some(remote_text)) = (
                        read_text(Path::new(&local.abs_path)),
                        read_text(snapshot.as_ref()),
                    ) {
                        store_preview_diff(&preview_id, &local.rel_path, local_text, remote_text);
                        cached_diffs += 1;
                        can_diff = true;
                    }
                }
                (status, reason, Some(sha), Some(size))
            }
            Ok(None) if base_sha.is_some() => (
                DeployFileStatus::RemoteDeleted,
                "Host đã xóa tệp sau lần deploy trước.",
                None,
                None,
            ),
            Ok(None) => (
                DeployFileStatus::NewFile,
                "Host xác nhận chưa có tệp.",
                None,
                None,
            ),
            Err(_) => {
                client = connect_ftp(ftp_config)
                    .await
                    .ok()
                    .map(|connection| connection.0);
                (
                    DeployFileStatus::Unreadable,
                    "Không xác định được nội dung trên host.",
                    None,
                    None,
                )
            }
        };
        upload += usize::from(status.auto_upload());
        decisions += usize::from(status.needs_overwrite());
        same += usize::from(status == DeployFileStatus::SameAsRemote);
        blocked += usize::from(status == DeployFileStatus::Unreadable);
        items.push(json!({
            "relPath": local.rel_path,
            "status": status,
            "reason": reason,
            "requiresDecision": status.needs_overwrite(),
            "canDiff": can_diff,
            "localSize": local.size,
            "remoteSize": remote_size,
            "remoteExists": remote_sha.is_some()
        }));
        planned.push(PlannedFile {
            local,
            status,
            remote_sha,
        });
        if client.is_none() {
            return Err(SnekBoxError::Service(
                "Mất kết nối host khi đối chiếu danh sách deploy.".into(),
            ));
        }
    }
    if let Some(mut client) = client {
        let _ = tokio::time::timeout(Duration::from_secs(5), client.quit()).await;
    }
    let report = json!({
        "previewId": preview_id,
        "expiresAt": (Utc::now() + chrono::TimeDelta::minutes(10)).to_rfc3339(),
        "target": target,
        "hasBaseline": !baseline.files.is_empty(),
        "scannedCount": items.len(),
        "totalCount": items.len(),
        "summary": {"upload": upload, "requiresDecision": decisions, "sameAsRemote": same, "blocked": blocked},
        "writeAllowed": target.environment == "demo"
            && matches!(options["quickMode"].as_str(), Some("changed" | "full" | "assets" | "upload" | "templates" | "config")),
        "items": items
    });
    if report["writeAllowed"] == true {
        keep_plan(
            preview_id,
            DeployPlan {
                issued_at: Instant::now(),
                project_dir,
                target,
                files: planned,
                backup_source: None,
                parent_deploy_id: None,
            },
        );
    }
    Ok(report)
}

pub async fn inspect_deploy_conflicts_live(
    project_dir: &Path,
    ftp_config: &Value,
    options: &Value,
    profile_id: &str,
    baselines_dir: &Path,
) -> Result<Value> {
    inspect_remote_changes(project_dir, ftp_config, options, profile_id, baselines_dir).await
}

pub async fn test_ftp_connection(ftp_config: &Value) -> Result<Value> {
    let (mut client, host, remote_base, port, _) = connect_ftp(ftp_config).await?;
    let list_res = client.list(&remote_base).await;
    client.quit().await;
    let count = list_res?.len();
    Ok(json!({
        "ok": true,
        "host": host,
        "port": port,
        "remotePath": remote_base,
        "entries": count
    }))
}

pub async fn list_remote_directory(ftp_config: &Value, remote_dir: &str) -> Result<Value> {
    let (mut client, _, _, _, _) = connect_ftp(ftp_config).await?;
    let target = if remote_dir.trim().is_empty() {
        "/"
    } else {
        remote_dir.trim()
    };
    let entries = client.list(target).await?;
    client.quit().await;
    Ok(json!({ "path": target, "entries": entries }))
}

pub async fn scan_remote_domains(ftp_config: &Value) -> Result<Vec<String>> {
    let (mut client, _, _, _, _) = connect_ftp(ftp_config).await?;
    let entries = client.list("/").await;
    client.quit().await;
    Ok(entries?
        .into_iter()
        .filter(|e| e.is_directory && !e.name.starts_with('.'))
        .map(|e| format!("/{}/public_html", e.name))
        .collect())
}

pub async fn create_remote_folder(
    ftp_config: &Value,
    parent_dir: &str,
    name: &str,
) -> Result<bool> {
    let (mut client, _, _, _, _) = connect_ftp(ftp_config).await?;
    let full = format!("{}/{}", parent_dir.trim_end_matches('/'), name.trim());
    client.mkdir_p(&full).await?;
    client.quit().await;
    Ok(true)
}

pub async fn create_remote_file(
    ftp_config: &Value,
    parent_dir: &str,
    name: &str,
    content: &str,
) -> Result<bool> {
    let (mut client, _, _, _, _) = connect_ftp(ftp_config).await?;
    let full = format!("{}/{}", parent_dir.trim_end_matches('/'), name.trim());
    client.upload_bytes(&full, content.as_bytes()).await?;
    client.quit().await;
    Ok(true)
}

pub async fn delete_remote_entry(
    ftp_config: &Value,
    remote_path: &str,
    is_directory: bool,
) -> Result<bool> {
    let (mut client, _, _, _, _) = connect_ftp(ftp_config).await?;
    if is_directory {
        client.remove_dir(remote_path).await?;
    } else {
        client.delete_file(remote_path).await?;
    }
    client.quit().await;
    Ok(true)
}

fn snapshot_local_file(
    project_dir: &Path,
    file: &LocalDeployFile,
    cancel: &CancellationToken,
) -> Result<tempfile::TempPath> {
    let path = project_dir.join(&file.rel_path);
    if !path.canonicalize()?.starts_with(project_dir) || !fs::symlink_metadata(&path)?.is_file() {
        return Err(SnekBoxError::Conflict(
            "Đường dẫn local đã thay đổi.".into(),
        ));
    }
    let mut temp = tempfile::NamedTempFile::new()?;
    let mut source = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(SnekBoxError::Conflict("Đã hủy deploy.".into()));
        }
        let bytes = source.read(&mut buffer)?;
        if bytes == 0 {
            break;
        }
        temp.write_all(&buffer[..bytes])?;
        hash.update(&buffer[..bytes]);
    }
    if hex::encode(hash.finalize()) != file.sha256 {
        return Err(SnekBoxError::Conflict(
            "Nội dung local đã thay đổi. Hãy xem trước lại.".into(),
        ));
    }
    Ok(temp.into_temp_path())
}

async fn save_verified_backup(snapshot: &Path, destination: &Path, expected: &str) -> Result<()> {
    let directory = destination.parent().unwrap();
    tokio::fs::create_dir_all(directory).await?;
    let temp = tempfile::NamedTempFile::new_in(directory)?.into_temp_path();
    tokio::fs::copy(snapshot, &temp).await?;
    let check_path: &Path = temp.as_ref();
    let check_path = check_path.to_path_buf();
    let hash = tokio::task::spawn_blocking(move || sha256_file(&check_path))
        .await
        .map_err(|error| SnekBoxError::Process(error.to_string()))??;
    if hash != expected {
        return Err(SnekBoxError::Conflict(
            "Không xác minh được bản sao lưu.".into(),
        ));
    }
    temp.persist(destination).map_err(|err| err.error)?;
    Ok(())
}

pub async fn deploy_project<F>(
    project_dir: &Path,
    ftp_config: &Value,
    decisions: Value,
    deploy_backups_dir: &Path,
    baselines_dir: &Path,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    let started = Instant::now();
    let target = DeployTarget::from_config(ftp_config)?;
    if target.environment != "demo" {
        return Err(SnekBoxError::Validation(
            "Phiên bản thử nghiệm chỉ cho phép deploy tệp vào môi trường Demo.".into(),
        ));
    }
    let decisions: DeployDecisions = serde_json::from_value(decisions).map_err(|_| {
        SnekBoxError::Validation("Cần xác nhận danh sách tệp trước khi deploy.".into())
    })?;
    let plan = deploy_plans()
        .lock()
        .unwrap()
        .remove(&decisions.preview_id)
        .filter(|plan| plan.issued_at.elapsed() < PREVIEW_TTL)
        .ok_or_else(|| {
            SnekBoxError::Conflict("Danh sách xem trước đã hết hạn hoặc đã được sử dụng.".into())
        })?;
    if plan.target != target
        || (plan.project_dir != project_dir
            && project_dir.canonicalize().ok().as_ref() != Some(&plan.project_dir))
    {
        return Err(SnekBoxError::Conflict(
            "Đích hoặc dự án đã thay đổi. Hãy xem trước lại.".into(),
        ));
    }
    let project_dir = plan.project_dir;
    let source_dir = match &plan.backup_source {
        Some(id) => deploy_backups_dir
            .join(id)
            .join("original")
            .canonicalize()?,
        None => project_dir.clone(),
    };
    let operation = if plan.backup_source.is_some() {
        "rollback"
    } else {
        "deploy"
    };
    let (files, blocked) = choose_files(plan.files, &decisions)?;
    let deploy_id = format!("dep_{}", Uuid::new_v4().simple());
    let backup_dir = deploy_backups_dir.join(&deploy_id);
    let mut client = if files.is_empty() {
        None
    } else {
        Some(connect_ftp(ftp_config).await?.0)
    };
    if !files.is_empty() {
        fs::create_dir_all(backup_dir.join("journal"))?;
        write_json_atomic(
            &backup_dir.join("session.json"),
            &json!({
                "version": 2, "deployId": deploy_id, "target": target,
                "operation": operation, "backupSource": plan.backup_source, "parentDeployId": plan.parent_deploy_id,
                "projectDir": project_dir, "createdAt": Utc::now().to_rfc3339(),
                "files": files.iter().map(|file| &file.local.rel_path).collect::<Vec<_>>(),
                "plannedFiles": files.iter().map(|file| json!({
                    "relPath": file.local.rel_path, "sha256": file.local.sha256, "size": file.local.size, "previousSha": file.remote_sha
                })).collect::<Vec<_>>()
            }),
            false,
        )?;
    }

    let mut uploaded_list = Vec::new();
    let mut failed_files: Vec<_> = blocked.into_iter().map(|path| json!({
        "relPath": path, "stage": "preview", "message": "Không xác định được nội dung trên host."
    })).collect();
    let mut uploaded_baseline = HashMap::new();
    let mut overwritten_count = 0;
    let mut needs_review = false;
    let mut ready_dirs = HashSet::new();

    for (index, file) in files.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        if client.is_none() {
            match connect_ftp(ftp_config).await {
                Ok((connection, ..)) => client = Some(connection),
                Err(_) => {
                    failed_files.extend(files[index..].iter().map(|pending| json!({
                        "relPath": pending.local.rel_path, "stage": "connect", "message": "Mất kết nối host."
                    })));
                    break;
                }
            }
        }
        let connection = client.as_mut().unwrap();
        let path = &file.local.rel_path;
        let remote_path = target.remote_path(path);
        let parent = remote_path.rsplit_once('/').unwrap().0;
        let staging = format!("{parent}/.snekbox-{deploy_id}-{index}.part");
        let journal = backup_dir.join("journal").join(format!("{index}.json"));
        let mut journal_entry = json!({
            "relPath": path, "previousSha": file.remote_sha, "sha256": file.local.sha256,
            "staging": staging, "state": "prepared"
        });
        let mut stage = "local_snapshot";
        let mut staged = false;
        let mut rename_started = false;
        let result = async {
            let local = file.local.clone();
            let root = source_dir.clone();
            let snapshot_cancel = cancel.clone();
            let snapshot = tokio::task::spawn_blocking(move || {
                snapshot_local_file(&root, &local, &snapshot_cancel)
            })
            .await
            .map_err(|err| SnekBoxError::Process(err.to_string()))??;
            stage = "backup";
            let previous = download_remote_snapshot(connection, &remote_path, cancel).await?;
            if previous.as_ref().map(|(_, sha, _)| sha) != file.remote_sha.as_ref() {
                return Err(SnekBoxError::Conflict(
                    "Host đã thay đổi. Hãy xem trước lại.".into(),
                ));
            }
            if let Some((backup, sha, _)) = previous {
                save_verified_backup(
                    backup.as_ref(),
                    &backup_dir.join("original").join(path),
                    &sha,
                )
                .await?;
            }
            stage = "journal";
            write_json_atomic(&journal, &journal_entry, false)?;
            stage = "upload";
            staged = true;
            tokio::time::timeout(
                Duration::from_secs(600),
                connection.stage_file(
                    &staging,
                    snapshot.as_ref(),
                    !ready_dirs.contains(parent),
                    cancel,
                ),
            )
            .await
            .map_err(|_| SnekBoxError::Service("Hết thời gian tải tệp tạm.".into()))??;
            ready_dirs.insert(parent.to_owned());
            stage = "verify_staging";
            let staged_snapshot = download_remote_snapshot(connection, &staging, cancel).await?;
            if !staged_snapshot
                .is_some_and(|(_, sha, size)| sha == file.local.sha256 && size == file.local.size)
            {
                return Err(SnekBoxError::Conflict(
                    "Nội dung tệp tạm không khớp bản đã duyệt.".into(),
                ));
            }
            stage = "recheck_remote";
            let current = download_remote_snapshot(connection, &remote_path, cancel).await?;
            if current.as_ref().map(|(_, sha, _)| sha) != file.remote_sha.as_ref() {
                return Err(SnekBoxError::Conflict(
                    "Host đã thay đổi. Hãy xem trước lại.".into(),
                ));
            }
            if cancel.is_cancelled() {
                return Err(SnekBoxError::Conflict("Đã hủy deploy.".into()));
            }
            stage = "rename";
            journal_entry["state"] = json!("committing");
            write_json_atomic(&journal, &journal_entry, false)?;
            rename_started = true;
            tokio::time::timeout(
                Duration::from_secs(30),
                connection.rename_staged_file(&staging, &remote_path),
            )
            .await
            .map_err(|_| SnekBoxError::Service("Hết thời gian chờ đổi tên trên host.".into()))??;
            stage = "verify_remote";
            let verification =
                download_remote_snapshot(connection, &remote_path, &CancellationToken::new())
                    .await?;
            if !verification
                .is_some_and(|(_, sha, size)| sha == file.local.sha256 && size == file.local.size)
            {
                return Err(SnekBoxError::Conflict(
                    "Không xác minh được nội dung sau đổi tên.".into(),
                ));
            }
            stage = "journal";
            journal_entry["state"] = json!("verified");
            write_json_atomic(&journal, &journal_entry, false)?;
            Ok::<_, SnekBoxError>(())
        }
        .await;
        match result {
            Ok(()) => {
                overwritten_count += usize::from(file.remote_sha.is_some());
                uploaded_list.push(path.clone());
                uploaded_baseline.insert(
                    path.clone(),
                    BaselineEntry {
                        sha256: file.local.sha256.clone(),
                        size: file.local.size,
                        deployed_at: Utc::now().to_rfc3339(),
                        deploy_id: deploy_id.clone(),
                        transformed: false,
                        rolled_back: operation == "rollback",
                    },
                );
            }
            Err(error) => {
                client = None;
                ready_dirs.remove(parent);
                if staged && !rename_started {
                    let _ = tokio::time::timeout(Duration::from_secs(10), async {
                        let (mut cleanup, ..) = connect_ftp(ftp_config).await?;
                        cleanup.remove_staging_file(&staging).await
                    })
                    .await;
                }
                failed_files.push(json!({
                    "relPath": path, "stage": stage, "message": snekbox_core::sanitize_secret_text(&error.to_string())
                }));
                if rename_started {
                    needs_review = true;
                    break;
                }
            }
        }
        on_progress(json!({
            "deployId": deploy_id, "file": path, "index": index + 1, "total": files.len(),
            "percent": ((index + 1) * 100) / files.len()
        }));
    }
    if let Some(mut connection) = client {
        let _ = tokio::time::timeout(Duration::from_secs(5), connection.quit()).await;
    }
    if !uploaded_baseline.is_empty() {
        if let Err(error) = update_baseline_entries(
            baselines_dir,
            &target.baseline_key(&project_dir),
            &uploaded_baseline,
        ) {
            failed_files.push(json!({ "stage": "baseline", "message": error.to_string() }));
        }
    }
    let status = if needs_review {
        "needs_review"
    } else if cancel.is_cancelled() {
        "cancelled"
    } else if !failed_files.is_empty() && uploaded_list.is_empty() {
        "failed"
    } else if !failed_files.is_empty() {
        "partial"
    } else if uploaded_list.is_empty() {
        "no_changes"
    } else {
        "success"
    };

    let mut report = json!({
        "deployId": deploy_id, "target": target, "host": target.host, "remoteBase": target.remote_base,
        "status": status, "operation": operation, "parentDeployId": plan.parent_deploy_id, "uploadedCount": uploaded_list.len(), "uploadedList": uploaded_list,
        "failedFiles": failed_files, "overwrittenCount": overwritten_count,
        "newCount": uploaded_list.len() - overwritten_count, "backupReady": overwritten_count > 0,
        "restoredCount": if operation == "rollback" { uploaded_list.len() } else { 0 },
        "backupDir": if files.is_empty() { String::new() } else { backup_dir.display().to_string() },
        "durationMs": started.elapsed().as_millis() as u64
    });
    if !files.is_empty() {
        if let Err(error) = write_json_atomic(&backup_dir.join("result.json"), &report, false) {
            report["historyError"] = json!(error.to_string());
        }
    }
    Ok(report)
}

pub async fn sync_database_to_host(
    db_client: &DatabaseClient,
    local_db_name: &str,
    backups_dir: &Path,
    ftp_config: Option<&Value>,
    db_config: Option<&Value>,
) -> Result<Value> {
    sync_database_to_host_cancellable(
        db_client,
        local_db_name,
        backups_dir,
        ftp_config,
        db_config,
        CancellationToken::new(),
    )
    .await
}

pub async fn sync_database_to_host_cancellable(
    db_client: &DatabaseClient,
    local_db_name: &str,
    backups_dir: &Path,
    ftp_config: Option<&Value>,
    db_config: Option<&Value>,
    cancel: CancellationToken,
) -> Result<Value> {
    let started = Instant::now();
    let local_db_name = snekbox_database::validate_db_name(local_db_name)?;
    let filename = format!(
        "sync-{}-{}-{}.sql",
        local_db_name,
        Utc::now().format("%Y%m%d-%H%M%S"),
        Uuid::new_v4().simple()
    );
    let out_sql = backups_dir.join(&filename);
    db_client
        .export_database_cancellable(&local_db_name, &out_sql, "both", &cancel)
        .await?;
    let source = out_sql.clone();
    let filter_cancel = cancel.clone();
    let filtered_sql = out_sql.with_extension("remote.sql");
    let destination = filtered_sql.clone();
    let bytes = tokio::task::spawn_blocking(move || -> Result<_> {
        if filter_cancel.is_cancelled() {
            return Err(SnekBoxError::Process(
                "Đã hủy đồng bộ cơ sở dữ liệu.".into(),
            ));
        }
        let sanitized =
            tempfile::NamedTempFile::new_in(source.parent().unwrap_or_else(|| Path::new(".")))?;
        let bytes = filter_sql_dump(&source, sanitized.path(), &filter_cancel)?;
        if filter_cancel.is_cancelled() {
            return Err(SnekBoxError::Process(
                "Đã hủy đồng bộ cơ sở dữ liệu.".into(),
            ));
        }
        sanitized
            .persist_noclobber(destination)
            .map_err(|error| error.error)?;
        Ok(bytes)
    })
    .await
    .map_err(|e| SnekBoxError::Process(e.to_string()))??;

    let empty_cfg = json!({});
    let db_cfg = db_config.unwrap_or(&empty_cfg);
    let import_method = resolve_import_method(db_cfg, true);
    let mut uploaded_remote_path = String::new();
    if let Some(ftp_cfg) = ftp_config {
        let (host, _, _, _, _, _) = ftp_creds(ftp_cfg);
        if !host.is_empty() {
            let (mut client, _, remote_base, _, _) = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(SnekBoxError::Process("Đã hủy đồng bộ cơ sở dữ liệu.".into())),
                result = connect_ftp(ftp_cfg) => result?,
            };
            let remote_path = format!(
                "{}/.snekbox-sync/{}",
                remote_base.trim_end_matches('/'),
                filename
            );
            let staging = format!("{remote_path}.part");
            let transferred = async {
                client
                    .stage_file(&staging, &filtered_sql, true, &cancel)
                    .await?;
                if cancel.is_cancelled() {
                    return Err(SnekBoxError::Process(
                        "Đã hủy đồng bộ cơ sở dữ liệu.".into(),
                    ));
                }
                tokio::time::timeout(
                    Duration::from_secs(30),
                    client.rename_staged_file(&staging, &remote_path),
                )
                .await
                .map_err(|_| {
                    SnekBoxError::Service(
                        "Hết thời gian chờ xác nhận đổi tên tệp SQL trên máy chủ.".into(),
                    )
                })?
            }
            .await;
            if let Err(error) = transferred {
                drop(client);
                let _ = tokio::time::timeout(Duration::from_secs(15), async {
                    let (mut cleanup, ..) = connect_ftp(ftp_cfg).await?;
                    cleanup.remove_staging_file(&staging).await
                })
                .await;
                return Err(error);
            }
            let _ = tokio::time::timeout(Duration::from_secs(5), client.quit()).await;
            uploaded_remote_path = remote_path;
        }
    }

    Ok(json!({
        "ok": true,
        "exportedSqlFile": filtered_sql.display().to_string(),
        "originalSqlFile": out_sql.display().to_string(),
        "uploadedRemotePath": uploaded_remote_path,
        "importMethod": import_method,
        "bytes": bytes,
        "durationMs": started.elapsed().as_millis() as u64
    }))
}

pub async fn check_remote_database(ftp_config: &Value, db_config: Option<&Value>) -> Result<Value> {
    let (host, _, _, _, _, _) = ftp_creds(ftp_config);
    let protocol = ftp_config
        .get("protocol")
        .and_then(|v| v.as_str())
        .unwrap_or("ftp")
        .to_string();
    let empty_cfg = json!({});
    let db_cfg = db_config.unwrap_or(&empty_cfg);
    let import_method = resolve_import_method(db_cfg, true);
    let mut remote_connected = false;
    let message = if host.is_empty() {
        "Thiếu host FTP/SFTP để kiểm tra.".to_string()
    } else {
        match connect_ftp(ftp_config).await {
            Ok((mut client, _, _, _, _)) => {
                remote_connected = true;
                let _ = tokio::time::timeout(Duration::from_secs(5), client.quit()).await;
                format!(
                    "Kết nối {} thành công. Phương thức import đề xuất: {}.",
                    protocol.to_ascii_uppercase(),
                    import_method
                )
            }
            Err(e) => format!(
                "Không kết nối được {}: {}",
                protocol.to_ascii_uppercase(),
                e
            ),
        }
    };
    Ok(json!({
        "ok": !host.is_empty() && remote_connected,
        "host": host,
        "protocol": protocol,
        "importMethod": import_method,
        "remoteConnected": remote_connected,
        "message": message
    }))
}

pub fn load_deploy_history(file: &Path) -> Vec<Value> {
    if !file.exists() {
        return Vec::new();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .unwrap_or_default()
}

pub fn load_deploy_history_with_pending(file: &Path, backups_dir: &Path, busy: bool) -> Vec<Value> {
    let mut history = load_deploy_history(file);
    if busy {
        return history;
    }
    let known: HashMap<_, _> = history
        .iter()
        .enumerate()
        .filter_map(|(index, row)| row["deployId"].as_str().map(|id| (id.to_string(), index)))
        .collect();
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return history;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !id.starts_with("dep_") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(path.join("session.json")) else {
            continue;
        };
        let Ok(session) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let reconciled = fs::read_to_string(path.join("reconciliation.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
        let mut report = if let Some(index) = known.get(id) {
            history[*index].clone()
        } else {
            let mut report = fs::read_to_string(path.join("result.json")).ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                .unwrap_or_else(|| json!({
                    "deployId": id, "status": "needs_review", "target": session["target"],
                    "host": session["target"]["host"], "remoteBase": session["target"]["remoteBase"],
                    "backupDir": path, "operation": session["operation"],
                    "detail": "Phiên bị gián đoạn. Hãy đối chiếu nội dung trên host.",
                }));
            report["at"] = session["createdAt"].clone();
            report["project"] = json!(Path::new(session["projectDir"].as_str().unwrap_or(""))
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Deploy"));
            report
        };
        report["canReconcile"] = json!(true);
        if let Some(reconciled) = reconciled {
            if report["status"] == "needs_review" {
                report["status"] = reconciled["status"].clone();
                report["uploadedCount"] = reconciled["uploadedCount"].clone();
                report["detail"] = json!("Đã đối chiếu nội dung trên host.");
            }
            report["reconciliation"] = reconciled;
        }
        if let Some(index) = known.get(id) {
            history[*index] = report;
        } else {
            history.push(report);
        }
    }
    history.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    history.truncate(150);
    history
}

pub fn append_deploy_history(file: &Path, entry: Value) -> Result<()> {
    let mut list = load_deploy_history(file);
    list.insert(0, entry);
    list.truncate(150);
    write_json_atomic(file, &list, false)
}

pub fn clear_deploy_backups(backups_dir: &Path, history_file: &Path) -> Result<Value> {
    let mut removed = 0usize;
    if backups_dir.exists() {
        for entry in fs::read_dir(backups_dir)?.flatten() {
            let p = entry.path();
            if p.is_dir() && fs::remove_dir_all(&p).is_ok() {
                removed += 1;
            }
        }
    }
    let mut hist = load_deploy_history(history_file);
    for item in &mut hist {
        if let Some(obj) = item.as_object_mut() {
            obj.insert("backupReady".into(), Value::Bool(false));
        }
    }
    let _ = write_json_atomic(history_file, &hist, false);
    Ok(json!({ "removedCount": removed }))
}

pub fn list_deploy_sessions(sessions_dir: &Path) -> Vec<Value> {
    if !sessions_dir.exists() {
        return Vec::new();
    }
    fs::read_dir(sessions_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            fs::read_to_string(p)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
        })
        .collect()
}

pub fn preview_rollback(deploy_id: &str, backups_dir: &Path) -> Result<Value> {
    if !deploy_id.starts_with("dep_")
        || !deploy_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(SnekBoxError::Validation(
            "Mã phiên deploy không hợp lệ.".into(),
        ));
    }
    let dir = backups_dir.join(deploy_id);
    let detail = if dir.join("session.json").is_file() {
        dir.join("session.json")
    } else {
        dir.join("rollback-meta.json")
    };
    if !detail.is_file() {
        return Err(SnekBoxError::NotFound(
            "Không tìm thấy bản sao lưu của phiên deploy.".into(),
        ));
    }
    let meta: Value = serde_json::from_str(&fs::read_to_string(detail)?)?;
    let target = meta.get("target").unwrap_or(&meta);
    Ok(json!({
        "ok": false, "deployId": deploy_id, "host": target["host"],
        "environment": target["environment"], "remoteBase": target["remoteBase"],
        "blockers": [format!("Nhật ký và bản sao lưu cục bộ tại {}", dir.display())]
    }))
}

pub async fn verify_deployed_url(url: &str) -> Result<Value> {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(SnekBoxError::Validation(
            "URL kiểm tra phải bắt đầu bằng http:// hoặc https://".into(),
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| SnekBoxError::Other(e.to_string()))?;
    let started = Instant::now();
    let res = client
        .get(url.trim())
        .send()
        .await
        .map_err(|e| SnekBoxError::Other(format!("Không truy cập được URL: {}", e)))?;
    let status = res.status().as_u16();
    Ok(json!({
        "ok": (200..400).contains(&status),
        "status": status,
        "latencyMs": started.elapsed().as_millis() as u64,
        "url": url.trim()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deploy_presets_and_exclusions() {
        let project = tempfile::tempdir().unwrap();
        for name in [
            "assets/a.css",
            "public/b.css",
            "upload/a.jpg",
            "upload/thumbs/a.jpg",
            "config/app.php",
            "config/app.test.php",
            "vendor/autoload.php",
            ".env",
            "backup.sql",
            "keep.php",
        ] {
            let path = project.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, name).unwrap();
        }
        for (mode, expected) in [
            ("database", vec![]),
            ("assets", vec!["assets/a.css", "public/b.css"]),
            ("upload", vec!["upload/a.jpg"]),
            (
                "full",
                vec![
                    "assets/a.css",
                    "config/app.php",
                    "keep.php",
                    "public/b.css",
                    "upload/a.jpg",
                ],
            ),
            (
                "changed",
                vec![
                    "assets/a.css",
                    "config/app.php",
                    "keep.php",
                    "public/b.css",
                    "upload/a.jpg",
                ],
            ),
        ] {
            let files = collect_upload_files(
                project.path(),
                &json!({
                    "quickMode": mode, "excludePatterns": "  *.test.php  \n"
                }),
            )
            .unwrap();
            assert_eq!(
                files
                    .into_iter()
                    .map(|file| file.rel_path)
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn rejects_unsupported_protocols_before_connecting() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        for protocol in ["ftps", "invalid"] {
            let result = RemoteClient::connect_from(
                protocol,
                "127.0.0.1",
                listener.local_addr().unwrap().port(),
                "user",
                "pass",
            )
            .await;
            assert!(matches!(result, Err(SnekBoxError::Validation(_))));
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(30), listener.accept())
                .await
                .is_err()
        );
        let config = json!({ "protocol": "sftp", "host": "localhost", "user": "user" });
        assert_eq!(DeployTarget::from_config(&config).unwrap().port, 22);
    }

    #[test]
    fn sanitizes_definer_and_database_statements() {
        let raw = "CREATE DATABASE `foo`;\nUSE `foo`;\nCREATE DEFINER=`root`@`localhost` VIEW v AS SELECT 1;\n";
        let clean = sanitize_sql_for_remote_import(raw);
        assert!(!clean.contains("CREATE DATABASE"));
        assert!(!clean.contains("USE `foo`"));
        assert!(!clean.contains("DEFINER="));
        assert!(clean.contains("CREATE VIEW v AS SELECT 1;"));
    }

    #[test]
    fn streams_structural_lines_and_filters_a_clause_crossing_a_chunk_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.sql");
        let target = dir.path().join("target.sql");
        let head = format!("CREATE {}", " ".repeat(256 * 1024 - 10));
        let end = format!("VIEW v AS SELECT '{}';\n", "ế".repeat(1_500_000));
        let original = format!("USE `old`;\n{head}DEFINER=`root`@`localhost` {end}");
        fs::write(&source, &original).unwrap();
        let bytes = filter_sql_dump(&source, &target, &CancellationToken::new()).unwrap();
        let expected = format!("{head}{end}");
        assert_eq!(bytes, expected.len() as u64);
        assert_eq!(fs::read_to_string(&target).unwrap(), expected);
        assert_eq!(fs::read_to_string(&source).unwrap(), original);
    }

    #[test]
    fn streams_large_inserts_and_keeps_the_original_dump() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.sql");
        let target = dir.path().join("remote.sql");
        let data = format!(
            "INSERT INTO t VALUES ('{} DEFINER=`a`@`b`');\n",
            "ế".repeat(260_000)
        );
        let dump = format!(
            "CREATE DATABASE old;\n{data}CREATE DEFINER=`root`@`localhost` VIEW v AS SELECT 1;\n"
        );
        fs::write(&source, &dump).unwrap();
        let token = CancellationToken::new();
        let size = filter_sql_dump(&source, &target, &token).unwrap();
        let filtered = fs::read_to_string(&target).unwrap();
        assert_eq!(filtered, format!("{data}CREATE VIEW v AS SELECT 1;\n"));
        assert_eq!(size, filtered.len() as u64);
        assert_eq!(fs::read_to_string(&source).unwrap(), dump);

        fs::write(&source, [0xff]).unwrap();
        assert!(filter_sql_dump(&source, &target, &token).is_err());
        assert_eq!(fs::read(&source).unwrap(), [0xff]);
        token.cancel();
        assert!(filter_sql_dump(&source, &target, &token).is_err());
    }
}
