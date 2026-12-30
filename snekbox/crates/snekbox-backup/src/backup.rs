use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{normalize_site_name, SnekBoxError, Result, ServiceManifest, SiteRecord};
use snekbox_database::{validate_db_name, DatabaseClient};
use snekbox_projects::render_env;
use snekbox_storage::{load_sites, set_site, write_json_atomic, write_text_atomic, WorkspacePaths};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use sysinfo::Disks;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

const SKIP_DIR_NAMES: &[&str] = &["caches", "compiled", "thumbs"];
static BACKUP_REGISTRY_WRITE: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub id: String,
    pub project: String,
    #[serde(rename = "type")]
    pub backup_type: String,
    pub file: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub database: String,
    #[serde(default)]
    pub db_name: String,
    #[serde(default)]
    pub db_file: String,
    pub note: String,
    pub created_at: String,
    pub file_count: usize,
    #[serde(default)]
    pub junctions: Vec<Value>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub full_path: String,
}

fn check_free_disk(target: &Path, min_bytes: u64) -> Result<()> {
    let disks = Disks::new_with_refreshed_list();
    let lower = target.to_string_lossy().to_ascii_lowercase();
    let chosen = disks
        .iter()
        .filter(|d| {
            let mount = d.mount_point().to_string_lossy().to_ascii_lowercase();
            lower.starts_with(&mount)
        })
        .max_by_key(|d| d.mount_point().as_os_str().len());
    if let Some(d) = chosen {
        if d.available_space() < min_bytes {
            return Err(SnekBoxError::Storage(format!(
                "Không đủ dung lượng ổ đĩa trống (cần tối thiểu {} MB).",
                min_bytes / (1024 * 1024)
            )));
        }
    }
    Ok(())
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

pub fn strip_database_directives(line: &str) -> Option<String> {
    let cleaned = line.trim_start_matches('\u{feff}');
    static CREATE_RE: OnceLock<Regex> = OnceLock::new();
    static DROP_RE: OnceLock<Regex> = OnceLock::new();
    static USE_RE: OnceLock<Regex> = OnceLock::new();
    let create_re = CREATE_RE.get_or_init(|| Regex::new(r"(?i)^\s*CREATE\s+DATABASE\b[^;]*;\s*$").unwrap());
    let drop_re = DROP_RE.get_or_init(|| Regex::new(r"(?i)^\s*DROP\s+DATABASE\b[^;]*;\s*$").unwrap());
    let use_re = USE_RE.get_or_init(|| Regex::new(r"(?i)^\s*USE\s+`?[^`;\s]+`?\s*;\s*$").unwrap());
    if create_re.is_match(cleaned) || drop_re.is_match(cleaned) || use_re.is_match(cleaned) {
        None
    } else {
        Some(cleaned.to_string())
    }
}

pub fn sanitize_sql_for_temp_restore(src: &Path, dst: &Path) -> Result<()> {
    let input = BufReader::new(File::open(src)?);
    let mut output = File::create(dst)?;
    for line in input.lines() {
        let line = line?;
        if let Some(clean) = strip_database_directives(&line) {
            writeln!(output, "{}", clean)?;
        }
    }
    output.sync_all()?;
    Ok(())
}

pub fn list_backups(paths: &WorkspacePaths) -> Vec<BackupEntry> {
    let reg = paths.backup_registry_file();
    if !reg.exists() {
        return Vec::new();
    }
    let dir = paths.backup_projects_dir();
    fs::read_to_string(reg)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<BackupEntry>>(&s).ok())
        .map(|items| {
            items
                .into_iter()
                .map(|mut e| {
                    let full = dir.join(&e.file);
                    e.exists = full.exists();
                    e.full_path = full.display().to_string();
                    if e.db_name.is_empty() && !e.database.is_empty() {
                        e.db_name = e.database.clone();
                    }
                    if e.db_file.is_empty() && !e.database.is_empty() {
                        e.db_file = "database.sql".into();
                    }
                    e
                })
                .collect()
        })
        .unwrap_or_default()
}

fn save_registry(paths: &WorkspacePaths, list: &[BackupEntry]) -> Result<()> {
    write_json_atomic(&paths.backup_registry_file(), &list, false)
}

fn add_dir_to_zip(
    writer: &mut ZipWriter<File>,
    root: &Path,
    current: &Path,
    skip_cache: bool,
    junctions: &mut Vec<Value>,
    count: &mut usize,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for entry in fs::read_dir(current)? {
        if cancel.map(|t| t.is_cancelled()).unwrap_or(false) {
            return Err(SnekBoxError::Conflict("Đã hủy tiến trình sao lưu.".into()));
        }
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&path)
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            junctions.push(json!({ "rel": rel, "target": target }));
            continue;
        }
        if meta.is_dir() {
            if skip_cache && SKIP_DIR_NAMES.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            add_dir_to_zip(writer, root, &path, skip_cache, junctions, count, cancel)?;
        } else if meta.is_file() {
            let zip_name = format!("source/{}", rel);
            writer
                .start_file(&zip_name, options)
                .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
            let mut f = File::open(&path)?;
            std::io::copy(&mut f, writer)?;
            *count += 1;
        }
    }
    Ok(())
}

