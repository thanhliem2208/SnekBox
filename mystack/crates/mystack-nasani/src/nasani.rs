use chrono::Utc;
use mystack_core::{sanitize_secret_text, MyStackError, Result, SiteRecord};
use mystack_database::{backup_filename, escape_sql_string, DatabaseClient};
use mystack_storage::{is_nasani_project, write_json_atomic, write_text_atomic};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use uuid::Uuid;

pub fn repair_namespace_string(raw: &str) -> String {
    static COLLAPSED_RE: OnceLock<Regex> = OnceLock::new();
    let re = COLLAPSED_RE
        .get_or_init(|| Regex::new(r"^NASANICORE(Models|Controllers)(Web|Admin)?([A-Z].*)$").unwrap());
    let trimmed = raw.trim();
    if trimmed.starts_with(r"\NASANICORE\") {
        return trimmed.to_string();
    }
    if trimmed.starts_with(r"NASANICORE\") {
        return format!(r"\{}", trimmed);
    }
    if let Some(caps) = re.captures(trimmed) {
        if let Some(sub) = caps.get(2) {
            format!(r"\NASANICORE\{}\{}\{}", &caps[1], sub.as_str(), &caps[3])
        } else {
            format!(r"\NASANICORE\{}\{}", &caps[1], &caps[3])
        }
    } else {
        trimmed.to_string()
    }
}

pub fn parse_photo_kinds(directory: &Path) -> HashMap<String, String> {
    let mut kinds = HashMap::new();
    let cfg = directory.join("config").join("type-photo.php");
    if !cfg.exists() {
        return kinds;
    }
    let Ok(raw) = fs::read_to_string(&cfg) else {
        return kinds;
    };
    static ENTRY_RE: OnceLock<Regex> = OnceLock::new();
    static KIND_RE: OnceLock<Regex> = OnceLock::new();
    let entry_re = ENTRY_RE
        .get_or_init(|| Regex::new(r"(?s)['\x22]([a-zA-Z0-9_-]+)['\x22]\s*=>\s*\[(.*?)\],").unwrap());
    let kind_re = KIND_RE
        .get_or_init(|| Regex::new(r"['\x22]kind['\x22]\s*=>\s*['\x22](album|static)['\x22]").unwrap());
    for caps in entry_re.captures_iter(&raw) {
        let key = caps[1].to_string();
        let body = &caps[2];
        if let Some(kc) = kind_re.captures(body) {
            kinds.insert(key, kc[1].to_string());
        }
    }
    kinds
}

pub fn inspect_project(directory: &Path) -> Result<Value> {
    if !directory.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let config_dir = directory.join("config");
    let type_configs = list_type_configs(directory).unwrap_or_default();
    let thumbs_dir = directory.join("thumbs");
    let has_env = directory.join(".env").exists();
    let mut active_langs = Vec::new();
    let app_php = config_dir.join("app.php");
    if app_php.exists() {
        if let Ok(txt) = fs::read_to_string(&app_php) {
            static LANG_BLOCK_RE: OnceLock<Regex> = OnceLock::new();
            static LANG_KEY_RE: OnceLock<Regex> = OnceLock::new();
            let block_re = LANG_BLOCK_RE
                .get_or_init(|| Regex::new(r"(?s)'langs'\s*=>\s*\[(.*?)\]").unwrap());
            let key_re = LANG_KEY_RE
                .get_or_init(|| Regex::new(r"'([a-z]{2,5})'\s*=>").unwrap());
            if let Some(c) = block_re.captures(&txt) {
                for km in key_re.captures_iter(&c[1]) {
                    active_langs.push(km[1].to_string());
                }
            }
        }
    }
    Ok(json!({
        "directory": directory.display().to_string(),
        "isNasani": is_nasani_project(directory),
        "hasEnv": has_env,
        "hasConfig": config_dir.exists(),
        "hasThumbs": thumbs_dir.exists(),
        "activeLangs": active_langs,
        "typeConfigs": type_configs,
        "photoKinds": parse_photo_kinds(directory)
    }))
}

