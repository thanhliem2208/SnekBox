use crate::conflicts::{
    build_baseline_key, classify_conflict, load_baseline, store_preview_diff,
    sync_baseline_after_rollback, update_baseline_entries, BaselineEntry, ConflictCase,
};
use crate::ftp::RemoteClient;
use chrono::Utc;
use mystack_core::{MyStackError, Result};
use mystack_database::DatabaseClient;
use mystack_storage::write_json_atomic;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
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

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn ftp_creds(cfg: &Value) -> (String, u16, String, String, String, String) {
    let host = cfg
        .get("host")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let port = cfg.get("port").and_then(|v| v.as_u64()).unwrap_or(21) as u16;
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
        if port == 0 { 21 } else { port },
        user,
        pass,
        if remote.is_empty() { "/".into() } else { remote },
        env,
    )
}

async fn connect_ftp(cfg: &Value) -> Result<(RemoteClient, String, String, u16, String)> {
    let (host, port, user, pass, remote_base, env) = ftp_creds(cfg);
    if host.is_empty() {
        return Err(MyStackError::Validation("Thiếu host FTP/SFTP.".into()));
    }
    if crate::profiles::is_legacy_encrypted_secret(&pass) {
        return Err(MyStackError::Validation(
            "Mật khẩu của profile này được mã hóa từ bản Electron (enc:). Vui lòng nhập lại mật khẩu để sử dụng trên MyStack 2.0.".into(),
        ));
    }
    let proto = cfg
        .get("protocol")
        .and_then(|v| v.as_str())
        .unwrap_or("ftp");
    let client = RemoteClient::connect_from(proto, &host, port, &user, &pass).await?;
    Ok((client, host, remote_base, port, env))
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
        updates.push(("DB_PASSWORD".into(), format!("\"{}\"", db_pass.replace('"', "\\\""))));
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
    static DEFINER_RE: OnceLock<Regex> = OnceLock::new();
    let definer_re = DEFINER_RE.get_or_init(|| Regex::new(r"(?i)DEFINER\s*=\s*`[^`]*`@`[^`]*`\s*").unwrap());
    sql.lines()
        .filter(|line| {
            let t = line.trim().to_ascii_uppercase();
            !t.starts_with("CREATE DATABASE ") && !t.starts_with("DROP DATABASE ")
        })
        .map(|line| definer_re.replace_all(line, "").into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn read_project_deploy_meta(project_dir: &Path) -> Result<Value> {
    if !project_dir.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy thư mục dự án.".into()));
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
    let mut excludes = vec![".git".to_string(), "node_modules".to_string(), ".env.bak".to_string()];
    if let Some(arr) = options.get("excludePatterns").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                if !s.trim().is_empty() {
                    excludes.push(s.trim().to_ascii_lowercase());
                }
            }
        }
    }
    let mut out = Vec::new();
    walk_upload_dir(project_dir, project_dir, skip_thumbs_cache, &excludes, &mut out)?;
    Ok(out)
}

fn walk_upload_dir(
    root: &Path,
    current: &Path,
    skip_cache: bool,
    excludes: &[String],
    out: &mut Vec<LocalDeployFile>,
) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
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
        if excludes.iter().any(|ex| lower_name == *ex || lower_rel.starts_with(ex)) {
            continue;
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk_upload_dir(root, &path, skip_cache, excludes, out)?;
        } else if meta.is_file() {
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

pub fn filter_by_quick_mode(files: Vec<LocalDeployFile>, quick_mode: &str) -> Vec<LocalDeployFile> {
    match quick_mode {
        "templates" => files
            .into_iter()
            .filter(|f| {
                f.rel_path.starts_with("templates/")
                    || f.rel_path.starts_with("resources/views/")
                    || f.rel_path.starts_with("assets/")
            })
            .collect(),
        "config" => files
            .into_iter()
            .filter(|f| f.rel_path.starts_with("config/") || f.rel_path == ".env")
            .collect(),
        "assets" => files
            .into_iter()
            .filter(|f| f.rel_path.starts_with("assets/") || f.rel_path.starts_with("public/"))
            .collect(),
        _ => files,
    }
}

fn manifest_file_path(manifests_dir: &Path, profile_id: &str, project_dir: &Path) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(format!("{}::{}", profile_id, project_dir.display()).as_bytes());
    let hex = hex::encode(hasher.finalize());
    manifests_dir.join(format!("{}.json", &hex[..20]))
}