pub fn create_backup<F>(
    paths: &WorkspacePaths,
    site: &SiteRecord,
    db_client: Option<&DatabaseClient>,
    backup_type: &str,
    note: &str,
    retention: usize,
    cancel: Option<&CancellationToken>,
    mut on_progress: F,
) -> Result<BackupEntry>
where
    F: FnMut(Value),
{
    let btype = match backup_type {
        "source" => "source",
        "database" => "database",
        _ => "full",
    };
    if btype == "database" && site.db_name.is_empty() {
        return Err(SnekBoxError::Validation(
            "Dự án chưa liên kết database để sao lưu.".into(),
        ));
    }
    let needs_db = btype == "database" || (btype == "full" && !site.db_name.is_empty());
    if needs_db && db_client.is_none() {
        return Err(SnekBoxError::Service(format!(
            "Máy chủ database chưa chạy (cần xuất DB \"{}\"). Giữ nguyên các bản backup cũ.",
            site.db_name
        )));
    }

    let id = format!(
        "bk_{}_{}",
        Utc::now().format("%Y%m%d%H%M%S"),
        &Uuid::new_v4().simple().to_string()[..6]
    );
    let backups_dir = paths.backup_projects_dir();
    fs::create_dir_all(&backups_dir)?;
    check_free_disk(&backups_dir, 200 * 1024 * 1024)?;
    let zip_name = format!("{}-{}-{}.zip", site.name, btype, Utc::now().format("%Y%m%d-%H%M%S"));
    let zip_path = backups_dir.join(&zip_name);
    let part_path = backups_dir.join(format!("{}.part", zip_name));
    let job_tmp = paths.job_tmp_dir(&id);
    fs::create_dir_all(&job_tmp)?;

    let res = (|| -> Result<BackupEntry> {
        let out_file = File::create(&part_path)?;
        let mut writer = ZipWriter::new(out_file);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut file_count = 0usize;
        let mut junctions = Vec::new();

        if btype != "database" {
            on_progress(json!({ "stage": "source", "label": "Đang nén mã nguồn…", "percent": 30 }));
            add_dir_to_zip(
                &mut writer,
                Path::new(&site.directory),
                Path::new(&site.directory),
                true,
                &mut junctions,
                &mut file_count,
                cancel,
            )?;
        }

        if needs_db {
            on_progress(json!({ "stage": "database", "label": "Đang xuất database…", "percent": 65 }));
            let sql_path = job_tmp.join("database.sql");
            let client = db_client.unwrap();
            client.backup(&site.db_name, &sql_path, |_| {})?;
            writer
                .start_file("database.sql", opts)
                .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
            let mut sql_file = File::open(&sql_path)?;
            std::io::copy(&mut sql_file, &mut writer)?;
            file_count += 1;
        }

        let manifest = json!({
            "id": id,
            "project": site.name,
            "projectDir": site.directory,
            "type": btype,
            "database": if needs_db { site.db_name.as_str() } else { "" },
            "dbName": if needs_db { site.db_name.as_str() } else { "" },
            "dbFile": if needs_db { "database.sql" } else { "" },
            "note": note,
            "createdAt": Utc::now().to_rfc3339(),
            "fileCount": file_count,
            "junctions": junctions
        });
        writer
            .start_file("backup-manifest.json", opts)
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        writer.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;
        let finished = writer
            .finish()
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        finished.sync_all()?;
        drop(finished);

        on_progress(json!({ "stage": "verify", "label": "Đang kiểm tra toàn vẹn ZIP…", "percent": 90 }));
        let hash = sha256_file(&part_path)?;
        let verify = verify_zip_path(&part_path, &hash);
        if verify.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Err(SnekBoxError::Storage(
                verify
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Xác minh ZIP backup thất bại.")
                    .into(),
            ));
        }

        fs::rename(&part_path, &zip_path)?;
        let size_bytes = fs::metadata(&zip_path)?.len();
        let entry = BackupEntry {
            id: id.clone(),
            project: site.name.clone(),
            backup_type: btype.to_string(),
            file: zip_name,
            size_bytes,
            sha256: hash,
            database: if needs_db {
                site.db_name.clone()
            } else {
                String::new()
            },
            db_name: if needs_db {
                site.db_name.clone()
            } else {
                String::new()
            },
            db_file: if needs_db {
                "database.sql".into()
            } else {
                String::new()
            },
            note: note.to_string(),
            created_at: Utc::now().to_rfc3339(),
            file_count,
            junctions,
            verified: true,
            exists: true,
            full_path: zip_path.display().to_string(),
        };

        {
            let _registry_write = BACKUP_REGISTRY_WRITE.lock().unwrap();
            let mut list = list_backups(paths);
            list.insert(0, entry.clone());
            let cap = retention.max(1);
            let mut proj_count = 0usize;
            let mut keep = Vec::new();
            let mut expired = Vec::new();
            for item in list {
                if item.project == site.name {
                    proj_count += 1;
                    if proj_count > cap {
                        expired.push(item.file);
                        continue;
                    }
                }
                keep.push(item);
            }
            save_registry(paths, &keep)?;
            for file in expired {
                let _ = fs::remove_file(backups_dir.join(file));
            }
        }
        on_progress(json!({ "stage": "done", "label": "Sao lưu hoàn tất.", "percent": 100 }));
        Ok(entry)
    })();

    let _ = fs::remove_file(&part_path);
    let _ = fs::remove_dir_all(&job_tmp);
    res
}