pub fn clear_thumbs(directory: &Path, subfolder: &str) -> Result<Value> {
    let base = directory.join("thumbs");
    let target = if subfolder.trim().is_empty() {
        base.clone()
    } else {
        let clean = subfolder.trim().trim_matches(['/', '\\']);
        if clean.contains("..") {
            return Err(MyStackError::Security("Thư mục con không hợp lệ.".into()));
        }
        base.join(clean)
    };
    let mut removed = 0usize;
    if target.exists() && target.is_dir() {
        for entry in fs::read_dir(&target)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), ".htaccess" | ".gitkeep" | "index.html") {
                continue;
            }
            let p = entry.path();
            if p.is_dir() {
                if fs::remove_dir_all(&p).is_ok() {
                    removed += 1;
                }
            } else if fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(json!({ "target": target.display().to_string(), "removed": removed }))
}

pub fn switch_domain(directory: &Path, mode: &str, url: &str, site_path: &str) -> Result<Value> {
    let env_path = directory.join(".env");
    if !env_path.exists() {
        return Err(MyStackError::NotFound("Dự án chưa có file .env.".into()));
    }
    let raw = fs::read_to_string(&env_path)?;
    let mut out = Vec::new();
    let mut has_url = false;
    let mut has_path = false;
    for line in raw.lines() {
        if line.trim_start().starts_with("APP_URL=") {
            has_url = true;
            out.push(format!("APP_URL=\"{}\"", url.trim()));
        } else if line.trim_start().starts_with("SITE_PATH=") {
            has_path = true;
            out.push(format!("SITE_PATH={}", site_path.trim()));
        } else {
            out.push(line.to_string());
        }
    }
    if !has_url && !url.trim().is_empty() {
        out.push(format!("APP_URL=\"{}\"", url.trim()));
    }
    if !has_path && !site_path.trim().is_empty() {
        out.push(format!("SITE_PATH={}", site_path.trim()));
    }
    write_text_atomic(&env_path, &format!("{}\n", out.join("\n")), true)?;
    Ok(json!({ "mode": mode, "url": url.trim(), "sitePath": site_path.trim() }))
}

pub fn list_type_configs(directory: &Path) -> Result<Vec<String>> {
    let cfg_dir = directory.join("config");
    if !cfg_dir.exists() {
        return Ok(Vec::new());
    }
    let mut list: Vec<String> = fs::read_dir(&cfg_dir)?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("type-") && name.ends_with(".php") {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    list.sort();
    Ok(list)
}

pub fn read_type_config(directory: &Path, file: &str) -> Result<Value> {
    let clean = Path::new(file)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !clean.starts_with("type-") || !clean.ends_with(".php") {
        return Err(MyStackError::Security("Tên file config không hợp lệ.".into()));
    }
    let target = directory.join("config").join(&clean);
    if !target.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy file cấu hình.".into()));
    }
    Ok(json!({ "file": clean, "content": fs::read_to_string(&target)? }))
}

pub fn write_type_config(directory: &Path, file: &str, content: &str) -> Result<Value> {
    let clean = Path::new(file)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !clean.starts_with("type-") || !clean.ends_with(".php") {
        return Err(MyStackError::Security("Tên file config không hợp lệ.".into()));
    }
    let target = directory.join("config").join(&clean);
    write_text_atomic(&target, content, true)?;
    Ok(json!({ "file": clean, "bytes": content.len() }))
}

pub fn check_nasani_compatibility(site: &SiteRecord) -> Value {
    let dir = Path::new(&site.directory);
    let exists = dir.exists();
    let compatible = exists && (site.site_type == "nasani" || is_nasani_project(dir));
    let reason = if !exists {
        "Thiếu thư mục dự án"
    } else if !compatible {
        "Không phải dự án NASANICORE"
    } else {
        ""
    };
    json!({
        "name": site.name,
        "directory": site.directory,
        "database": site.db_name,
        "type": site.site_type,
        "compatible": compatible,
        "reason": reason
    })
}

fn collect_disk_uploads(upload_root: &Path) -> Vec<String> {
    if !upload_root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![upload_root.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else { continue };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                if let Ok(rel) = p.strip_prefix(upload_root) {
                    let s = rel.to_string_lossy().replace('\\', "/");
                    if !s.is_empty() && !s.ends_with(".htaccess") && !s.ends_with(".gitkeep") {
                        out.push(s);
                    }
                }
            }
        }
    }
    out
}

