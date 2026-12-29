use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{normalize_site_name, SnekBoxError, Result, ServiceManifest, SiteRecord};
use snekbox_database::{backup_filename, DatabaseClient};
use snekbox_storage::{load_sites, set_site, write_json_atomic, WorkspacePaths};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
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

pub fn restore_backup(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    backup_id: &str,
    target_mode: &str,
    target_name: &str,
    backup_before_overwrite: bool,
    db_client: Option<&DatabaseClient>,
) -> Result<Value> {
    let entry = list_backups(paths)
        .into_iter()
        .find(|b| b.id == backup_id)
        .ok_or_else(|| SnekBoxError::NotFound("Không tìm thấy bản backup.".into()))?;
    let zip_path = paths.backup_projects_dir().join(&entry.file);
    let verify = verify_zip_path(&zip_path, &entry.sha256);
    if verify.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return Err(SnekBoxError::Storage(
            verify["reason"].as_str().unwrap_or("Backup hỏng.").into(),
        ));
    }

    let is_new = matches!(target_mode, "new" | "clone");
    let proj_name = if is_new {
        let cleaned = normalize_site_name(target_name);
        if cleaned.is_empty() {
            return Err(SnekBoxError::Validation("Tên dự án mới không hợp lệ.".into()));
        }
        cleaned
    } else {
        entry.project.clone()
    };

    let tmp_dir = paths.job_tmp_dir(&format!("restore-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&tmp_dir)?;

    let res = (|| -> Result<Value> {
        let mut archive = ZipArchive::new(File::open(&zip_path)?)
            .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
        for i in 0..archive.len() {
            let mut item = archive
                .by_index(i)
                .map_err(|e| SnekBoxError::Storage(e.to_string()))?;
            let Some(rel) = item.enclosed_name() else {
                return Err(SnekBoxError::Security("Đường dẫn ZIP không hợp lệ.".into()));
            };
            let out = tmp_dir.join(rel);
            if item.is_dir() {
                fs::create_dir_all(&out)?;
            } else {
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p)?;
                }
                let mut f = File::create(&out)?;
                std::io::copy(&mut item, &mut f)?;
            }
        }

        let manifest: Value = fs::read_to_string(tmp_dir.join("backup-manifest.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let dest_dir = if is_new {
            let p = paths.www.join(&proj_name);
            if p.exists() {
                return Err(SnekBoxError::Conflict("Thư mục dự án mới đã tồn tại.".into()));
            }
            p
        } else {
            load_sites(paths, settings)
                .ok()
                .and_then(|list| list.into_iter().find(|s| s.name == entry.project))
                .map(|s| PathBuf::from(s.directory))
                .or_else(|| {
                    manifest
                        .get("projectDir")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                })
                .unwrap_or_else(|| paths.www.join(&proj_name))
        };

        let src_dir = tmp_dir.join("source");
        if src_dir.exists() {
            fs::create_dir_all(&dest_dir)?;
            copy_dir_all(&src_dir, &dest_dir)?;
        }

        #[cfg(target_os = "windows")]
        if let Some(juncs) = manifest.get("junctions").and_then(|v| v.as_array()) {
            for j in juncs {
                let rel = j.get("rel").and_then(|v| v.as_str()).unwrap_or("");
                let target = j.get("target").and_then(|v| v.as_str()).unwrap_or("");
                if !rel.is_empty() && !target.is_empty() {
                    let link_path = dest_dir.join(rel);
                    let target_path = PathBuf::from(target);
                    if !link_path.exists() && target_path.exists() {
                        if let Some(parent) = link_path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        let _ = std::process::Command::new("cmd.exe")
                            .args([
                                "/C",
                                "mklink",
                                "/J",
                                &link_path.display().to_string(),
                                &target_path.display().to_string(),
                            ])
                            .output();
                    }
                }
            }
        }

        let db_file_name = manifest
            .get("dbFile")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("database.sql");
        let sql_path = tmp_dir.join(db_file_name);
        let mut db_target = String::new();
        let mut safety_backup = String::new();
        if sql_path.exists() && !entry.database.is_empty() {
            if let Some(client) = db_client {
                db_target = if is_new {
                    format!("{}_restored", proj_name.replace('-', "_"))
                } else {
                    entry.database.clone()
                };
                if !is_new && backup_before_overwrite && client.exists(&db_target).unwrap_or(false) {
                    if let Ok(fname) = backup_filename(&db_target) {
                        let safety_path = paths
                            .backup_database_dir()
                            .join(format!("pre-restore-{}", fname));
                        if let Ok((saved, _)) = client.backup(&db_target, &safety_path, |_| {}) {
                            safety_backup = saved.display().to_string();
                        }
                    }
                }
                if !client.exists(&db_target).unwrap_or(false) {
                    client.create(&db_target)?;
                }
                let import_sql = if is_new {
                    let clean_sql = tmp_dir.join("restore-clean.sql");
                    sanitize_sql_for_temp_restore(&sql_path, &clean_sql)?;
                    clean_sql
                } else {
                    sql_path.clone()
                };
                client.restore(&db_target, &import_sql, |_, _| {})?;
            }
        }

        if is_new {
            let mut patch = json!({ "name": proj_name, "enabled": false });
            if !db_target.is_empty() {
                patch["dbName"] = Value::String(db_target.clone());
            }
            let _ = set_site(paths, settings, services, &patch);
        }

        Ok(json!({
            "ok": true,
            "project": proj_name,
            "directory": dest_dir.display().to_string(),
            "database": db_target,
            "safetyBackup": safety_backup
        }))
    })();

    let _ = fs::remove_dir_all(&tmp_dir);
    res
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_all(&p, &target)?;
        } else {
            fs::copy(&p, &target)?;
        }
    }
    Ok(())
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