fn verify_zip_path(full_path: &Path, expected_sha256: &str) -> Value {
    if !full_path.exists() {
        return json!({ "ok": false, "reason": "Không tìm thấy file ZIP trên ổ đĩa." });
    }
    let Ok(current_hash) = sha256_file(full_path) else {
        return json!({ "ok": false, "reason": "Không đọc được file ZIP." });
    };
    if !expected_sha256.is_empty() && current_hash != expected_sha256 {
        return json!({ "ok": false, "reason": "Checksum SHA-256 không khớp (file có thể đã hỏng)." });
    }
    let Ok(f) = File::open(full_path) else {
        return json!({ "ok": false, "reason": "Không mở được file ZIP." });
    };
    let Ok(mut archive) = ZipArchive::new(f) else {
        return json!({ "ok": false, "reason": "Cấu trúc ZIP không hợp lệ." });
    };
    let count = archive.len();
    if count == 0 {
        return json!({ "ok": false, "reason": "File ZIP rỗng." });
    }
    let has_manifest = (0..count).any(|i| {
        archive
            .by_index(i)
            .ok()
            .map(|e| e.name().ends_with("backup-manifest.json"))
            .unwrap_or(false)
    });
    if !has_manifest {
        return json!({ "ok": false, "reason": "File ZIP thiếu backup-manifest.json." });
    }
    json!({ "ok": true, "entries": count, "sha256": current_hash })
}

pub fn verify_backup(paths: &WorkspacePaths, id: &str) -> Result<Value> {
    let entry = list_backups(paths)
        .into_iter()
        .find(|b| b.id == id)
        .ok_or_else(|| SnekBoxError::NotFound("Không tìm thấy bản backup.".into()))?;
    let full = paths.backup_projects_dir().join(&entry.file);
    Ok(verify_zip_path(&full, &entry.sha256))
}