pub fn validate_project(
    directory: &Path,
    db_client: Option<&DatabaseClient>,
    db_name: &str,
    project_name: &str,
) -> Result<Value> {
    let scan_id = format!(
        "scan_{}_{}",
        Utc::now().format("%Y%m%d%H%M%S"),
        &Uuid::new_v4().simple().to_string()[..6]
    );
    let mut issues = Vec::new();
    let mut ok_count = 0usize;
    let mut db_complete = false;
    let mut lock_reasons: Vec<String> = Vec::new();
    let mut referenced_uploads: HashSet<String> = HashSet::new();
    let mut unused_uploads: Vec<String> = Vec::new();

    let cfg_photo = directory.join("config").join("type-photo.php");
    let photo_kinds = parse_photo_kinds(directory);
    if cfg_photo.exists() {
        ok_count += 1;
    } else {
        issues.push(json!({
            "id": "missing_type_photo",
            "severity": "warn",
            "category": "config",
            "message": "Thiếu config/type-photo.php"
        }));
    }

    if let (Some(client), false) = (db_client, db_name.trim().is_empty()) {
        db_complete = true;

        match client.execute_query(
            db_name,
            "SELECT id, com, act, model, controller FROM table_slug LIMIT 500",
            false,
            500,
        ) {
            Ok(res) => {
                if res.truncated {
                    db_complete = false;
                    lock_reasons.push("table_slug bị cắt bớt kết quả.".into());
                }
                for row in &res.rows {
                    let id = row.first().cloned().unwrap_or_default();
                    let act = row.get(2).cloned().unwrap_or_default();
                    let model = row.get(3).cloned().unwrap_or_default();
                    let controller = row.get(4).cloned().unwrap_or_default();
                    if act != "save" {
                        issues.push(json!({
                            "id": format!("slug_act_{}", id),
                            "severity": "error",
                            "category": "slug-act",
                            "table": "table_slug",
                            "column": "act",
                            "recordId": id,
                            "message": format!("table_slug #{} có act='{}' thay vì 'save'", id, act),
                            "before": act,
                            "after": "save"
                        }));
                    }
                    if model.contains("NASANICORE") && !model.contains('\\') {
                        issues.push(json!({
                            "id": format!("slug_ns_model_{}", id),
                            "severity": "error",
                            "category": "slug-ns",
                            "table": "table_slug",
                            "column": "model",
                            "recordId": id,
                            "message": format!("table_slug #{} mất dấu \\ trong model", id),
                            "before": model,
                            "after": repair_namespace_string(&model)
                        }));
                    }
                    if controller.contains("NASANICORE") && !controller.contains('\\') {
                        issues.push(json!({
                            "id": format!("slug_ns_ctrl_{}", id),
                            "severity": "error",
                            "category": "slug-ns",
                            "table": "table_slug",
                            "column": "controller",
                            "recordId": id,
                            "message": format!("table_slug #{} mất dấu \\ trong controller", id),
                            "before": controller,
                            "after": repair_namespace_string(&controller)
                        }));
                    }
                }
            }
            Err(e) => {
                db_complete = false;
                lock_reasons.push(format!("Không đọc được table_slug: {}", e));
            }
        }

        match client.execute_query(
            db_name,
            "SELECT id, act FROM table_seo LIMIT 500",
            false,
            500,
        ) {
            Ok(res) => {
                if res.truncated {
                    db_complete = false;
                    lock_reasons.push("table_seo bị cắt bớt kết quả.".into());
                }
                for row in &res.rows {
                    let id = row.first().cloned().unwrap_or_default();
                    let act = row.get(1).cloned().unwrap_or_default();
                    if act != "save" {
                        issues.push(json!({
                            "id": format!("seo_act_{}", id),
                            "severity": "error",
                            "category": "seo-act",
                            "table": "table_seo",
                            "column": "act",
                            "recordId": id,
                            "message": format!("table_seo #{} có act='{}' thay vì 'save'", id, act),
                            "before": act,
                            "after": "save"
                        }));
                    }
                }
            }
            Err(_) => {}
        }

        match client.execute_query(
            db_name,
            "SELECT id, type, com, photo FROM table_photo LIMIT 500",
            false,
            500,
        ) {
            Ok(res) => {
                if res.truncated {
                    db_complete = false;
                    lock_reasons.push("table_photo bị cắt bớt kết quả.".into());
                }
                for row in &res.rows {
                    let id = row.first().cloned().unwrap_or_default();
                    let ptype = row.get(1).cloned().unwrap_or_default();
                    let com = row.get(2).cloned().unwrap_or_default();
                    let photo = row.get(3).cloned().unwrap_or_default();
                    if let Some(kind) = photo_kinds.get(&ptype) {
                        let expected = if kind == "album" {
                            "photo-album"
                        } else {
                            "photo-static"
                        };
                        if com != expected {
                            issues.push(json!({
                                "id": format!("photo_com_{}", id),
                                "severity": "error",
                                "category": "photo-com",
                                "table": "table_photo",
                                "column": "com",
                                "recordId": id,
                                "message": format!("table_photo #{} ({}) có com='{}', cần '{}'", id, ptype, com, expected),
                                "before": com,
                                "after": expected
                            }));
                        }
                    }
                    if !photo.is_empty() {
                        let norm = photo.replace('\\', "/");
                        referenced_uploads.insert(norm.clone());
                        if !norm.contains('/') {
                            issues.push(json!({
                                "id": format!("photo_bare_{}", id),
                                "severity": "warn",
                                "category": "image-bare",
                                "table": "table_photo",
                                "recordId": id,
                                "message": format!("table_photo #{} lưu tên file trần '{}'", id, norm)
                            }));
                        }
                        if norm.to_ascii_lowercase().ends_with(".svg") {
                            issues.push(json!({
                                "id": format!("photo_svg_{}", id),
                                "severity": "warn",
                                "category": "image-svg",
                                "table": "table_photo",
                                "recordId": id,
                                "message": format!("table_photo #{} dùng file SVG '{}' (cần PNG/JPG)", id, norm)
                            }));
                        }
                    }
                }
            }
            Err(e) => {
                db_complete = false;
                lock_reasons.push(format!("Không đọc được table_photo: {}", e));
            }
        }

        for tbl in ["table_product", "table_news", "table_static"] {
            if let Ok(res) = client.execute_query(
                db_name,
                &format!("SELECT id, photo FROM {} WHERE photo IS NOT NULL AND photo <> '' LIMIT 500", tbl),
                false,
                500,
            ) {
                if res.truncated {
                    db_complete = false;
                    lock_reasons.push(format!("{} bị cắt bớt kết quả.", tbl));
                }
                for row in &res.rows {
                    if let Some(photo) = row.get(1) {
                        let norm = photo.replace('\\', "/");
                        if !norm.is_empty() {
                            referenced_uploads.insert(norm.clone());
                            if !norm.contains('/') {
                                let id = row.first().cloned().unwrap_or_default();
                                issues.push(json!({
                                    "id": format!("{}_bare_{}", tbl, id),
                                    "severity": "warn",
                                    "category": "image-bare",
                                    "table": tbl,
                                    "recordId": id,
                                    "message": format!("{} #{} lưu tên file trần '{}'", tbl, id, norm)
                                }));
                            }
                        }
                    }
                }
            }
        }

        let upload_root = directory.join("upload");
        for rel in &referenced_uploads {
            if !upload_root.join(rel).exists() {
                issues.push(json!({
                    "id": format!("img_missing_{}", rel.replace('/', "_")),
                    "severity": "warn",
                    "category": "image-missing",
                    "message": format!("Thiếu ảnh trên ổ đĩa: upload/{}", rel)
                }));
            }
        }
        if db_complete {
            for disk_rel in collect_disk_uploads(&upload_root) {
                if !referenced_uploads.contains(&disk_rel) {
                    unused_uploads.push(disk_rel);
                }
            }
        }
    } else {
        lock_reasons.push("Chưa kết nối DB: khóa dọn ảnh thừa để tránh xóa nhầm.".into());
    }

    let error_count = issues.iter().filter(|i| i["severity"] == "error").count();
    let warn_count = issues.iter().filter(|i| i["severity"] == "warn").count();
    let score = 100i32
        .saturating_sub((error_count as i32) * 10)
        .saturating_sub((warn_count as i32) * 3)
        .max(0);

    Ok(json!({
        "scanId": scan_id,
        "project": project_name,
        "directory": directory.display().to_string(),
        "database": db_name,
        "checkedAt": Utc::now().to_rfc3339(),
        "score": score,
        "summary": { "error": error_count, "warn": warn_count, "ok": ok_count },
        "dbCoverage": {
            "complete": db_complete,
            "cleanupUploadsLocked": !db_complete,
            "cleanupUploadsLockReason": lock_reasons.join(" ")
        },
        "cleanupUploadsLocked": !db_complete,
        "unusedUploads": unused_uploads,
        "issues": issues
    }))
}