fn load_manifest_map(file: &Path) -> HashMap<String, String> {
    if !file.exists() {
        return HashMap::new();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
        .unwrap_or_default()
}

pub fn preview_deploy(
    project_dir: &Path,
    profile_id: &str,
    manifests_dir: &Path,
    options: &Value,
) -> Result<Value> {
    let files = collect_upload_files(project_dir, options)?;
    let quick = options
        .get("quickMode")
        .and_then(|v| v.as_str())
        .unwrap_or("full");
    let filtered = filter_by_quick_mode(files, quick);
    let incremental = options
        .get("incremental")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let selected = if incremental {
        let mfile = manifest_file_path(manifests_dir, profile_id, project_dir);
        let prev = load_manifest_map(&mfile);
        filtered
            .into_iter()
            .filter(|f| prev.get(&f.rel_path).map(|s| s.as_str()) != Some(f.sha256.as_str()))
            .collect()
    } else {
        filtered
    };
    let total_bytes: u64 = selected.iter().map(|f| f.size).sum();
    Ok(json!({
        "fileCount": selected.len(),
        "totalBytes": total_bytes,
        "files": selected
    }))
}

pub fn run_pre_deploy_checks(project_dir: &Path, ftp_config: &Value, files: &[LocalDeployFile]) -> Value {
    let mut checks = Vec::new();
    let (host, _, user, _, remote, _) = ftp_creds(ftp_config);
    checks.push(json!({
        "id": "ftp_host",
        "ok": !host.is_empty() && !user.is_empty(),
        "label": "Thông tin kết nối FTP/SFTP"
    }));
    checks.push(json!({
        "id": "remote_path",
        "ok": !remote.is_empty(),
        "label": format!("Đường dẫn đích: {}", remote)
    }));
    checks.push(json!({
        "id": "project_dir",
        "ok": project_dir.exists(),
        "label": "Thư mục dự án local"
    }));
    checks.push(json!({
        "id": "files_ready",
        "ok": !files.is_empty(),
        "label": format!("{} tệp sẵn sàng tải lên", files.len())
    }));
    let ok = checks.iter().all(|c| c["ok"].as_bool() == Some(true));
    json!({ "ok": ok, "checks": checks })
}

pub fn compare_local_remote(files: &[LocalDeployFile], manifest: &HashMap<String, String>) -> Value {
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

pub async fn inspect_remote_changes(
    project_dir: &Path,
    ftp_config: &Value,
    options: &Value,
    _profile_id: &str,
    baselines_dir: &Path,
) -> Result<Value> {
    let files = collect_upload_files(project_dir, options)?;
    let (mut client, host, remote_base, port, env) = connect_ftp(ftp_config).await?;
    let key = build_baseline_key(&project_dir.display().to_string(), &host, port, &remote_base, &env);
    let baseline = load_baseline(baselines_dir, &key);
    let preview_id = format!("prev_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let mut items = Vec::new();

    for f in files.iter().take(200) {
        let remote_path = format!("{}/{}", remote_base.trim_end_matches('/'), f.rel_path);
        let remote_bytes = client.download_bytes(&remote_path).await.ok();
        let remote_sha = remote_bytes.as_deref().map(sha256_bytes);
        let base_sha = baseline.files.get(&f.rel_path).map(|e| e.sha256.as_str());
        let case = classify_conflict(base_sha, &f.sha256, remote_sha.as_deref());
        if case == ConflictCase::BothModifiedConflict {
            if let Some(ref rb) = remote_bytes {
                let local_text = fs::read_to_string(&f.abs_path).unwrap_or_default();
                let remote_text = String::from_utf8_lossy(rb).into_owned();
                store_preview_diff(&preview_id, &f.rel_path, local_text, remote_text);
            }
        }
        items.push(json!({
            "relPath": f.rel_path,
            "case": case,
            "localSha": f.sha256,
            "remoteSha": remote_sha
        }));
    }
    client.quit().await;
    Ok(json!({ "previewId": preview_id, "items": items }))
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
    let count = list_res.map(|v| v.len()).unwrap_or(0);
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
    let target = if remote_dir.trim().is_empty() { "/" } else { remote_dir.trim() };
    let entries = client.list(target).await?;
    client.quit().await;
    Ok(json!({ "path": target, "entries": entries }))
}

pub async fn scan_remote_domains(ftp_config: &Value) -> Result<Vec<String>> {
    let (mut client, _, _, _, _) = connect_ftp(ftp_config).await?;
    let entries = client.list("/").await.unwrap_or_default();
    client.quit().await;
    Ok(entries
        .into_iter()
        .filter(|e| e.is_directory && !e.name.starts_with('.'))
        .map(|e| format!("/{}/public_html", e.name))
        .collect())
}

pub async fn create_remote_folder(ftp_config: &Value, parent_dir: &str, name: &str) -> Result<bool> {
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

pub async fn deploy_project<F>(
    project_dir: &Path,
    ftp_config: &Value,
    options: &Value,
    deploy_backups_dir: &Path,
    baselines_dir: &Path,
    manifests_dir: &Path,
    profile_id: &str,
    cancel: Option<&CancellationToken>,
    mut on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    let started = Instant::now();
    let deploy_id = format!(
        "dep_{}_{}",
        Utc::now().format("%Y%m%d%H%M%S"),
        &Uuid::new_v4().simple().to_string()[..6]
    );
    let backup_before = options
        .get("backupBeforeOverwrite")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let files = collect_upload_files(project_dir, options)?;
    let total = files.len().max(1);

    let (mut client, host, remote_base, port, env) = connect_ftp(ftp_config).await?;
    let key = build_baseline_key(&project_dir.display().to_string(), &host, port, &remote_base, &env);
    let backup_dir = deploy_backups_dir.join(&deploy_id);
    if backup_before {
        fs::create_dir_all(&backup_dir)?;
    }

    let mut uploaded_list = Vec::new();
    let mut failed_files = Vec::new();
    let mut uploaded_baseline: HashMap<String, BaselineEntry> = HashMap::new();
    let mut overwritten_count = 0usize;
    let mut new_count = 0usize;

    for (idx, f) in files.iter().enumerate() {
        if cancel.map(|t| t.is_cancelled()).unwrap_or(false) {
            client.quit().await;
            return Err(MyStackError::Conflict("Đã hủy phiên deploy.".into()));
        }
        let remote_path = format!("{}/{}", remote_base.trim_end_matches('/'), f.rel_path);
        if let Some(parent_slash) = remote_path.rfind('/') {
            let parent_dir = &remote_path[..parent_slash];
            if !parent_dir.is_empty() {
                let _ = client.mkdir_p(parent_dir).await;
            }
        }
        if backup_before {
            if let Ok(existing) = client.download_bytes(&remote_path).await {
                overwritten_count += 1;
                let dest = backup_dir.join(&f.rel_path);
                if let Some(p) = dest.parent() {
                    let _ = fs::create_dir_all(p);
                }
                let _ = fs::write(&dest, existing);
            } else {
                new_count += 1;
            }
        }
        let raw_bytes = fs::read(&f.abs_path)?;
        let transform_env = options
            .get("transformEnv")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let bytes = if transform_env && (f.rel_path == ".env" || f.rel_path.ends_with("/.env")) {
            let db_cfg = options.get("dbConfig").cloned().unwrap_or(json!({}));
            transform_env_content(&String::from_utf8_lossy(&raw_bytes), &db_cfg, ftp_config)
                .into_bytes()
        } else {
            raw_bytes
        };
        match client.upload_bytes(&remote_path, &bytes).await {
            Ok(()) => {
                uploaded_list.push(f.rel_path.clone());
                uploaded_baseline.insert(
                    f.rel_path.clone(),
                    BaselineEntry {
                        sha256: f.sha256.clone(),
                        size: f.size,
                        deployed_at: Utc::now().to_rfc3339(),
                        deploy_id: deploy_id.clone(),
                        transformed: false,
                        rolled_back: false,
                    },
                );
            }
            Err(e) => {
                failed_files.push(json!({ "file": f.rel_path, "error": e.to_string() }));
            }
        }
        let pct = (((idx + 1) * 100) / total) as u32;
        on_progress(json!({
            "deployId": deploy_id,
            "file": f.rel_path,
            "index": idx + 1,
            "total": files.len(),
            "percent": pct
        }));
    }
    client.quit().await;

    let _ = update_baseline_entries(baselines_dir, &key, &uploaded_baseline);
    let mfile = manifest_file_path(manifests_dir, profile_id, project_dir);
    let mut manifest_map = load_manifest_map(&mfile);
    for (rel, entry) in &uploaded_baseline {
        manifest_map.insert(rel.clone(), entry.sha256.clone());
    }
    let _ = write_json_atomic(&mfile, &manifest_map, false);

    if backup_before {
        let meta = json!({
            "deployId": deploy_id,
            "host": host,
            "port": port,
            "remoteBase": remote_base,
            "environment": env,
            "projectDir": project_dir.display().to_string(),
            "createdAt": Utc::now().to_rfc3339(),
            "uploadedFiles": uploaded_list
        });
        let _ = write_json_atomic(&backup_dir.join("rollback-meta.json"), &meta, false);
    }

    Ok(json!({
        "deployId": deploy_id,
        "host": host,
        "remoteBase": remote_base,
        "uploadedCount": uploaded_list.len(),
        "uploadedList": uploaded_list,
        "failedFiles": failed_files,
        "overwrittenCount": overwritten_count,
        "newCount": new_count,
        "backupReady": backup_before,
        "backupDir": if backup_before { backup_dir.display().to_string() } else { String::new() },
        "durationMs": started.elapsed().as_millis() as u64
    }))
}

pub async fn sync_database_to_host(
    db_client: &DatabaseClient,
    local_db_name: &str,
    backups_dir: &Path,
    ftp_config: Option<&Value>,
    db_config: Option<&Value>,
) -> Result<Value> {
    let started = Instant::now();
    let filename = format!("sync-{}-{}.sql", local_db_name, Utc::now().format("%Y%m%d-%H%M%S"));
    let out_sql = backups_dir.join(&filename);
    let (_, bytes) = db_client.backup(local_db_name, &out_sql, |_| {})?;
    let raw = fs::read_to_string(&out_sql).unwrap_or_default();
    let sanitized = sanitize_sql_for_remote_import(&raw);
    fs::write(&out_sql, sanitized.as_bytes())?;

    let empty_cfg = json!({});
    let db_cfg = db_config.unwrap_or(&empty_cfg);
    let import_method = resolve_import_method(db_cfg, true);
    let mut uploaded_remote_path = String::new();
    if let Some(ftp_cfg) = ftp_config {
        let (host, _, _, _, _, _) = ftp_creds(ftp_cfg);
        if !host.is_empty() {
            let (mut client, _, remote_base, _, _) = connect_ftp(ftp_cfg).await?;
            let remote_path = format!(
                "{}/.mystack-sync/{}",
                remote_base.trim_end_matches('/'),
                filename
            );
            client.upload_bytes(&remote_path, sanitized.as_bytes()).await?;
            client.quit().await;
            uploaded_remote_path = remote_path;
        }
    }

    Ok(json!({
        "ok": true,
        "exportedSqlFile": out_sql.display().to_string(),
        "uploadedRemotePath": uploaded_remote_path,
        "importMethod": import_method,
        "bytes": bytes,
        "durationMs": started.elapsed().as_millis() as u64
    }))
}

pub async fn check_remote_database(
    ftp_config: &Value,
    db_config: Option<&Value>,
) -> Result<Value> {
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
                client.quit().await;
                format!(
                    "Kết nối {} thành công. Phương thức import đề xuất: {}.",
                    protocol.to_ascii_uppercase(),
                    import_method
                )
            }
            Err(e) => format!("Không kết nối được {}: {}", protocol.to_ascii_uppercase(), e),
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
            fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok())
        })
        .collect()
}