pub fn test_restore_backup<F>(
    paths: &WorkspacePaths,
    backup_id: &str,
    db_client: Option<&DatabaseClient>,
    require_db: bool,
    mut on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    let started = Instant::now();
    let entry = list_backups(paths)
        .into_iter()
        .find(|b| b.id == backup_id)
        .ok_or_else(|| SnekBoxError::NotFound("Không tìm thấy bản backup.".into()))?;
    let zip_path = paths.backup_projects_dir().join(&entry.file);
    let verify = verify_zip_path(&zip_path, &entry.sha256);
    if verify.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let reason = verify["reason"]
            .as_str()
            .unwrap_or("Backup hỏng.")
            .to_string();
        return Ok(json!({
            "ok": false,
            "project": entry.project,
            "sha256Ok": false,
            "fileCount": 0,
            "sampleFiles": [],
            "dbChecked": false,
            "tableCount": 0,
            "sampleTables": [],
            "cleanedUp": true,
            "errors": [reason],
            "warnings": [],
            "durationMs": started.elapsed().as_millis() as u64
        }));
    }

    let tmp_dir = paths.job_tmp_dir(&format!("test-restore-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir)?;
    let mut table_count = 0usize;
    let mut file_count = 0usize;
    let mut sample_files: Vec<Value> = Vec::new();
    let mut sample_tables: Vec<Value> = Vec::new();
    let mut db_checked = false;
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let temp_db = format!("snekbox_test_{}", Utc::now().timestamp_millis() % 1_000_000);

    let extract_res = (|| -> Result<()> {
        on_progress(json!({ "stage": "extract", "label": "Đang giải nén thử…", "percent": 40 }));
        let mut archive = ZipArchive::new(File::open(&zip_path)?)
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        for i in 0..archive.len() {
            let mut item = archive
                .by_index(i)
                .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
            let Some(rel) = item.enclosed_name() else {
                return Err(SnekBoxError::Security("Phát hiện đường dẫn nguy hiểm trong ZIP.".into()));
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let out = tmp_dir.join(&rel);
            if item.is_dir() {
                fs::create_dir_all(&out)?;
            } else {
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p)?;
                }
                let mut f = File::create(&out)?;
                std::io::copy(&mut item, &mut f)?;
                if rel_str.starts_with("source/") {
                    file_count += 1;
                    if sample_files.len() < 5 {
                        let size = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
                        let hash = sha256_file(&out).unwrap_or_default();
                        let prefix = if hash.len() >= 12 { &hash[..12] } else { &hash };
                        sample_files.push(json!({
                            "path": rel_str.strip_prefix("source/").unwrap_or(&rel_str),
                            "size": size,
                            "sha256Prefix": prefix
                        }));
                    }
                }
            }
        }

        let manifest: Value = fs::read_to_string(tmp_dir.join("backup-manifest.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let db_file_name = manifest
            .get("dbFile")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("database.sql");
        let sql_path = tmp_dir.join(db_file_name);
        if sql_path.exists() {
            if let Some(client) = db_client {
                on_progress(json!({ "stage": "database", "label": "Đang import thử SQL…", "percent": 75 }));
                let clean_sql = tmp_dir.join("database-clean.sql");
                sanitize_sql_for_temp_restore(&sql_path, &clean_sql)?;
                client.create(&temp_db)?;
                let import_res = client.restore(&temp_db, &clean_sql, |_, _| {});
                if import_res.is_ok() {
                    db_checked = true;
                    let tables = client.tables(&temp_db).unwrap_or_default();
                    table_count = tables.len();
                    for tbl in tables.iter().take(5) {
                        let row_count = client
                            .execute_query(&temp_db, &format!("SELECT COUNT(*) FROM `{}`", tbl), false, 1)
                            .ok()
                            .and_then(|q| q.rows.first().and_then(|r| r.first()).and_then(|v| v.parse::<u64>().ok()))
                            .unwrap_or(0);
                        sample_tables.push(json!({ "table": tbl, "rowCount": row_count }));
                    }
                }
                let _ = client.drop(&temp_db, &temp_db);
                import_res?;
            } else if require_db {
                errors.push("Cần khởi động máy chủ database để kiểm thử phục hồi SQL.".into());
            } else {
                warnings.push("Bỏ qua kiểm thử SQL vì máy chủ database chưa chạy.".into());
            }
        }
        Ok(())
    })();

    if let Err(err) = extract_res {
        errors.push(err.to_string());
    }
    let _ = fs::remove_dir_all(&tmp_dir);
    let cleaned_up = !tmp_dir.exists();
    on_progress(json!({ "stage": "done", "label": "Hoàn tất kiểm thử phục hồi.", "percent": 100 }));
    Ok(json!({
        "ok": errors.is_empty(),
        "project": entry.project,
        "sha256Ok": true,
        "fileCount": file_count,
        "sampleFiles": sample_files,
        "dbChecked": db_checked,
        "tableCount": table_count,
        "sampleTables": sample_tables,
        "cleanedUp": cleaned_up,
        "errors": errors,
        "warnings": warnings,
        "durationMs": started.elapsed().as_millis() as u64
    }))
}

struct RestorePlan {
    report: Value,
    archive: ZipArchive<File>,
    source_files: Vec<(usize, PathBuf, u64)>,
    sql_index: Option<usize>,
    directory: PathBuf,
    project: String,
    database: Option<String>,
    database_exists: bool,
    is_new: bool,
}

fn restore_plan(
    paths: &WorkspacePaths,
    settings: &Settings,
    backup_id: &str,
    target_mode: &str,
    target_name: &str,
    db_client: Option<&DatabaseClient>,
) -> Result<RestorePlan> {
    let entry = list_backups(paths).into_iter().find(|entry| entry.id == backup_id)
        .ok_or_else(|| SnekBoxError::NotFound("Không tìm thấy bản sao lưu.".into()))?;
    let path = paths.backup_projects_dir().join(&entry.file);
    let verify = verify_zip_path(&path, &entry.sha256);
    if verify["ok"] != true {
        return Err(SnekBoxError::Storage(verify["reason"].as_str().unwrap_or("Backup hỏng.").into()));
    }
    let is_new = match target_mode {
        "original" => false,
        "new" | "clone" => true,
        _ => return Err(SnekBoxError::Validation("Chế độ phục hồi không hợp lệ.".into())),
    };
    let project = if is_new { normalize_site_name(target_name) } else { normalize_site_name(&entry.project) };
    if project.is_empty() {
        return Err(SnekBoxError::Validation("Tên dự án không hợp lệ.".into()));
    }
    let mut archive = ZipArchive::new(File::open(path)?).map_err(|error| SnekBoxError::Storage(error.to_string()))?;
    let manifest = match archive.by_name("backup-manifest.json") {
        Ok(file) => serde_json::from_reader::<_, Value>(file.take(1024 * 1024))?,
        Err(zip::result::ZipError::FileNotFound) => Value::Null,
        Err(error) => return Err(SnekBoxError::Storage(error.to_string())),
    };
    let source_directory = manifest["projectDir"].as_str().filter(|path| !path.is_empty()).map(PathBuf::from);
    let sites = load_sites(paths, settings)?;
    let site = sites.iter().find(|site| site.name == project);
    let directory = if is_new {
        let directory = paths.www.join(&project);
        if site.is_some() || directory.try_exists()? {
            return Err(SnekBoxError::Conflict("Dự án hoặc thư mục đích đã tồn tại.".into()));
        }
        directory
    } else {
        site.map(|site| PathBuf::from(&site.directory))
            .or_else(|| source_directory.clone())
            .unwrap_or_else(|| paths.www.join(&project))
    };
    if !directory.is_absolute() {
        return Err(SnekBoxError::Validation("Cần thư mục đích tuyệt đối.".into()));
    }
    let sql_file = [&manifest["dbFile"], &json!(entry.db_file)].into_iter()
        .find_map(|field| field.as_str().filter(|name| !name.is_empty())).unwrap_or("database.sql").to_string();
    let mut source_files = Vec::new();
    let mut sql_index = None;
    let mut zip_paths = BTreeSet::new();
    let mut new_files = 0usize;
    let mut replaced_bytes = 0u64;
    let mut source_bytes = 0u64;
    let mut sql_bytes = 0u64;
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(|error| SnekBoxError::Storage(error.to_string()))?;
        let relative = file.enclosed_name().filter(|path| path.components().all(|part| matches!(part, std::path::Component::Normal(_))))
            .ok_or_else(|| SnekBoxError::Security("Đường dẫn ZIP không hợp lệ.".into()))?;
        if file.is_dir() {
            continue;
        }
        if !zip_paths.insert(relative.to_string_lossy().to_lowercase().replace('\\', "/")) {
            return Err(SnekBoxError::Conflict("ZIP chứa đường dẫn tệp trùng nhau.".into()));
        }
        if relative == Path::new(&sql_file) {
            sql_index = Some(index);
            sql_bytes = file.size();
        } else if let Ok(relative) = relative.strip_prefix("source") {
            let target = directory.join(relative);
            check_restore_path(&target)?;
            match fs::symlink_metadata(&target) {
                Ok(info) if info.is_file() => replaced_bytes = replaced_bytes.saturating_add(info.len()),
                Ok(_) => return Err(SnekBoxError::Conflict(format!("Đích không phải tệp: {}", target.display()))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => new_files += 1,
                Err(error) => return Err(error.into()),
            }
            source_bytes = source_bytes.saturating_add(file.size());
            source_files.push((index, relative.to_path_buf(), file.size()));
        }
    }
    if sql_index.is_none() && (!entry.database.is_empty() || !entry.db_name.is_empty() || entry.backup_type == "database") {
        return Err(SnekBoxError::Storage("Gói sao lưu thiếu tệp SQL.".into()));
    }
    if source_files.is_empty() && sql_index.is_none() {
        return Err(SnekBoxError::Storage("Gói sao lưu không có mã nguồn hoặc SQL.".into()));
    }
    let (database, database_exists, endpoint) = if sql_index.is_some() {
        if sql_bytes == 0 {
            return Err(SnekBoxError::Storage("Tệp SQL trong gói sao lưu rỗng.".into()));
        }
        let name = if is_new { format!("{}_restored", project.replace('-', "_")) } else {
            [site.map(|site| site.db_name.as_str()).unwrap_or(""), &entry.database, &entry.db_name]
                .into_iter().find(|name| !name.is_empty()).unwrap_or("")
                .to_string()
        };
        let name = validate_db_name(&name)?;
        let client = db_client.ok_or_else(|| SnekBoxError::Service("Hãy khởi động database trước khi phục hồi gói có SQL.".into()))?;
        let exists = client.exists(&name)?;
        if is_new && exists {
            return Err(SnekBoxError::Conflict(format!("Database {name} đã tồn tại. Hãy chọn tên dự án khác.")));
        }
        (Some(name), exists, Some(client.endpoint()))
    } else {
        (None, false, None)
    };
    let report = json!({
        "id": entry.id, "archiveHash": entry.sha256, "project": project, "targetMode": target_mode,
        "directory": directory, "originalDirectory": source_directory,
        "sourceFiles": source_files.len(), "newFiles": new_files, "replacedFiles": source_files.len() - new_files,
        "sourceBytes": source_bytes, "replacedBytes": replaced_bytes, "sqlBytes": sql_bytes,
        "database": database, "databaseExists": database_exists, "endpoint": endpoint,
        "junctions": manifest["junctions"], "registerSite": is_new && !source_files.is_empty()
    });
    Ok(RestorePlan { report, archive, source_files, sql_index, directory, project, database, database_exists, is_new })
}

fn check_restore_path(path: &Path) -> Result<()> {
    for ancestor in path.ancestors().filter(|part| !part.as_os_str().is_empty()) {
        match fs::symlink_metadata(ancestor) {
            Ok(info) => {
                let mut linked = info.file_type().is_symlink();
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::fs::MetadataExt;
                    linked |= info.file_attributes() & 0x400 != 0;
                }
                if linked {
                    return Err(SnekBoxError::Conflict(format!("Đích đi qua liên kết thư mục: {}", ancestor.display())));
                }
                if ancestor != path && !info.is_dir() {
                    return Err(SnekBoxError::Conflict(format!("Đường dẫn cha không phải thư mục: {}", ancestor.display())));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub fn preview_restore_backup(
    paths: &WorkspacePaths, settings: &Settings, id: &str, mode: &str, name: &str, client: Option<&DatabaseClient>,
) -> Result<Value> {
    Ok(restore_plan(paths, settings, id, mode, name, client)?.report)
}

pub fn restore_backup(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    backup_id: &str,
    target_mode: &str,
    target_name: &str,
    _backup_before_overwrite: bool,
    db_client: Option<&DatabaseClient>,
) -> Result<Value> {
    restore_backup_checked(paths, settings, services, backup_id, target_mode, target_name, db_client, None)
}

pub fn restore_backup_checked(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    backup_id: &str,
    target_mode: &str,
    target_name: &str,
    db_client: Option<&DatabaseClient>,
    expected: Option<&Value>,
) -> Result<Value> {
    static RESTORE_LOCK: Mutex<()> = Mutex::new(());
    let _restore = RESTORE_LOCK.try_lock().map_err(|_| SnekBoxError::Conflict("Đang có lần phục hồi khác.".into()))?;
    let mut plan = restore_plan(paths, settings, backup_id, target_mode, target_name, db_client)?;
    if expected.is_some_and(|preview| preview != &plan.report) {
        return Err(SnekBoxError::Conflict("Phạm vi phục hồi đã đổi. Hãy xem trước lại.".into()));
    }
    let database = plan.database.as_deref();
    let _write = database.zip(db_client).map(|(name, client)| client.begin_write(name)).transpose()?;
    if !plan.source_files.is_empty() {
        let parent = plan.directory.ancestors().find(|path| path.is_dir())
            .ok_or_else(|| SnekBoxError::Storage("Không tìm thấy ổ đĩa đích.".into()))?;
        check_free_disk(parent, plan.report["sourceBytes"].as_u64().unwrap_or_default())?;
        tempfile::NamedTempFile::new_in(parent)?;
    }
    let recovery = paths.backups.join("restores").join(Uuid::new_v4().simple().to_string());
    check_free_disk(&paths.backups, plan.report["replacedBytes"].as_u64().unwrap_or_default())?;
    let staging_root = paths.job_tmp_dir("restore");
    fs::create_dir_all(&staging_root)?;
    let bytes = plan.report["sourceBytes"].as_u64().unwrap_or_default().saturating_add(plan.report["sqlBytes"].as_u64().unwrap_or_default().saturating_mul(2));
    check_free_disk(&staging_root, bytes)?;
    let staging = tempfile::tempdir_in(staging_root)?;
    let source = staging.path().join("source");
    let mut result = json!({
        "ok": false, "status": "preparing", "project": plan.project, "directory": plan.directory,
        "database": database, "recoveryDirectory": recovery, "safetyBackup": null,
        "steps": {
            "extract": "pending",
            "source": if plan.source_files.is_empty() { "skipped" } else { "pending" },
            "database": if database.is_some() { "pending" } else { "skipped" },
            "site": if plan.report["registerSite"] == true { "pending" } else { "skipped" },
        },
        "junctionsSkipped": plan.report["junctions"]
    });
    let mut phase = "extract";
    let mut started_write = false;
    let run = (|| -> Result<()> {
        let extract = |archive: &mut ZipArchive<File>, index, path: &Path| -> Result<()> {
            let mut file = archive.by_index(index).map_err(|error| SnekBoxError::Storage(error.to_string()))?;
            fs::create_dir_all(path.parent().unwrap())?;
            std::io::copy(&mut file, &mut File::create(path)?)?;
            Ok(())
        };
        for (index, relative, _) in &plan.source_files {
            extract(&mut plan.archive, *index, &source.join(relative))?;
        }
        if let Some(name) = database.filter(|_| !plan.source_files.is_empty()) {
            let env_file = source.join(".env");
            if env_file.try_exists()? {
                let template = fs::read_to_string(&env_file)?;
                let mut vars = HashMap::from([
                    ("DB_DATABASE".to_string(), name.to_string()),
                    ("DB_HOST".to_string(), "127.0.0.1".to_string()),
                    ("DB_PORT".to_string(), settings.mysql_port.to_string()),
                ]);
                if plan.is_new {
                    vars.insert("DB_USERNAME".into(), "root".into());
                    vars.insert("DB_PASSWORD".into(), String::new());
                }
                write_text_atomic(&env_file, &render_env(&template, &vars), false)?;
            }
        }
        let clean_sql = staging.path().join("restore.sql");
        if let Some(index) = plan.sql_index {
            let raw_sql = staging.path().join("database.sql");
            extract(&mut plan.archive, index, &raw_sql)?;
            sanitize_sql_for_temp_restore(&raw_sql, &clean_sql)?;
            if fs::metadata(&clean_sql)?.len() == 0 {
                return Err(SnekBoxError::Validation("Tệp SQL không có nội dung để phục hồi.".into()));
            }
        }
        result["steps"]["extract"] = json!("done");
        phase = "backup";
        let mut created = Vec::new();
        let mut replaced = Vec::new();
        let mut checked_parents = BTreeSet::new();
        for (_, relative, _) in &plan.source_files {
            let target = plan.directory.join(relative);
            check_restore_path(&target)?;
            if target.try_exists()? {
                fs::OpenOptions::new().write(true).open(&target)?;
                let saved = recovery.join("source").join(relative);
                fs::create_dir_all(saved.parent().unwrap())?;
                fs::copy(target, saved)?;
                replaced.push(relative);
            } else {
                if let Some(parent) = target.ancestors().skip(1).find(|path| path.is_dir()) {
                    if checked_parents.insert(parent.to_path_buf()) {
                        tempfile::NamedTempFile::new_in(parent)?;
                    }
                }
                created.push(relative);
            }
        }
        if let Some((name, client)) = database.zip(db_client) {
            if client.exists(name)? != plan.database_exists {
                return Err(SnekBoxError::Conflict("Trạng thái database đã thay đổi. Hãy xem trước lại.".into()));
            }
            if plan.database_exists {
                result["safetyBackup"] = json!(client.safety_backup(name, &recovery)?);
            }
        }
        let manifest_path = recovery.join("restore.json");
        let mut recovery_notes = json!({
            "target": plan.report, "replacedFiles": replaced, "newFiles": created, "result": result
        });
        write_json_atomic(&manifest_path, &recovery_notes, false)?;

        if let Some((name, client)) = database.zip(db_client) {
            phase = "database";
            started_write = true;
            if !plan.database_exists {
                client.create(name)?;
            }
            client.restore(name, &clean_sql, |_, _| {})?;
            result["steps"]["database"] = json!("done");
            recovery_notes["result"] = result.clone();
            write_json_atomic(&manifest_path, &recovery_notes, false)?;
        }
        if !plan.source_files.is_empty() {
            phase = "source";
            started_write = true;
            if plan.is_new {
                fs::create_dir(&plan.directory)?;
            }
            for (_, relative, _) in &plan.source_files {
                let target = plan.directory.join(relative);
                check_restore_path(&target)?;
                fs::create_dir_all(target.parent().unwrap())?;
                fs::copy(source.join(relative), target)?;
            }
            result["steps"]["source"] = json!("done");
        }
        if plan.is_new && !plan.source_files.is_empty() {
            phase = "site";
            let mut patch = json!({ "name": plan.project, "enabled": false, "path": plan.directory });
            if let Some(name) = database {
                patch["dbName"] = json!(name);
            }
            set_site(paths, settings, services, &patch)?;
            result["steps"]["site"] = json!("done");
        }
        phase = "report";
        result["ok"] = json!(true);
        result["status"] = json!("success");
        recovery_notes["result"] = result.clone();
        write_json_atomic(&manifest_path, &recovery_notes, false)?;
        Ok(())
    })();
    if let Err(error) = run {
        if !started_write {
            return Err(error);
        }
        result["ok"] = json!(false);
        result["status"] = json!("partial");
        result["failedStage"] = json!(phase);
        result["steps"][phase] = json!("failed");
        result["error"] = json!(error.to_string());
        if let Ok(mut notes) = fs::read(recovery.join("restore.json")).and_then(|data| serde_json::from_slice::<Value>(&data).map_err(std::io::Error::other)) {
            notes["result"] = result.clone();
            let _ = write_json_atomic(&recovery.join("restore.json"), &notes, false);
        }
    }
    Ok(result)
}

pub fn delete_backup(paths: &WorkspacePaths, id: &str) -> Result<Vec<BackupEntry>> {
    let _registry_write = BACKUP_REGISTRY_WRITE.lock().unwrap();
    let list = list_backups(paths);
    let mut remaining = Vec::new();
    for item in list {
        if item.id == id {
            let _ = fs::remove_file(paths.backup_projects_dir().join(&item.file));
        } else {
            remaining.push(item);
        }
    }
    save_registry(paths, &remaining)?;
    Ok(remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_database_directives_from_sql_lines() {
        assert!(strip_database_directives("CREATE DATABASE `shop`;").is_none());
        assert!(strip_database_directives("DROP DATABASE IF EXISTS shop;").is_none());
        assert!(strip_database_directives("USE `shop`;").is_none());
        assert_eq!(
            strip_database_directives("SELECT 1;").as_deref(),
            Some("SELECT 1;")
        );
    }

    #[test]
    fn restore_requires_database_before_changing_source_files() {
        let temp = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::init_v2_workspace(temp.path().join("ws"), temp.path().join("bundled")).unwrap();
        let directory = paths.www.join("store");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("index.php"), "current").unwrap();
        let site = SiteRecord { name: "store".into(), directory: directory.display().to_string(), ..Default::default() };
        let mut entry = create_backup(&paths, &site, None, "source", "", 5, None, |_| {}).unwrap();
        let archive = paths.backup_projects_dir().join(&entry.file);
        let mut zip = ZipWriter::new(File::create(&archive).unwrap());
        zip.start_file("source/index.php", SimpleFileOptions::default()).unwrap();
        zip.write_all(b"from backup").unwrap();
        zip.start_file("database.sql", SimpleFileOptions::default()).unwrap();
        zip.write_all(b"SELECT 1;").unwrap();
        zip.finish().unwrap();
        entry.database = "store_db".into();
        entry.sha256 = sha256_file(&archive).unwrap();
        save_registry(&paths, &[entry.clone()]).unwrap();
        let result = restore_backup(&paths, &Settings::default(), &HashMap::new(), &entry.id, "original", "", true, None);
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(directory.join("index.php")).unwrap(), "current");
        assert!(!paths.backups.join("restores").exists());
    }

    #[test]
    fn original_restore_keeps_other_files_and_saves_previous_content() {
        let temp = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::init_v2_workspace(temp.path().join("ws"), temp.path().join("bundled")).unwrap();
        let directory = paths.www.join("store");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("index.php"), "from backup").unwrap();
        fs::write(directory.join("new.php"), "from backup").unwrap();
        let site = SiteRecord { name: "store".into(), directory: directory.display().to_string(), ..Default::default() };
        let entry = create_backup(&paths, &site, None, "source", "", 5, None, |_| {}).unwrap();
        fs::write(directory.join("index.php"), "current").unwrap();
        fs::remove_file(directory.join("new.php")).unwrap();
        fs::write(directory.join("keep.txt"), "keep").unwrap();
        let settings = Settings::default();
        let plan = preview_restore_backup(&paths, &settings, &entry.id, "original", "", None).unwrap();
        assert_eq!(plan["replacedFiles"], 1);
        assert_eq!(plan["newFiles"], 1);
        let result = restore_backup_checked(&paths, &settings, &HashMap::new(), &entry.id, "original", "", None, Some(&plan)).unwrap();
        assert_eq!(result["status"], "success");
        let recovery = PathBuf::from(result["recoveryDirectory"].as_str().unwrap());
        assert_eq!(fs::read_to_string(recovery.join("source/index.php")).unwrap(), "current");
        assert_eq!(fs::read_to_string(directory.join("new.php")).unwrap(), "from backup");
        assert_eq!(fs::read_to_string(directory.join("keep.txt")).unwrap(), "keep");
    }

    #[test]
    fn creates_and_verifies_source_backup_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("b")).unwrap();
        let proj = ws.www.join("shop");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("index.php"), "<?php echo 1;").unwrap();
        let site = SiteRecord {
            name: "shop".into(),
            host: "shop.test".into(),
            directory: proj.display().to_string(),
            docroot: proj.display().to_string(),
            ..SiteRecord::default()
        };
        let entry = create_backup(&ws, &site, None, "source", "test", 5, None, |_| {}).unwrap();
        let verify = verify_backup(&ws, &entry.id).unwrap();
        assert_eq!(verify["ok"], true);
        let remaining = delete_backup(&ws, &entry.id).unwrap();
        assert!(remaining.is_empty());
    }
}