pub fn save_validation_report(reports_dir: &Path, report: &Value) -> Result<()> {
    let scan_id = report
        .get("scanId")
        .and_then(|v| v.as_str())
        .unwrap_or("latest");
    fs::create_dir_all(reports_dir)?;
    write_json_atomic(&reports_dir.join(format!("{}.json", scan_id)), report, false)
}

pub fn list_validation_reports(reports_dir: &Path, project: &str, limit: usize) -> Vec<Value> {
    if !reports_dir.exists() {
        return Vec::new();
    }
    let mut items: Vec<Value> = fs::read_dir(reports_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            let val: Value = serde_json::from_str(&fs::read_to_string(p).ok()?).ok()?;
            if !project.is_empty() && val.get("project").and_then(|v| v.as_str()) != Some(project) {
                return None;
            }
            Some(val)
        })
        .collect();
    items.sort_by(|a, b| {
        b["checkedAt"]
            .as_str()
            .unwrap_or("")
            .cmp(a["checkedAt"].as_str().unwrap_or(""))
    });
    items.truncate(limit);
    items
}

pub fn load_validation_report(reports_dir: &Path, scan_id: &str) -> Result<Value> {
    if scan_id.contains("..") || scan_id.contains('/') || scan_id.contains('\\') {
        return Err(MyStackError::Security("scanId không hợp lệ.".into()));
    }
    let file = reports_dir.join(format!("{}.json", scan_id));
    if !file.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy báo cáo quét.".into()));
    }
    Ok(serde_json::from_str(&fs::read_to_string(file)?)?)
}