pub fn preview_rollback(deploy_id: &str, backups_dir: &Path) -> Result<Value> {
    let dir = backups_dir.join(deploy_id);
    let meta_file = dir.join("rollback-meta.json");
    if !meta_file.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy dữ liệu bản sao deploy để hoàn tác.".into()));
    }
    let raw = fs::read_to_string(&meta_file)?;
    let meta: Value = serde_json::from_str(&raw)?;
    Ok(json!({ "ok": true, "deployId": deploy_id, "meta": meta }))
}

pub async fn rollback_deploy(
    deploy_id: &str,
    ftp_config: &Value,
    backups_dir: &Path,
    baselines_dir: &Path,
) -> Result<Value> {
    let dir = backups_dir.join(deploy_id);
    let meta_file = dir.join("rollback-meta.json");
    if !meta_file.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy metadata rollback.".into()));
    }
    let meta: Value = serde_json::from_str(&fs::read_to_string(&meta_file)?)?;
    let (mut client, host, remote_base, port, env) = connect_ftp(ftp_config).await?;
    let mut restored = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur)?.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().and_then(|s| s.to_str()) != Some("rollback-meta.json") {
                let rel = p
                    .strip_prefix(&dir)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let bytes = fs::read(&p)?;
                let remote_path = format!("{}/{}", remote_base.trim_end_matches('/'), rel);
                client.upload_bytes(&remote_path, &bytes).await?;
                restored.push((rel, sha256_bytes(&bytes), bytes.len() as u64));
            }
        }
    }
    client.quit().await;

    let project_dir = meta.get("projectDir").and_then(|v| v.as_str()).unwrap_or("");
    let key = build_baseline_key(project_dir, &host, port, &remote_base, &env);
    let _ = sync_baseline_after_rollback(baselines_dir, &key, &restored, &[], deploy_id);
    Ok(json!({
        "ok": true,
        "deployId": deploy_id,
        "restoredCount": restored.len(),
        "deletedNewCount": 0
    }))
}

pub async fn verify_deployed_url(url: &str) -> Result<Value> {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(MyStackError::Validation("URL kiểm tra phải bắt đầu bằng http:// hoặc https://".into()));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| MyStackError::Other(e.to_string()))?;
    let started = Instant::now();
    let res = client
        .get(url.trim())
        .send()
        .await
        .map_err(|e| MyStackError::Other(format!("Không truy cập được URL: {}", e)))?;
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
    fn sanitizes_definer_and_database_statements() {
        let raw = "CREATE DATABASE `foo`;\nCREATE DEFINER=`root`@`localhost` VIEW v AS SELECT 1;\n";
        let clean = sanitize_sql_for_remote_import(raw);
        assert!(!clean.contains("CREATE DATABASE"));
        assert!(!clean.contains("DEFINER="));
        assert!(clean.contains("CREATE VIEW v AS SELECT 1;"));
    }
}