pub fn compare_validation_reports(base: &Value, target: &Value) -> Value {
    let base_issues = base
        .get("issues")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let target_issues = target
        .get("issues")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let db_ok = target
        .get("dbCoverage")
        .and_then(|c| c.get("complete"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let base_ids: Vec<String> = base_issues
        .iter()
        .filter_map(|i| i.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();
    let target_ids: Vec<String> = target_issues
        .iter()
        .filter_map(|i| i.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();
    let resolved: Vec<String> = if db_ok {
        base_ids
            .iter()
            .filter(|id| !target_ids.contains(*id))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let added: Vec<String> = target_ids
        .iter()
        .filter(|id| !base_ids.contains(*id))
        .cloned()
        .collect();
    json!({
        "baseScanId": base["scanId"],
        "targetScanId": target["scanId"],
        "scoreDelta": target["score"].as_i64().unwrap_or(0) - base["score"].as_i64().unwrap_or(0),
        "resolved": resolved,
        "added": added,
        "dbVerified": db_ok
    })
}

pub fn preview_nasani_fixes(report: &Value) -> Vec<Value> {
    report
        .get("issues")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|i| i.get("after").is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

pub fn preview_record_fixes(reports: &[Value]) -> Value {
    let mut records = Vec::new();
    for r in reports {
        for fix in preview_nasani_fixes(r) {
            records.push(fix);
        }
    }
    json!({ "count": records.len(), "records": records })
}

fn is_allowed_fix_column(table: &str, column: &str) -> bool {
    match table {
        "table_slug" => matches!(column, "act" | "model" | "controller"),
        "table_seo" => column == "act",
        "table_photo" => column == "com",
        _ => false,
    }
}

pub fn apply_nasani_fixes(
    directory: &Path,
    db_client: &DatabaseClient,
    db_name: &str,
    fix_ids: &[String],
    backups_dir: &Path,
) -> Result<Value> {
    let report = validate_project(directory, Some(db_client), db_name, "")?;
    let fixes: Vec<Value> = preview_nasani_fixes(&report)
        .into_iter()
        .filter(|f| {
            let id = f.get("id").and_then(|v| v.as_str()).unwrap_or("");
            fix_ids.is_empty() || fix_ids.iter().any(|x| x == id)
        })
        .collect();
    if fixes.is_empty() {
        return Ok(json!({ "database": db_name, "applied": [], "skipped": [], "backupFile": "" }));
    }

    let backup_name = format!("pre-fix-{}", backup_filename(db_name)?);
    let backup_path = backups_dir.join(&backup_name);
    let (saved_backup, _) = db_client.backup(db_name, &backup_path, |_| {})?;

    let mut applied = Vec::new();
    let mut skipped = Vec::new();
    for fix in fixes {
        let table = fix.get("table").and_then(|v| v.as_str()).unwrap_or("");
        let column = fix.get("column").and_then(|v| v.as_str()).unwrap_or("");
        let record_id = fix.get("recordId").and_then(|v| v.as_str()).unwrap_or("");
        let before = fix.get("before").and_then(|v| v.as_str()).unwrap_or("");
        let after = fix.get("after").and_then(|v| v.as_str()).unwrap_or("");
        if !is_allowed_fix_column(table, column) || record_id.parse::<u64>().is_err() {
            skipped.push(json!({ "id": fix["id"], "reason": "Không nằm trong danh sách cho phép." }));
            continue;
        }
        let check_sql = format!(
            "SELECT `{}` FROM `{}`.`{}` WHERE id = {} LIMIT 1",
            column, db_name, table, record_id
        );
        let current_val = db_client
            .execute_query(db_name, &check_sql, false, 1)
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
            .unwrap_or_default();
        if current_val != before {
            skipped.push(json!({ "id": fix["id"], "reason": "Bản ghi đã thay đổi sau khi xem trước." }));
            continue;
        }
        let update_sql = format!(
            "UPDATE `{}`.`{}` SET `{}` = '{}' WHERE id = {}",
            db_name,
            table,
            column,
            escape_sql_string(after),
            record_id
        );
        match db_client.execute_query(db_name, &update_sql, true, 1) {
            Ok(_) => applied.push(fix["id"].as_str().unwrap_or("").to_string()),
            Err(e) => skipped.push(json!({ "id": fix["id"], "reason": e.to_string() })),
        }
    }

    Ok(json!({
        "database": db_name,
        "applied": applied,
        "skipped": skipped,
        "backupFile": saved_backup.display().to_string()
    }))
}

pub fn apply_record_fixes(
    db_client: Option<&DatabaseClient>,
    selected_records: &[Value],
    backups_dir: &Path,
) -> Result<Value> {
    let Some(client) = db_client else {
        return Err(MyStackError::Service("Chưa kết nối database để áp dụng sửa bản ghi.".into()));
    };
    let mut applied = Vec::new();
    let mut skipped = Vec::new();
    let mut backups = Vec::new();
    let mut backed_up_dbs: HashSet<String> = HashSet::new();

    for rec in selected_records {
        let db_name = rec.get("database").and_then(|v| v.as_str()).unwrap_or("");
        let table = rec.get("table").and_then(|v| v.as_str()).unwrap_or("");
        let column = rec.get("column").and_then(|v| v.as_str()).unwrap_or("");
        let record_id = rec.get("recordId").and_then(|v| v.as_str()).unwrap_or("");
        let before = rec.get("before").and_then(|v| v.as_str()).unwrap_or("");
        let after = rec.get("after").and_then(|v| v.as_str()).unwrap_or("");
        if db_name.is_empty() || !is_allowed_fix_column(table, column) || record_id.parse::<u64>().is_err() {
            skipped.push(json!({ "record": rec, "reason": "Thiếu hoặc sai trường bắt buộc." }));
            continue;
        }
        if backed_up_dbs.insert(db_name.to_string()) {
            let bfile = backups_dir.join(format!("pre-recfix-{}", backup_filename(db_name)?));
            let (saved, _) = client.backup(db_name, &bfile, |_| {})?;
            backups.push(json!({ "database": db_name, "file": saved.display().to_string() }));
        }
        let check_sql = format!(
            "SELECT `{}` FROM `{}`.`{}` WHERE id = {} LIMIT 1",
            column, db_name, table, record_id
        );
        let current_val = client
            .execute_query(db_name, &check_sql, false, 1)
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
            .unwrap_or_default();
        if current_val != before {
            skipped.push(json!({ "id": rec["id"], "reason": "Dữ liệu đã thay đổi sau lần quét." }));
            continue;
        }
        let sql = format!(
            "UPDATE `{}`.`{}` SET `{}` = '{}' WHERE id = {}",
            db_name,
            table,
            column,
            escape_sql_string(after),
            record_id
        );
        match client.execute_query(db_name, &sql, true, 1) {
            Ok(_) => applied.push(rec.clone()),
            Err(e) => skipped.push(json!({ "id": rec["id"], "reason": e.to_string() })),
        }
    }

    Ok(json!({ "applied": applied, "skipped": skipped, "backups": backups }))
}

pub fn clean_unused_uploads(
    directory: &Path,
    files: &[String],
    locked: bool,
    lock_reason: &str,
) -> Result<Value> {
    if locked {
        return Err(MyStackError::Conflict(if lock_reason.is_empty() {
            "Đã khóa dọn ảnh thừa vì chưa đối chiếu đủ dữ liệu DB.".into()
        } else {
            lock_reason.to_string()
        }));
    }
    let upload_root = directory.join("upload");
    let mut removed = 0usize;
    for rel in files {
        if rel.contains("..") {
            continue;
        }
        let target = upload_root.join(rel.trim_start_matches(['/', '\\']));
        if target.exists() && target.is_file() && fs::remove_file(target).is_ok() {
            removed += 1;
        }
    }
    Ok(json!({ "removed": removed }))
}

pub fn format_validation_report(report: &Value, format: &str) -> String {
    let clean = sanitize_secret_text(&serde_json::to_string_pretty(report).unwrap_or_default());
    if format == "json" {
        clean
    } else {
        format!(
            "# Báo cáo NASANI · {}\n\n- Điểm: {}/100\n- Số lỗi: {}\n- Số cảnh báo: {}\n",
            report["project"].as_str().unwrap_or(""),
            report["score"].as_i64().unwrap_or(0),
            report["summary"]["error"].as_u64().unwrap_or(0),
            report["summary"]["warn"].as_u64().unwrap_or(0)
        )
    }
}

pub fn format_comparison_report(diff: &Value, format: &str) -> String {
    if format == "json" {
        sanitize_secret_text(&serde_json::to_string_pretty(diff).unwrap_or_default())
    } else {
        format!(
            "# So sánh quét NASANI\n\n- Chênh lệch điểm: {}\n- Đã khắc phục: {}\n- Mới phát sinh: {}\n",
            diff["scoreDelta"].as_i64().unwrap_or(0),
            diff["resolved"].as_array().map(|a| a.len()).unwrap_or(0),
            diff["added"].as_array().map(|a| a.len()).unwrap_or(0)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_collapsed_nasanicore_namespace() {
        assert_eq!(
            repair_namespace_string("NASANICOREModelsProductModel"),
            r"\NASANICORE\Models\ProductModel"
        );
        assert_eq!(
            repair_namespace_string("NASANICOREControllersWebProductController"),
            r"\NASANICORE\Controllers\Web\ProductController"
        );
    }

    #[test]
    fn parses_photo_kinds_from_config() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("config")).unwrap();
        fs::write(
            tmp.path().join("config/type-photo.php"),
            "<?php return ['logo' => ['kind' => 'static'], 'slider' => ['kind' => 'album']];",
        )
        .unwrap();
        let kinds = parse_photo_kinds(tmp.path());
        assert_eq!(kinds.get("logo").map(|s| s.as_str()), Some("static"));
        assert_eq!(kinds.get("slider").map(|s| s.as_str()), Some("album"));
    }

    #[test]
    fn locks_upload_cleanup_when_db_coverage_incomplete() {
        let tmp = tempfile::tempdir().unwrap();
        let res = clean_unused_uploads(tmp.path(), &["a.jpg".into()], true, "DB offline");
        assert!(res.is_err());
    }
}
