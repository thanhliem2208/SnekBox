use chrono::{DateTime, Utc};
use snekbox_core::{sanitize_secret_text, SnekBoxError, Result, SiteRecord};
use snekbox_database::{backup_filename, escape_sql_string, validate_db_name, DatabaseClient};
use snekbox_storage::{is_nasani_project, safe_dir_size, write_json_atomic, write_text_atomic};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use uuid::Uuid;

const QUERY_LIMIT: usize = 50_000;
const MAX_REPORT_INDEX: usize = 300;
const ALL_DB_CODES: &[&str] = &[
    "slug-act",
    "slug-ns",
    "slug-dup",
    "seo-act",
    "seo-empty",
    "photo-com",
    "type-sync",
    "image-bare",
    "image-svg",
    "image-missing",
    "unused-uploads",
];

fn strip_php_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(ch) = chars.next() {
        if in_single {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if in_double {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                out.push(ch);
            }
            '"' => {
                in_double = true;
                out.push(ch);
            }
            '/' => {
                if chars.peek() == Some(&'/') {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                } else if chars.peek() == Some(&'*') {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\n' {
                            out.push('\n');
                        } else if c == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                    }
                } else {
                    out.push(ch);
                }
            }
            '#' => {
                while let Some(c) = chars.next() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

fn decode_db_cell(raw: &str) -> String {
    if raw == r"\N" {
        return String::new();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn extract_balanced_bracket(input: &str, open_idx: usize) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(open_idx) != Some(&b'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    for (offset, ch) in input[open_idx..].char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if in_single {
            if ch == '\\' {
                escape = true;
            } else if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if in_double {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        match ch {
            '\'' => in_single = true,
            '"' => in_double = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let body = input[open_idx + 1..open_idx + offset].to_string();
                    return Some((body, open_idx + offset + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_top_level_array_entries(body: &str) -> Vec<(String, String)> {
    static ENTRY_HEAD_RE: OnceLock<Regex> = OnceLock::new();
    let head_re = ENTRY_HEAD_RE
        .get_or_init(|| Regex::new(r#"['"]([a-zA-Z0-9_-]+)['"]\s*=>\s*\["#).unwrap());
    let mut entries = Vec::new();
    let mut cursor = 0usize;
    while cursor < body.len() {
        let Some(m) = head_re.find(&body[cursor..]) else {
            break;
        };
        let abs_start = cursor + m.start();
        let abs_end = cursor + m.end();
        let bracket_idx = abs_end - 1;
        let Some(caps) = head_re.captures(&body[abs_start..abs_end]) else {
            cursor = abs_end;
            continue;
        };
        let key = caps[1].to_string();
        if let Some((inner, next_pos)) = extract_balanced_bracket(body, bracket_idx) {
            entries.push((key, inner));
            cursor = next_pos;
        } else {
            cursor = abs_end;
        }
    }
    entries
}

fn first_php_array_body(cleaned: &str) -> Option<String> {
    let idx = cleaned.find('[')?;
    extract_balanced_bracket(cleaned, idx).map(|(body, _)| body)
}

fn parse_type_keys(directory: &Path, filenames: &[&str]) -> HashSet<String> {
    let mut keys = HashSet::new();
    for fname in filenames {
        let p = directory.join("config").join(fname);
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let cleaned = strip_php_comments(&raw);
        let Some(body) = first_php_array_body(&cleaned) else {
            continue;
        };
        for (k, _) in extract_top_level_array_entries(&body) {
            keys.insert(k);
        }
    }
    keys
}

pub fn repair_namespace_string(raw: &str) -> String {
    static COLLAPSED_RE: OnceLock<Regex> = OnceLock::new();
    let re = COLLAPSED_RE
        .get_or_init(|| Regex::new(r"^NASANICORE(Models|Controllers)([A-Z].*)$").unwrap());
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with(r"\NASANICORE\") {
        return trimmed.to_string();
    }
    if trimmed.starts_with(r"NASANICORE\") {
        return format!(r"\{}", trimmed);
    }
    if let Some(caps) = re.captures(trimmed) {
        let layer = &caps[1];
        let rest = &caps[2];
        if layer == "Controllers" {
            for sub in ["Web", "Admin"] {
                if let Some(tail) = rest.strip_prefix(sub) {
                    if tail.starts_with(|c: char| c.is_ascii_uppercase()) {
                        return format!(r"\NASANICORE\Controllers\{}\{}", sub, tail);
                    }
                }
            }
        }
        format!(r"\NASANICORE\{}\{}", layer, rest)
    } else if trimmed.starts_with("NASANICORE") {
        format!(r"\{}", trimmed)
    } else {
        trimmed.to_string()
    }
}

pub fn parse_photo_kinds(directory: &Path) -> HashMap<String, String> {
    static KIND_RE: OnceLock<Regex> = OnceLock::new();
    static STATIC_IMAGES_RE: OnceLock<Regex> = OnceLock::new();
    static STATIC_TITLE_RE: OnceLock<Regex> = OnceLock::new();
    let kind_re = KIND_RE
        .get_or_init(|| Regex::new(r#"['"]kind['"]\s*=>\s*['"](album|static)['"]"#).unwrap());
    let images_re = STATIC_IMAGES_RE
        .get_or_init(|| Regex::new(r#"['"]images_photo['"]\s*=>\s*true\b"#).unwrap());
    let title_re = STATIC_TITLE_RE
        .get_or_init(|| Regex::new(r#"['"]title_main['"]\s*=>"#).unwrap());

    let mut kinds = HashMap::new();
    for fname in ["type-photo.php", "type-photos.php"] {
        let cfg = directory.join("config").join(fname);
        if !cfg.exists() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&cfg) else {
            continue;
        };
        let cleaned = strip_php_comments(&raw);
        let Some(root_body) = first_php_array_body(&cleaned) else {
            continue;
        };
        let mut entries = extract_top_level_array_entries(&root_body);
        if entries.len() == 1 && entries[0].0 == "photo" && !kind_re.is_match(&entries[0].1) {
            entries = extract_top_level_array_entries(&entries[0].1);
        }
        for (key, body) in entries {
            if let Some(kc) = kind_re.captures(&body) {
                kinds.insert(key, kc[1].to_string());
            } else if images_re.is_match(&body) || title_re.is_match(&body) {
                kinds.insert(key, "static".to_string());
            }
        }
    }
    kinds
}

fn parse_active_langs(directory: &Path) -> Vec<String> {
    static LANG_HEAD_RE: OnceLock<Regex> = OnceLock::new();
    static LANG_KEY_RE: OnceLock<Regex> = OnceLock::new();
    let head_re = LANG_HEAD_RE
        .get_or_init(|| Regex::new(r#"['"]langs['"]\s*=>\s*\["#).unwrap());
    let key_re = LANG_KEY_RE
        .get_or_init(|| Regex::new(r#"['"]([a-z]{2,5})['"]\s*=>"#).unwrap());

    let app_php = directory.join("config").join("app.php");
    let Ok(txt) = fs::read_to_string(&app_php) else {
        return Vec::new();
    };
    let cleaned = strip_php_comments(&txt);
    let Some(m) = head_re.find(&cleaned) else {
        return Vec::new();
    };
    let Some((body, _)) = extract_balanced_bracket(&cleaned, m.end() - 1) else {
        return Vec::new();
    };
    let mut langs = Vec::new();
    let mut seen = HashSet::new();
    for km in key_re.captures_iter(&body) {
        let code = km[1].to_string();
        if seen.insert(code.clone()) {
            langs.push(code);
        }
    }
    langs
}

fn parse_safe_env_map(directory: &Path) -> Map<String, Value> {
    let mut map = Map::new();
    let env_path = directory.join(".env");
    let Ok(raw) = fs::read_to_string(&env_path) else {
        return map;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if !matches!(
            key,
            "APP_URL"
                | "SITE_PATH"
                | "APP_ENV"
                | "ENVIRONMENT"
                | "APP_NAME"
                | "APP_DEBUG"
                | "DB_DATABASE"
                | "DB_CONNECTION"
                | "DB_HOST"
                | "DB_PORT"
        ) {
            continue;
        }
        let mut val = v.trim();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = &val[1..val.len() - 1];
        }
        map.insert(key.to_string(), json!(val));
    }
    map
}

fn detect_core_version(directory: &Path) -> String {
    let composer = directory.join("composer.json");
    if let Ok(raw) = fs::read_to_string(&composer) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(v) = val.get("version").and_then(|x| x.as_str()) {
                return v.to_string();
            }
        }
    }
    let app_php = directory.join("config").join("app.php");
    if let Ok(raw) = fs::read_to_string(&app_php) {
        static VER_RE: OnceLock<Regex> = OnceLock::new();
        let re = VER_RE
            .get_or_init(|| Regex::new(r#"['"]version['"]\s*=>\s*['"]([^'"]+)['"]"#).unwrap());
        let cleaned = strip_php_comments(&raw);
        if let Some(caps) = re.captures(&cleaned) {
            return caps[1].to_string();
        }
    }
    String::new()
}

pub fn inspect_project(directory: &Path) -> Result<Value> {
    if !directory.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let config_dir = directory.join("config");
    let thumbs_dir = directory.join("thumbs");
    let caches_dir = directory.join("caches");
    let upload_dir = directory.join("upload");
    let type_configs = list_type_configs(directory).unwrap_or_default();
    let has_env = directory.join(".env").exists();
    let active_langs = parse_active_langs(directory);
    let safe_env = parse_safe_env_map(directory);
    let mut thumb_subfolders = Vec::new();
    if thumbs_dir.exists() && thumbs_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&thumbs_dir) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    thumb_subfolders.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
        }
        thumb_subfolders.sort();
    }
    Ok(json!({
        "directory": directory.display().to_string(),
        "isNasani": is_nasani_project(directory),
        "hasEnv": has_env,
        "hasConfig": config_dir.exists(),
        "hasThumbs": thumbs_dir.exists(),
        "hasUpload": upload_dir.exists(),
        "coreVersion": detect_core_version(directory),
        "activeLangs": active_langs,
        "env": safe_env,
        "sizes": {
            "thumbsBytes": if thumbs_dir.exists() { safe_dir_size(&thumbs_dir, 15_000) } else { 0 },
            "cachesBytes": if caches_dir.exists() { safe_dir_size(&caches_dir, 15_000) } else { 0 },
            "uploadBytes": if upload_dir.exists() { safe_dir_size(&upload_dir, 15_000) } else { 0 }
        },
        "thumbSubfolders": thumb_subfolders,
        "typeConfigs": type_configs,
        "photoKinds": parse_photo_kinds(directory)
    }))
}

pub fn clear_thumbs(directory: &Path, subfolder: &str) -> Result<Value> {
    if !directory.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let base = directory.join("thumbs");
    let clean = subfolder.trim().trim_matches(['/', '\\']).replace('\\', "/");
    let (target, rel_target) = if clean.is_empty() {
        (base.clone(), "thumbs".to_string())
    } else {
        if clean.contains("..") {
            return Err(SnekBoxError::Security("Thư mục con không hợp lệ.".into()));
        }
        (base.join(&clean), format!("thumbs/{}", clean))
    };
    let mut removed = 0usize;
    if target.exists() && target.is_dir() {
        let base_canon = fs::canonicalize(&base).unwrap_or_else(|_| base.clone());
        let target_canon = fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
        if !target_canon.starts_with(&base_canon) {
            return Err(SnekBoxError::Security("Đường dẫn thumbs vượt khỏi phạm vi dự án.".into()));
        }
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
    Ok(json!({
        "target": rel_target,
        "removed": removed,
        "removedFiles": removed
    }))
}

fn normalize_site_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let parts: Vec<&str> = replaced
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}/", parts.join("/"))
    }
}

pub fn switch_domain(directory: &Path, mode: &str, url: &str, site_path: &str) -> Result<Value> {
    if !directory.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let norm_mode = if mode.trim().eq_ignore_ascii_case("localhost") {
        "localhost"
    } else {
        "vhost"
    };
    let norm_path = normalize_site_path(site_path);
    let trimmed_url = url.trim().trim_end_matches('/');
    let final_url = if trimmed_url.is_empty() && norm_mode == "localhost" {
        format!("http://localhost{}", norm_path.trim_end_matches('/'))
    } else if norm_mode == "localhost" && norm_path != "/" {
        let suffix = norm_path.trim_end_matches('/');
        if trimmed_url.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()) {
            trimmed_url.to_string()
        } else {
            format!("{}{}", trimmed_url, suffix)
        }
    } else {
        trimmed_url.to_string()
    };

    let env_path = directory.join(".env");
    let existed = env_path.exists();
    if !existed {
        let mut lines = Vec::new();
        if !final_url.is_empty() {
            lines.push(format!("APP_URL=\"{}\"", final_url));
        }
        lines.push(format!("SITE_PATH={}", norm_path));
        write_text_atomic(&env_path, &format!("{}\n", lines.join("\n")), false)?;
        return Ok(json!({
            "mode": norm_mode,
            "url": final_url,
            "sitePath": norm_path,
            "created": true
        }));
    }

    let raw = fs::read_to_string(&env_path)?;
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = Vec::new();
    let mut has_url = false;
    let mut has_path = false;
    for line in raw.lines() {
        let t = line.trim_start();
        if t.starts_with("APP_URL=") {
            has_url = true;
            if !final_url.is_empty() {
                out.push(format!("APP_URL=\"{}\"", final_url));
            } else {
                out.push(line.to_string());
            }
        } else if t.starts_with("SITE_PATH=") {
            has_path = true;
            out.push(format!("SITE_PATH={}", norm_path));
        } else {
            out.push(line.to_string());
        }
    }
    if !has_url && !final_url.is_empty() {
        out.push(format!("APP_URL=\"{}\"", final_url));
    }
    if !has_path {
        out.push(format!("SITE_PATH={}", norm_path));
    }
    write_text_atomic(&env_path, &format!("{}{}", out.join(eol), eol), true)?;
    Ok(json!({
        "mode": norm_mode,
        "url": final_url,
        "sitePath": norm_path,
        "created": false
    }))
}

fn validate_type_config_name(file: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^type-[a-z0-9_-]+\.php$").unwrap());
    let clean = file.trim();
    if clean.contains('/') || clean.contains('\\') || clean.contains("..") || !re.is_match(clean) {
        return Err(SnekBoxError::Security("Tên file config không hợp lệ.".into()));
    }
    Ok(clean.to_string())
}

pub fn list_type_configs(directory: &Path) -> Result<Vec<Value>> {
    let cfg_dir = directory.join("config");
    if !cfg_dir.exists() {
        return Ok(Vec::new());
    }
    let mut list = Vec::new();
    for entry in fs::read_dir(&cfg_dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if validate_type_config_name(&name).is_err() {
            continue;
        }
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let meta = fs::metadata(&path).ok();
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_at = meta
            .and_then(|m| m.modified().ok())
            .map(|t| DateTime::<Utc>::from(t).to_rfc3339())
            .unwrap_or_default();
        list.push((
            name.clone(),
            json!({
                "name": name,
                "path": path.display().to_string(),
                "sizeBytes": size_bytes,
                "modifiedAt": modified_at
            }),
        ));
    }
    list.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(list.into_iter().map(|(_, v)| v).collect())
}

pub fn read_type_config(directory: &Path, file: &str) -> Result<Value> {
    let clean = validate_type_config_name(file)?;
    let target = directory.join("config").join(&clean);
    if !target.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy file cấu hình.".into()));
    }
    let has_backup = directory.join("config").join(format!("{}.bak", clean)).exists();
    Ok(json!({
        "name": clean,
        "file": clean,
        "path": target.display().to_string(),
        "content": fs::read_to_string(&target)?,
        "hasBackup": has_backup
    }))
}

pub fn write_type_config(directory: &Path, file: &str, content: &str) -> Result<Value> {
    let clean = validate_type_config_name(file)?;
    let target = directory.join("config").join(&clean);
    write_text_atomic(&target, content, true)?;
    Ok(json!({
        "name": clean,
        "file": clean,
        "path": target.display().to_string(),
        "bytes": content.len(),
        "savedAt": Utc::now().to_rfc3339()
    }))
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

fn collect_disk_uploads(upload_root: &Path) -> Vec<(String, u64)> {
    if !upload_root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = vec![upload_root.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                if name.eq_ignore_ascii_case("index.html") {
                    continue;
                }
                if let Ok(rel) = p.strip_prefix(upload_root) {
                    let s = rel.to_string_lossy().replace('\\', "/");
                    if !s.is_empty() {
                        let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        out.push((s, size));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn make_check(
    id: &str,
    title: &str,
    severity: &str,
    category: &str,
    detail: impl Into<String>,
    items: Vec<String>,
) -> Value {
    json!({
        "id": id,
        "title": title,
        "severity": severity,
        "category": category,
        "detail": detail.into(),
        "items": items
    })
}

#[allow(clippy::too_many_arguments)]
fn make_finding(
    key: String,
    code: &str,
    severity: &str,
    category: &str,
    title: &str,
    message: String,
    table: &str,
    column: &str,
    record_id: &str,
    path: &str,
    fix_spec: Option<Value>,
) -> Value {
    let fixable = fix_spec.is_some();
    let fix_id = fix_spec
        .as_ref()
        .and_then(|f| f.get("fixId"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    json!({
        "key": key,
        "code": code,
        "severity": severity,
        "category": category,
        "title": title,
        "message": message,
        "table": table,
        "column": column,
        "recordId": record_id,
        "path": path,
        "fixable": fixable,
        "fixId": fix_id,
        "fixSpec": fix_spec
    })
}

fn mark_query_incomplete(
    db_complete: &mut bool,
    reasons: &mut Vec<String>,
    failed_queries: &mut Vec<String>,
    unchecked_codes: &mut Vec<String>,
    label: &str,
    reason: String,
    codes: &[&str],
) {
    *db_complete = false;
    failed_queries.push(label.to_string());
    reasons.push(reason);
    for c in codes {
        unchecked_codes.push((*c).to_string());
    }
}

fn dedupe_strings(items: &mut Vec<String>) {
    let mut seen = HashSet::new();
    items.retain(|s| seen.insert(s.clone()));
}

fn normalize_media_ref(raw: &str) -> Option<String> {
    let norm = raw.trim().replace('\\', "/");
    if norm.is_empty() {
        return None;
    }
    let lower = norm.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") {
        return None;
    }
    Some(norm.trim_start_matches('/').to_string())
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
    let mut checks: Vec<Value> = Vec::new();
    let mut findings: Vec<Value> = Vec::new();
    let mut db_complete = false;
    let mut db_status = "unavailable".to_string();
    let mut reasons: Vec<String> = Vec::new();
    let mut failed_queries: Vec<String> = Vec::new();
    let mut truncated_queries: Vec<String> = Vec::new();
    let mut unchecked_codes: Vec<String> = Vec::new();
    let mut referenced_uploads: HashMap<String, (String, String)> = HashMap::new();
    let mut unused_uploads: Vec<Value> = Vec::new();

    let env_path = directory.join(".env");
    if env_path.exists() {
        let env_map = parse_safe_env_map(directory);
        let mut missing_keys = Vec::new();
        for k in ["APP_URL", "SITE_PATH", "DB_DATABASE"] {
            let empty = env_map
                .get(k)
                .and_then(|v| v.as_str())
                .map(|s| s.trim().is_empty())
                .unwrap_or(true);
            if empty {
                missing_keys.push(k.to_string());
            }
        }
        if missing_keys.is_empty() {
            checks.push(make_check(
                "env",
                "Cấu hình .env",
                "ok",
                "env",
                "Đã có file .env với APP_URL, SITE_PATH và DB_DATABASE.",
                vec![],
            ));
        } else {
            let detail = format!("File .env thiếu hoặc để trống: {}.", missing_keys.join(", "));
            checks.push(make_check("env", "Cấu hình .env", "warn", "env", detail.clone(), missing_keys.clone()));
            findings.push(make_finding(
                "env:missing_keys".into(),
                "env",
                "warn",
                "env",
                "Cấu hình .env thiếu trường",
                detail,
                "",
                "",
                "",
                ".env",
                None,
            ));
        }
    } else {
        checks.push(make_check(
            "env",
            "Cấu hình .env",
            "warn",
            "env",
            "Dự án chưa có file .env.",
            vec![".env".into()],
        ));
        findings.push(make_finding(
            "env:missing".into(),
            "env",
            "warn",
            "env",
            "Thiếu file .env",
            "Dự án chưa có file .env.".into(),
            "",
            "",
            "",
            ".env",
            None,
        ));
    }

    let cfg_photo_exists = directory.join("config").join("type-photo.php").exists()
        || directory.join("config").join("type-photos.php").exists();
    let photo_kinds = parse_photo_kinds(directory);
    if cfg_photo_exists {
        checks.push(make_check(
            "config-photo",
            "Cấu hình type-photo",
            "ok",
            "config",
            format!("Đã đọc {} loại photo từ config/type-photo(s).php.", photo_kinds.len()),
            vec![],
        ));
    } else {
        checks.push(make_check(
            "config-photo",
            "Cấu hình type-photo",
            "warn",
            "config",
            "Thiếu config/type-photo.php (hoặc type-photos.php).",
            vec![],
        ));
        findings.push(make_finding(
            "config:missing_type_photo".into(),
            "config-photo",
            "warn",
            "config",
            "Thiếu cấu hình type-photo",
            "Thiếu config/type-photo.php".into(),
            "",
            "",
            "",
            "config/type-photo.php",
            None,
        ));
    }

    let upload_root = directory.join("upload");
    if upload_root.exists() && upload_root.is_dir() {
        checks.push(make_check(
            "upload-dir",
            "Thư mục upload/",
            "ok",
            "uploads",
            "Thư mục upload/ tồn tại.",
            vec![],
        ));
    } else {
        checks.push(make_check(
            "upload-dir",
            "Thư mục upload/",
            "warn",
            "uploads",
            "Chưa có thư mục upload/ trong dự án.",
            vec![],
        ));
        findings.push(make_finding(
            "uploads:missing_dir".into(),
            "upload-dir",
            "warn",
            "uploads",
            "Thiếu thư mục upload/",
            "Chưa có thư mục upload/ trong dự án.".into(),
            "",
            "",
            "",
            "upload",
            None,
        ));
    }

    if let (Some(client), false) = (db_client, db_name.trim().is_empty()) {
        match client.tables(db_name) {
            Ok(table_list) => {
                let tables_set: HashSet<String> = table_list.into_iter().collect();
                db_complete = true;
                db_status = "complete".to_string();
                checks.push(make_check(
                    "db-conn",
                    "Kết nối database",
                    "ok",
                    "database",
                    format!("Đã kết nối {} ({} bảng).", db_name, tables_set.len()),
                    vec![],
                ));

                let mut slug_act_items = Vec::new();
                let mut slug_ns_items = Vec::new();
                let mut slug_dup_items = Vec::new();
                if tables_set.contains("table_slug") {
                    match client.execute_query(
                        db_name,
                        "SELECT id, com, type, slugvi, act, model, controller FROM table_slug",
                        false,
                        QUERY_LIMIT,
                    ) {
                        Ok(res) => {
                            if res.truncated {
                                db_complete = false;
                                truncated_queries.push("table_slug".into());
                                reasons.push("table_slug vượt giới hạn đọc 50.000 dòng.".into());
                                unchecked_codes.extend(["slug-act", "slug-ns", "slug-dup"].into_iter().map(String::from));
                            }
                            let mut seen_slugs: HashMap<String, String> = HashMap::new();
                            for row in &res.rows {
                                let id = decode_db_cell(row.first().map(|s| s.as_str()).unwrap_or(""));
                                let slugvi = decode_db_cell(row.get(3).map(|s| s.as_str()).unwrap_or(""));
                                let act = decode_db_cell(row.get(4).map(|s| s.as_str()).unwrap_or(""));
                                let model = decode_db_cell(row.get(5).map(|s| s.as_str()).unwrap_or(""));
                                let controller = decode_db_cell(row.get(6).map(|s| s.as_str()).unwrap_or(""));

                                if act != "save" {
                                    let msg = format!("table_slug #{} có act='{}' thay vì 'save'", id, act);
                                    slug_act_items.push(msg.clone());
                                    let fix_id = format!("slug_act_{}", id);
                                    findings.push(make_finding(
                                        format!("slug-act:table_slug:{}:act", id),
                                        "slug-act",
                                        "error",
                                        "slug",
                                        "table_slug.act khác 'save'",
                                        msg,
                                        "table_slug",
                                        "act",
                                        &id,
                                        "",
                                        Some(json!({
                                            "fixId": fix_id,
                                            "database": db_name,
                                            "table": "table_slug",
                                            "recordId": id,
                                            "column": "act",
                                            "before": act,
                                            "after": "save"
                                        })),
                                    ));
                                }

                                if model.contains("NASANICORE") {
                                    let repaired = repair_namespace_string(&model);
                                    if !model.contains('\\') || repaired != model {
                                        let msg = format!("table_slug #{} sai namespace model: '{}'", id, model);
                                        slug_ns_items.push(msg.clone());
                                        let fix_id = format!("slug_ns_model_{}", id);
                                        findings.push(make_finding(
                                            format!("slug-ns:table_slug:{}:model", id),
                                            "slug-ns",
                                            "error",
                                            "slug",
                                            "Namespace model bị lỗi",
                                            msg,
                                            "table_slug",
                                            "model",
                                            &id,
                                            "",
                                            Some(json!({
                                                "fixId": fix_id,
                                                "database": db_name,
                                                "table": "table_slug",
                                                "recordId": id,
                                                "column": "model",
                                                "before": model,
                                                "after": repaired
                                            })),
                                        ));
                                    }
                                }

                                if controller.contains("NASANICORE") {
                                    let repaired = repair_namespace_string(&controller);
                                    if !controller.contains('\\') || repaired != controller {
                                        let msg = format!("table_slug #{} sai namespace controller: '{}'", id, controller);
                                        slug_ns_items.push(msg.clone());
                                        let fix_id = format!("slug_ns_ctrl_{}", id);
                                        findings.push(make_finding(
                                            format!("slug-ns:table_slug:{}:controller", id),
                                            "slug-ns",
                                            "error",
                                            "slug",
                                            "Namespace controller bị lỗi",
                                            msg,
                                            "table_slug",
                                            "controller",
                                            &id,
                                            "",
                                            Some(json!({
                                                "fixId": fix_id,
                                                "database": db_name,
                                                "table": "table_slug",
                                                "recordId": id,
                                                "column": "controller",
                                                "before": controller,
                                                "after": repaired
                                            })),
                                        ));
                                    }
                                }

                                let norm_slug = slugvi.trim().to_ascii_lowercase();
                                if !norm_slug.is_empty() {
                                    if let Some(prev_id) = seen_slugs.get(&norm_slug) {
                                        let msg = format!("Slug '{}' trùng giữa table_slug #{} và #{}", norm_slug, prev_id, id);
                                        slug_dup_items.push(msg.clone());
                                        findings.push(make_finding(
                                            format!("slug-dup:table_slug:{}:{}", id, norm_slug),
                                            "slug-dup",
                                            "warn",
                                            "slug",
                                            "Slug trùng lặp",
                                            msg,
                                            "table_slug",
                                            "slugvi",
                                            &id,
                                            "",
                                            None,
                                        ));
                                    } else {
                                        seen_slugs.insert(norm_slug, id);
                                    }
                                }
                            }
                        }
                        Err(e) => mark_query_incomplete(
                            &mut db_complete,
                            &mut reasons,
                            &mut failed_queries,
                            &mut unchecked_codes,
                            "table_slug",
                            format!("Không đọc được table_slug: {}", sanitize_secret_text(&e.to_string())),
                            &["slug-act", "slug-ns", "slug-dup"],
                        ),
                    }
                }
                checks.push(make_check(
                    "slug-act",
                    "table_slug.act = 'save'",
                    if slug_act_items.is_empty() { "ok" } else { "error" },
                    "slug",
                    if slug_act_items.is_empty() { "Tất cả bản ghi table_slug đều có act='save'.".into() } else { format!("{} bản ghi table_slug sai act.", slug_act_items.len()) },
                    slug_act_items,
                ));
                checks.push(make_check(
                    "slug-ns",
                    "Namespace model/controller",
                    if slug_ns_items.is_empty() { "ok" } else { "error" },
                    "slug",
                    if slug_ns_items.is_empty() { "Không phát hiện namespace mất dấu \\.".into() } else { format!("{} namespace cần khôi phục dấu \\.", slug_ns_items.len()) },
                    slug_ns_items,
                ));
                checks.push(make_check(
                    "slug-dup",
                    "Slug trùng lặp",
                    if slug_dup_items.is_empty() { "ok" } else { "warn" },
                    "slug",
                    if slug_dup_items.is_empty() { "Không phát hiện slug trùng.".into() } else { format!("{} slug bị trùng.", slug_dup_items.len()) },
                    slug_dup_items,
                ));

                let mut seo_act_items = Vec::new();
                let mut seo_empty_items = Vec::new();
                if tables_set.contains("table_seo") {
                    match client.execute_query(
                        db_name,
                        "SELECT id, com, type, act, titlevi FROM table_seo",
                        false,
                        QUERY_LIMIT,
                    ) {
                        Ok(res) => {
                            if res.truncated {
                                db_complete = false;
                                truncated_queries.push("table_seo".into());
                                reasons.push("table_seo vượt giới hạn đọc 50.000 dòng.".into());
                                unchecked_codes.extend(["seo-act", "seo-empty"].into_iter().map(String::from));
                            }
                            for row in &res.rows {
                                let id = decode_db_cell(row.first().map(|s| s.as_str()).unwrap_or(""));
                                let act = decode_db_cell(row.get(3).map(|s| s.as_str()).unwrap_or(""));
                                let titlevi = decode_db_cell(row.get(4).map(|s| s.as_str()).unwrap_or(""));
                                if act != "save" {
                                    let msg = format!("table_seo #{} có act='{}' thay vì 'save'", id, act);
                                    seo_act_items.push(msg.clone());
                                    let fix_id = format!("seo_act_{}", id);
                                    findings.push(make_finding(
                                        format!("seo-act:table_seo:{}:act", id),
                                        "seo-act",
                                        "error",
                                        "seo",
                                        "table_seo.act khác 'save'",
                                        msg,
                                        "table_seo",
                                        "act",
                                        &id,
                                        "",
                                        Some(json!({
                                            "fixId": fix_id,
                                            "database": db_name,
                                            "table": "table_seo",
                                            "recordId": id,
                                            "column": "act",
                                            "before": act,
                                            "after": "save"
                                        })),
                                    ));
                                }
                                if titlevi.trim().is_empty() {
                                    let msg = format!("table_seo #{} chưa có titlevi", id);
                                    seo_empty_items.push(msg.clone());
                                    findings.push(make_finding(
                                        format!("seo-empty:table_seo:{}:titlevi", id),
                                        "seo-empty",
                                        "warn",
                                        "seo",
                                        "SEO thiếu tiêu đề",
                                        msg,
                                        "table_seo",
                                        "titlevi",
                                        &id,
                                        "",
                                        None,
                                    ));
                                }
                            }
                        }
                        Err(e) => mark_query_incomplete(
                            &mut db_complete,
                            &mut reasons,
                            &mut failed_queries,
                            &mut unchecked_codes,
                            "table_seo",
                            format!("Không đọc được table_seo: {}", sanitize_secret_text(&e.to_string())),
                            &["seo-act", "seo-empty"],
                        ),
                    }
                }
                checks.push(make_check(
                    "seo-act",
                    "table_seo.act = 'save'",
                    if seo_act_items.is_empty() { "ok" } else { "error" },
                    "seo",
                    if seo_act_items.is_empty() { "Tất cả bản ghi table_seo đều có act='save'.".into() } else { format!("{} bản ghi table_seo sai act.", seo_act_items.len()) },
                    seo_act_items,
                ));
                checks.push(make_check(
                    "seo-empty",
                    "SEO tiêu đề rỗng",
                    if seo_empty_items.is_empty() { "ok" } else { "warn" },
                    "seo",
                    if seo_empty_items.is_empty() { "Tất cả bản ghi SEO đều có titlevi.".into() } else { format!("{} bản ghi SEO chưa có titlevi.", seo_empty_items.len()) },
                    seo_empty_items,
                ));

                let mut photo_com_items = Vec::new();
                let mut type_sync_items = Vec::new();
                let mut bare_items = Vec::new();
                let mut svg_items = Vec::new();

                if tables_set.contains("table_photo") {
                    match client.execute_query(
                        db_name,
                        "SELECT id, type, com, photo FROM table_photo",
                        false,
                        QUERY_LIMIT,
                    ) {
                        Ok(res) => {
                            if res.truncated {
                                db_complete = false;
                                truncated_queries.push("table_photo".into());
                                reasons.push("table_photo vượt giới hạn đọc 50.000 dòng.".into());
                                unchecked_codes.extend(["photo-com", "type-sync", "image-bare", "image-svg", "image-missing", "unused-uploads"].into_iter().map(String::from));
                            }
                            let mut unknown_photo_types = HashSet::new();
                            for row in &res.rows {
                                let id = decode_db_cell(row.first().map(|s| s.as_str()).unwrap_or(""));
                                let ptype = decode_db_cell(row.get(1).map(|s| s.as_str()).unwrap_or(""));
                                let com = decode_db_cell(row.get(2).map(|s| s.as_str()).unwrap_or(""));
                                let photo = decode_db_cell(row.get(3).map(|s| s.as_str()).unwrap_or(""));
                                if let Some(kind) = photo_kinds.get(&ptype) {
                                    let expected = if kind == "album" {
                                        "photo-album"
                                    } else {
                                        "photo-static"
                                    };
                                    if com != expected {
                                        let msg = format!("table_photo #{} ({}) có com='{}', cần '{}'", id, ptype, com, expected);
                                        photo_com_items.push(msg.clone());
                                        let fix_id = format!("photo_com_{}", id);
                                        findings.push(make_finding(
                                            format!("photo-com:table_photo:{}:com", id),
                                            "photo-com",
                                            "error",
                                            "photo",
                                            "table_photo.com không khớp kind",
                                            msg,
                                            "table_photo",
                                            "com",
                                            &id,
                                            "",
                                            Some(json!({
                                                "fixId": fix_id,
                                                "database": db_name,
                                                "table": "table_photo",
                                                "recordId": id,
                                                "column": "com",
                                                "before": com,
                                                "after": expected
                                            })),
                                        ));
                                    }
                                } else if !photo_kinds.is_empty() && !ptype.is_empty() && unknown_photo_types.insert(ptype.clone()) {
                                    let msg = format!("table_photo dùng type '{}' chưa khai báo trong config/type-photo(s).php", ptype);
                                    type_sync_items.push(msg.clone());
                                    findings.push(make_finding(
                                        format!("type-sync:table_photo:{}", ptype),
                                        "type-sync",
                                        "warn",
                                        "config",
                                        "Type chưa đồng bộ với config",
                                        msg,
                                        "table_photo",
                                        "type",
                                        &id,
                                        "",
                                        None,
                                    ));
                                }
                                if let Some(norm) = normalize_media_ref(&photo) {
                                    referenced_uploads
                                        .entry(norm.clone())
                                        .or_insert_with(|| ("table_photo".into(), id.clone()));
                                    if !norm.contains('/') {
                                        let msg = format!("table_photo #{} lưu tên file trần '{}'", id, norm);
                                        bare_items.push(msg.clone());
                                        findings.push(make_finding(
                                            format!("image-bare:table_photo:{}:{}", id, norm),
                                            "image-bare",
                                            "warn",
                                            "image",
                                            "Đường dẫn ảnh tên file trần",
                                            msg,
                                            "table_photo",
                                            "photo",
                                            &id,
                                            &norm,
                                            None,
                                        ));
                                    }
                                    if norm.to_ascii_lowercase().ends_with(".svg") {
                                        let msg = format!("table_photo #{} dùng file SVG '{}' (cần PNG/JPG)", id, norm);
                                        svg_items.push(msg.clone());
                                        findings.push(make_finding(
                                            format!("image-svg:table_photo:{}:{}", id, norm),
                                            "image-svg",
                                            "warn",
                                            "image",
                                            "Ảnh nhập liệu định dạng SVG",
                                            msg,
                                            "table_photo",
                                            "photo",
                                            &id,
                                            &norm,
                                            None,
                                        ));
                                    }
                                }
                            }
                        }
                        Err(e) => mark_query_incomplete(
                            &mut db_complete,
                            &mut reasons,
                            &mut failed_queries,
                            &mut unchecked_codes,
                            "table_photo",
                            format!("Không đọc được table_photo: {}", sanitize_secret_text(&e.to_string())),
                            &["photo-com", "type-sync", "image-bare", "image-svg", "image-missing", "unused-uploads"],
                        ),
                    }
                }
                checks.push(make_check(
                    "photo-com",
                    "table_photo.com theo kind",
                    if photo_com_items.is_empty() { "ok" } else { "error" },
                    "photo",
                    if photo_com_items.is_empty() { "Tất cả bản ghi table_photo khớp com theo kind.".into() } else { format!("{} bản ghi table_photo sai com.", photo_com_items.len()) },
                    photo_com_items,
                ));

                let media_tables: &[(&str, &[&str])] = &[
                    ("table_product", &["type-product.php", "type-products.php"]),
                    ("table_news", &["type-news.php"]),
                    ("table_static", &["type-static.php"]),
                ];
                for (tbl, cfg_files) in media_tables {
                    if !tables_set.contains(*tbl) {
                        continue;
                    }
                    let known_types = parse_type_keys(directory, cfg_files);
                    let mut unknown_types = HashSet::new();
                    let sql = format!("SELECT id, type, photo FROM `{}` WHERE photo IS NOT NULL AND photo <> ''", tbl);
                    match client.execute_query(db_name, &sql, false, QUERY_LIMIT) {
                        Ok(res) => {
                            if res.truncated {
                                db_complete = false;
                                truncated_queries.push((*tbl).to_string());
                                reasons.push(format!("{} vượt giới hạn đọc 50.000 dòng.", tbl));
                                unchecked_codes.extend(["type-sync", "image-bare", "image-svg", "image-missing", "unused-uploads"].into_iter().map(String::from));
                            }
                            for row in &res.rows {
                                let id = decode_db_cell(row.first().map(|s| s.as_str()).unwrap_or(""));
                                let rtype = decode_db_cell(row.get(1).map(|s| s.as_str()).unwrap_or(""));
                                let photo = decode_db_cell(row.get(2).map(|s| s.as_str()).unwrap_or(""));
                                if !known_types.is_empty() && !rtype.is_empty() && !known_types.contains(&rtype) && unknown_types.insert(rtype.clone()) {
                                    let msg = format!("{} dùng type '{}' chưa khai báo trong config/{}", tbl, rtype, cfg_files[0]);
                                    type_sync_items.push(msg.clone());
                                    findings.push(make_finding(
                                        format!("type-sync:{}:{}", tbl, rtype),
                                        "type-sync",
                                        "warn",
                                        "config",
                                        "Type chưa đồng bộ với config",
                                        msg,
                                        tbl,
                                        "type",
                                        &id,
                                        "",
                                        None,
                                    ));
                                }
                                if let Some(norm) = normalize_media_ref(&photo) {
                                    referenced_uploads
                                        .entry(norm.clone())
                                        .or_insert_with(|| ((*tbl).to_string(), id.clone()));
                                    if !norm.contains('/') {
                                        let msg = format!("{} #{} lưu tên file trần '{}'", tbl, id, norm);
                                        bare_items.push(msg.clone());
                                        findings.push(make_finding(
                                            format!("image-bare:{}:{}:{}", tbl, id, norm),
                                            "image-bare",
                                            "warn",
                                            "image",
                                            "Đường dẫn ảnh tên file trần",
                                            msg,
                                            tbl,
                                            "photo",
                                            &id,
                                            &norm,
                                            None,
                                        ));
                                    }
                                    if norm.to_ascii_lowercase().ends_with(".svg") {
                                        let msg = format!("{} #{} dùng file SVG '{}' (cần PNG/JPG)", tbl, id, norm);
                                        svg_items.push(msg.clone());
                                        findings.push(make_finding(
                                            format!("image-svg:{}:{}:{}", tbl, id, norm),
                                            "image-svg",
                                            "warn",
                                            "image",
                                            "Ảnh nhập liệu định dạng SVG",
                                            msg,
                                            tbl,
                                            "photo",
                                            &id,
                                            &norm,
                                            None,
                                        ));
                                    }
                                }
                            }
                        }
                        Err(e) => mark_query_incomplete(
                            &mut db_complete,
                            &mut reasons,
                            &mut failed_queries,
                            &mut unchecked_codes,
                            tbl,
                            format!("Không đọc được {}: {}", tbl, sanitize_secret_text(&e.to_string())),
                            &["type-sync", "image-bare", "image-svg", "image-missing", "unused-uploads"],
                        ),
                    }
                }

                checks.push(make_check(
                    "type-sync",
                    "Đồng bộ type DB với config",
                    if type_sync_items.is_empty() { "ok" } else { "warn" },
                    "config",
                    if type_sync_items.is_empty() { "Các type trong DB đều khớp cấu hình.".into() } else { format!("{} type chưa có trong file config.", type_sync_items.len()) },
                    type_sync_items,
                ));
                checks.push(make_check(
                    "image-bare",
                    "Đường dẫn ảnh đầy đủ",
                    if bare_items.is_empty() { "ok" } else { "warn" },
                    "image",
                    if bare_items.is_empty() { "Không có cột photo nào lưu tên file trần.".into() } else { format!("{} bản ghi lưu tên file trần.", bare_items.len()) },
                    bare_items,
                ));
                checks.push(make_check(
                    "image-svg",
                    "Định dạng ảnh nhập liệu",
                    if svg_items.is_empty() { "ok" } else { "warn" },
                    "image",
                    if svg_items.is_empty() { "Không phát hiện ảnh SVG trong DB.".into() } else { format!("{} bản ghi dùng SVG (cần PNG/JPG).", svg_items.len()) },
                    svg_items,
                ));

                let mut missing_items = Vec::new();
                for (rel, (tbl, id)) in &referenced_uploads {
                    if !upload_root.join(rel).exists() {
                        let msg = format!("Thiếu ảnh trên ổ đĩa: upload/{} ({} #{})", rel, tbl, id);
                        missing_items.push(msg.clone());
                        findings.push(make_finding(
                            format!("image-missing:{}:{}:{}", tbl, id, rel),
                            "image-missing",
                            "error",
                            "image",
                            "Ảnh tham chiếu bị thiếu trên ổ đĩa",
                            msg,
                            tbl,
                            "photo",
                            id,
                            rel,
                            None,
                        ));
                    }
                }
                checks.push(make_check(
                    "image-missing",
                    "Ảnh DB tồn tại trên đĩa",
                    if missing_items.is_empty() { "ok" } else { "error" },
                    "image",
                    if missing_items.is_empty() { "Mọi ảnh tham chiếu từ DB đều tồn tại.".into() } else { format!("{} ảnh bị thiếu trong upload/.", missing_items.len()) },
                    missing_items,
                ));

                if db_complete {
                    for (disk_rel, size_bytes) in collect_disk_uploads(&upload_root) {
                        if !referenced_uploads.contains_key(&disk_rel) {
                            unused_uploads.push(json!({ "path": disk_rel, "sizeBytes": size_bytes }));
                        }
                    }
                    checks.push(make_check(
                        "unused-uploads",
                        "Ảnh thừa trong upload/",
                        if unused_uploads.is_empty() { "ok" } else { "warn" },
                        "uploads",
                        if unused_uploads.is_empty() { "Không phát hiện ảnh thừa.".into() } else { format!("Phát hiện {} ảnh không được DB tham chiếu.", unused_uploads.len()) },
                        unused_uploads
                            .iter()
                            .filter_map(|u| u["path"].as_str().map(|s| format!("upload/{}", s)))
                            .collect(),
                    ));
                } else {
                    db_status = "partial".to_string();
                }
            }
            Err(e) => {
                db_complete = false;
                db_status = "unavailable".to_string();
                let safe_err = sanitize_secret_text(&e.to_string());
                let msg = format!("Không thể kết nối/liệt kê bảng DB '{}': {}", db_name, safe_err);
                reasons.push(msg.clone());
                failed_queries.push("SHOW TABLES".into());
                unchecked_codes.extend(ALL_DB_CODES.iter().map(|s| (*s).to_string()));
                checks.push(make_check("db-conn", "Kết nối database", "error", "database", msg.clone(), vec![]));
                findings.push(make_finding(
                    "db-conn:failed".into(),
                    "db-conn",
                    "error",
                    "database",
                    "Không kết nối được database",
                    msg,
                    "",
                    "",
                    "",
                    "",
                    None,
                ));
            }
        }
    } else {
        db_complete = false;
        db_status = "unavailable".to_string();
        reasons.push("Chưa kết nối DB hoặc dự án chưa gắn database.".into());
        unchecked_codes.extend(ALL_DB_CODES.iter().map(|s| (*s).to_string()));
        checks.push(make_check(
            "db-conn",
            "Kết nối database",
            "warn",
            "database",
            "Bỏ qua kiểm tra DB do chưa có kết nối hoặc thiếu tên database.",
            vec![],
        ));
    }

    dedupe_strings(&mut reasons);
    dedupe_strings(&mut failed_queries);
    dedupe_strings(&mut truncated_queries);
    dedupe_strings(&mut unchecked_codes);

    let lock_reason = if !db_complete {
        format!(
            "Đã khóa dọn ảnh thừa vì dữ liệu DB chưa đầy đủ ({}).",
            reasons.join(" ")
        )
    } else {
        String::new()
    };

    checks.push(make_check(
        "db-coverage",
        "Độ phủ dữ liệu DB",
        if db_complete { "ok" } else { "warn" },
        "database",
        if db_complete {
            "Đã đối chiếu đầy đủ mọi bảng liên quan.".into()
        } else {
            lock_reason.clone()
        },
        reasons.clone(),
    ));

    let ok_checks = checks.iter().filter(|c| c["severity"] == "ok").count();
    let warn_checks = checks.iter().filter(|c| c["severity"] == "warn").count();
    let score = (((ok_checks as f64) + (warn_checks as f64) * 0.5) / (checks.len().max(1) as f64) * 100.0).round() as i64;

    let error_count = findings.iter().filter(|f| f["severity"] == "error").count();
    let warn_count = findings.iter().filter(|f| f["severity"] == "warn").count();
    let mut categories: Map<String, Value> = Map::new();
    for c in &checks {
        let cat = c["category"].as_str().unwrap_or("other").to_string();
        let sev = c["severity"].as_str().unwrap_or("ok");
        let entry = categories
            .entry(cat)
            .or_insert_with(|| json!({ "error": 0, "warn": 0, "ok": 0 }));
        if let Some(obj) = entry.as_object_mut() {
            let cur = obj.get(sev).and_then(|v| v.as_u64()).unwrap_or(0);
            obj.insert(sev.to_string(), json!(cur + 1));
        }
    }

    let issues: Vec<Value> = findings
        .iter()
        .map(|f| {
            let spec = f.get("fixSpec").and_then(|v| v.as_object());
            let mut obj = Map::new();
            obj.insert(
                "id".into(),
                json!(f["fixId"].as_str().filter(|s| !s.is_empty()).unwrap_or_else(|| f["key"].as_str().unwrap_or(""))),
            );
            obj.insert("key".into(), f["key"].clone());
            obj.insert("severity".into(), f["severity"].clone());
            obj.insert("category".into(), f["category"].clone());
            obj.insert("code".into(), f["code"].clone());
            obj.insert("table".into(), f["table"].clone());
            obj.insert("column".into(), f["column"].clone());
            obj.insert("recordId".into(), f["recordId"].clone());
            obj.insert("path".into(), f["path"].clone());
            obj.insert("message".into(), f["message"].clone());
            if let Some(sp) = spec {
                if let Some(b) = sp.get("before") {
                    obj.insert("before".into(), b.clone());
                }
                if let Some(a) = sp.get("after") {
                    obj.insert("after".into(), a.clone());
                }
            }
            Value::Object(obj)
        })
        .collect();

    Ok(json!({
        "scanId": scan_id,
        "project": project_name,
        "directory": directory.display().to_string(),
        "database": db_name,
        "checkedAt": Utc::now().to_rfc3339(),
        "score": score,
        "summary": { "error": error_count, "warn": warn_count, "ok": ok_checks },
        "categories": categories,
        "dbCoverage": {
            "complete": db_complete,
            "status": db_status,
            "cleanupUploadsLocked": !db_complete,
            "cleanupUploadsLockReason": lock_reason,
            "reasons": reasons,
            "uncheckedCodes": unchecked_codes,
            "failedQueries": failed_queries,
            "truncatedQueries": truncated_queries
        },
        "cleanupUploadsLocked": !db_complete,
        "unusedUploads": unused_uploads,
        "checks": checks,
        "findings": findings,
        "issues": issues
    }))
}

fn validate_scan_id(scan_id: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]{1,100}$").unwrap());
    if !re.is_match(scan_id) {
        return Err(SnekBoxError::Security("scanId không hợp lệ.".into()));
    }
    Ok(scan_id.to_string())
}

fn report_summary_item(report: &Value) -> Value {
    let findings = report.get("findings").and_then(|v| v.as_array());
    let finding_count = findings
        .map(|a| a.len())
        .unwrap_or_else(|| report.get("issues").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0));
    let fixable_count = findings
        .map(|a| a.iter().filter(|f| f["fixable"] == true && f.get("fixSpec").is_some()).count())
        .unwrap_or(0);
    let db_status = report["dbCoverage"]["status"]
        .as_str()
        .unwrap_or_else(|| if report["dbCoverage"]["complete"] == true { "complete" } else { "unavailable" });
    json!({
        "scanId": report["scanId"],
        "project": report["project"],
        "database": report["database"],
        "checkedAt": report["checkedAt"],
        "score": report["score"],
        "summary": report["summary"],
        "dbStatus": db_status,
        "cleanupUploadsLocked": report["dbCoverage"]["cleanupUploadsLocked"],
        "findingCount": finding_count,
        "fixableCount": fixable_count
    })
}

pub fn save_validation_report(reports_dir: &Path, report: &Value) -> Result<()> {
    let scan_id = report
        .get("scanId")
        .and_then(|v| v.as_str())
        .unwrap_or("latest");
    let valid_id = validate_scan_id(scan_id)?;
    fs::create_dir_all(reports_dir)?;
    write_json_atomic(&reports_dir.join(format!("{}.json", valid_id)), report, false)?;

    let index_file = reports_dir.join("index.json");
    let mut index: Vec<Value> = if index_file.exists() {
        fs::read_to_string(&index_file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    index.retain(|it| it["scanId"].as_str() != Some(&valid_id));
    index.insert(0, report_summary_item(report));
    index.sort_by(|a, b| {
        b["checkedAt"]
            .as_str()
            .unwrap_or("")
            .cmp(a["checkedAt"].as_str().unwrap_or(""))
    });
    index.truncate(MAX_REPORT_INDEX);
    write_json_atomic(&index_file, &index, false)
}

pub fn list_validation_reports(reports_dir: &Path, project: &str, limit: usize) -> Vec<Value> {
    if !reports_dir.exists() {
        return Vec::new();
    }
    let index_file = reports_dir.join("index.json");
    let mut items: Vec<Value> = if index_file.exists() {
        fs::read_to_string(&index_file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    } else {
        fs::read_dir(reports_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) != Some("json") {
                    return None;
                }
                if p.file_name().and_then(|s| s.to_str()) == Some("index.json") {
                    return None;
                }
                let val: Value = serde_json::from_str(&fs::read_to_string(p).ok()?).ok()?;
                Some(report_summary_item(&val))
            })
            .collect()
    };
    if !project.is_empty() {
        items.retain(|val| val.get("project").and_then(|v| v.as_str()) == Some(project));
    }
    items.sort_by(|a, b| {
        b["checkedAt"]
            .as_str()
            .unwrap_or("")
            .cmp(a["checkedAt"].as_str().unwrap_or(""))
    });
    items.truncate(limit.max(1));
    items
}

pub fn load_validation_report(reports_dir: &Path, scan_id: &str) -> Result<Value> {
    let valid_id = validate_scan_id(scan_id)?;
    let file = reports_dir.join(format!("{}.json", valid_id));
    if !file.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy báo cáo quét.".into()));
    }
    Ok(serde_json::from_str(&fs::read_to_string(file)?)?)
}

fn extract_compare_items(report: &Value) -> Vec<(String, Value)> {
    let arr = report
        .get("findings")
        .and_then(|v| v.as_array())
        .or_else(|| report.get("issues").and_then(|v| v.as_array()))
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in arr {
        let code = raw
            .get("code")
            .or_else(|| raw.get("category"))
            .and_then(|v| v.as_str())
            .unwrap_or("issue")
            .to_string();
        let table = raw.get("table").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let record_id = raw.get("recordId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let path = raw.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let key = raw
            .get("key")
            .or_else(|| raw.get("id"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{}:{}:{}:{}", code, table, record_id, path));
        if seen.insert(key.clone()) {
            out.push((
                key.clone(),
                json!({
                    "key": key,
                    "code": code,
                    "severity": raw.get("severity").and_then(|v| v.as_str()).unwrap_or("warn"),
                    "table": table,
                    "recordId": record_id,
                    "path": path,
                    "message": raw.get("message").and_then(|v| v.as_str()).unwrap_or("")
                }),
            ));
        }
    }
    out
}

pub fn compare_validation_reports(base: &Value, target: &Value) -> Value {
    let base_items = extract_compare_items(base);
    let target_items = extract_compare_items(target);
    let base_keys: HashSet<String> = base_items.iter().map(|(k, _)| k.clone()).collect();
    let target_keys: HashSet<String> = target_items.iter().map(|(k, _)| k.clone()).collect();

    let db_ok = target
        .get("dbCoverage")
        .and_then(|c| c.get("complete"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let target_unchecked: HashSet<String> = target
        .get("dbCoverage")
        .and_then(|c| c.get("uncheckedCodes"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let target_reasons: Vec<String> = target
        .get("dbCoverage")
        .and_then(|c| c.get("reasons"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let base_reasons: Vec<String> = base
        .get("dbCoverage")
        .and_then(|c| c.get("reasons"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let reason_text = if target_reasons.is_empty() {
        "Độ phủ DB của lần quét mới chưa đầy đủ.".to_string()
    } else {
        target_reasons.join(" | ")
    };

    let mut new_items = Vec::new();
    let mut persisting_items = Vec::new();
    let mut added_keys = Vec::new();
    for (k, item) in target_items {
        if base_keys.contains(&k) {
            persisting_items.push(item);
        } else {
            added_keys.push(k);
            new_items.push(item);
        }
    }

    let mut resolved_items = Vec::new();
    let mut unchecked_items = Vec::new();
    for (k, mut item) in base_items {
        if !target_keys.contains(&k) {
            let code = item["code"].as_str().unwrap_or("");
            if !db_ok || target_unchecked.contains(code) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("uncheckedReason".into(), json!(reason_text));
                }
                unchecked_items.push(item);
            } else {
                resolved_items.push(item);
            }
        }
    }

    let base_status = base["dbCoverage"]["status"]
        .as_str()
        .unwrap_or_else(|| if base["dbCoverage"]["complete"] == true { "complete" } else { "unavailable" });
    let target_status = target["dbCoverage"]["status"]
        .as_str()
        .unwrap_or_else(|| if db_ok { "complete" } else { "unavailable" });

    json!({
        "project": target["project"].as_str().or_else(|| base["project"].as_str()).unwrap_or(""),
        "baseScanId": base["scanId"],
        "targetScanId": target["scanId"],
        "scoreDelta": target["score"].as_i64().unwrap_or(0) - base["score"].as_i64().unwrap_or(0),
        "dbVerified": db_ok,
        "base": {
            "scanId": base["scanId"],
            "checkedAt": base["checkedAt"],
            "dbStatus": base_status,
            "reasons": base_reasons
        },
        "target": {
            "scanId": target["scanId"],
            "checkedAt": target["checkedAt"],
            "dbStatus": target_status,
            "reasons": target_reasons
        },
        "summary": {
            "new": new_items.len(),
            "persisting": persisting_items.len(),
            "resolved": resolved_items.len(),
            "unchecked": unchecked_items.len()
        },
        "new": new_items,
        "persisting": persisting_items,
        "resolved": resolved_items,
        "unchecked": unchecked_items,
        "added": added_keys
    })
}

pub fn preview_nasani_fixes(report: &Value) -> Vec<Value> {
    if let Some(findings) = report.get("findings").and_then(|v| v.as_array()) {
        return findings
            .iter()
            .filter(|f| f["fixable"] == true && f.get("fixSpec").is_some())
            .filter_map(|f| {
                let sp = f.get("fixSpec")?.as_object()?;
                Some(json!({
                    "id": sp.get("fixId").or_else(|| f.get("fixId")).cloned().unwrap_or(json!("")),
                    "code": f["code"],
                    "database": sp.get("database").cloned().unwrap_or_else(|| report["database"].clone()),
                    "table": sp.get("table").cloned().unwrap_or(json!("")),
                    "recordId": sp.get("recordId").cloned().unwrap_or(json!("")),
                    "column": sp.get("column").cloned().unwrap_or(json!("")),
                    "before": sp.get("before").cloned().unwrap_or(json!("")),
                    "after": sp.get("after").cloned().unwrap_or(json!("")),
                    "message": f["message"]
                }))
            })
            .collect();
    }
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
    struct GroupEntry {
        database: String,
        table: String,
        record_id: String,
        changes: BTreeMap<String, Value>,
        projects: Vec<String>,
        conflict: bool,
        conflict_detail: String,
    }

    let mut groups: BTreeMap<(String, String, String), GroupEntry> = BTreeMap::new();
    let mut deduplicated_count = 0usize;
    let mut conflicts: Vec<Value> = Vec::new();
    let mut db_set: BTreeMap<String, ()> = BTreeMap::new();

    for r in reports {
        let project = r.get("project").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let fallback_db = r.get("database").and_then(|v| v.as_str()).unwrap_or("").to_string();
        for fix in preview_nasani_fixes(r) {
            let db_name = fix
                .get("database")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&fallback_db)
                .to_string();
            let table = fix.get("table").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let column = fix.get("column").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let record_id = fix.get("recordId").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let before = fix.get("before").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let after = fix.get("after").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let fix_id = fix.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let code = fix.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if db_name.is_empty() || !is_allowed_fix_column(&table, &column) || record_id.parse::<u64>().is_err() {
                continue;
            }
            db_set.insert(db_name.clone(), ());
            let entry = groups
                .entry((db_name.clone(), table.clone(), record_id.clone()))
                .or_insert_with(|| GroupEntry {
                    database: db_name.clone(),
                    table: table.clone(),
                    record_id: record_id.clone(),
                    changes: BTreeMap::new(),
                    projects: Vec::new(),
                    conflict: false,
                    conflict_detail: String::new(),
                });
            if !project.is_empty() && !entry.projects.contains(&project) {
                entry.projects.push(project.clone());
            }
            if let Some(existing) = entry.changes.get(&column) {
                let ex_before = existing["before"].as_str().unwrap_or("");
                let ex_after = existing["after"].as_str().unwrap_or("");
                if ex_before == before && ex_after == after {
                    deduplicated_count += 1;
                } else {
                    entry.conflict = true;
                    let detail = format!(
                        "Xung đột cột '{}' trên {}.{}#{}: '{}'→'{}' vs '{}'→'{}'",
                        column, db_name, table, record_id, ex_before, ex_after, before, after
                    );
                    entry.conflict_detail = detail.clone();
                    conflicts.push(json!({
                        "database": db_name,
                        "table": table,
                        "recordId": record_id,
                        "column": column,
                        "detail": detail
                    }));
                }
            } else {
                entry.changes.insert(
                    column.clone(),
                    json!({
                        "column": column,
                        "before": before,
                        "after": after,
                        "fixId": fix_id,
                        "code": code
                    }),
                );
            }
        }
    }

    let records: Vec<Value> = groups
        .into_values()
        .map(|mut g| {
            g.projects.sort();
            json!({
                "database": g.database,
                "table": g.table,
                "recordId": g.record_id,
                "changes": g.changes.into_values().collect::<Vec<_>>(),
                "projects": g.projects,
                "conflict": g.conflict,
                "conflictDetail": g.conflict_detail
            })
        })
        .collect();
    let databases: Vec<String> = db_set.into_keys().collect();
    json!({
        "count": records.len(),
        "databases": databases,
        "deduplicatedCount": deduplicated_count,
        "conflicts": conflicts,
        "records": records
    })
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
    let valid_db = validate_db_name(db_name)?;
    let report = validate_project(directory, Some(db_client), &valid_db, "")?;
    let fixes: Vec<Value> = preview_nasani_fixes(&report)
        .into_iter()
        .filter(|f| {
            let id = f.get("id").and_then(|v| v.as_str()).unwrap_or("");
            fix_ids.is_empty() || fix_ids.iter().any(|x| x == id)
        })
        .collect();
    if fixes.is_empty() {
        return Ok(json!({ "database": valid_db, "applied": [], "skipped": [], "backupFile": "" }));
    }

    fs::create_dir_all(backups_dir)?;
    let backup_name = format!("pre-fix-{}", backup_filename(&valid_db)?);
    let backup_path = backups_dir.join(&backup_name);
    let (saved_backup, _) = db_client.backup(&valid_db, &backup_path, |_| {})?;
    let backup_size = fs::metadata(&saved_backup).map(|m| m.len()).unwrap_or(0);
    if backup_size == 0 {
        return Err(SnekBoxError::Service("File backup trước khi sửa rỗng, đã hủy cập nhật.".into()));
    }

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
            "SELECT COALESCE(`{}`, '') FROM `{}`.`{}` WHERE id = {} LIMIT 1",
            column, valid_db, table, record_id
        );
        let current_val = db_client
            .execute_query(&valid_db, &check_sql, false, 1)
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
            .map(|s| decode_db_cell(&s))
            .unwrap_or_default();
        if current_val != before {
            skipped.push(json!({ "id": fix["id"], "reason": "Bản ghi đã thay đổi sau khi xem trước." }));
            continue;
        }
        let update_sql = format!(
            "UPDATE `{}`.`{}` SET `{}` = '{}' WHERE id = {} AND COALESCE(`{}`, '') = '{}' LIMIT 1",
            valid_db,
            table,
            column,
            escape_sql_string(after),
            record_id,
            column,
            escape_sql_string(before)
        );
        match db_client.execute_query(&valid_db, &update_sql, true, 1) {
            Ok(_) => applied.push(fix["id"].as_str().unwrap_or("").to_string()),
            Err(e) => skipped.push(json!({ "id": fix["id"], "reason": e.to_string() })),
        }
    }

    Ok(json!({
        "database": valid_db,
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
        return Err(SnekBoxError::Service("Chưa kết nối database để áp dụng sửa bản ghi.".into()));
    };

    struct NormalizedFix {
        database: String,
        table: String,
        record_id: String,
        column: String,
        before: String,
        after: String,
    }

    let mut normalized: Vec<NormalizedFix> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut seen_keys: HashSet<(String, String, String, String)> = HashSet::new();
    let mut deduplicated_count = 0usize;
    let mut unique_dbs: BTreeMap<String, ()> = BTreeMap::new();

    for rec in selected_records {
        if rec.get("conflict").and_then(|v| v.as_bool()) == Some(true) {
            return Err(SnekBoxError::Conflict(
                rec.get("conflictDetail")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Không thể áp dụng bản ghi đang có xung đột giá trị.")
                    .to_string(),
            ));
        }
        let db_name = rec.get("database").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let table = rec.get("table").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let record_id = rec.get("recordId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if db_name.is_empty() || validate_db_name(&db_name).is_err() || record_id.parse::<u64>().is_err() {
            skipped.push(json!({
                "database": db_name,
                "table": table,
                "recordId": record_id,
                "reason": "Thiếu hoặc sai database/recordId."
            }));
            continue;
        }
        let changes_list: Vec<Value> = if let Some(arr) = rec.get("changes").and_then(|v| v.as_array()) {
            arr.clone()
        } else {
            vec![json!({
                "column": rec.get("column").cloned().unwrap_or(json!("")),
                "before": rec.get("before").cloned().unwrap_or(json!("")),
                "after": rec.get("after").cloned().unwrap_or(json!(""))
            })]
        };
        for ch in changes_list {
            let column = ch.get("column").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let before = ch.get("before").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let after = ch.get("after").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if !is_allowed_fix_column(&table, &column) {
                skipped.push(json!({
                    "database": db_name,
                    "table": table,
                    "recordId": record_id,
                    "reason": format!("Cột '{}' không được phép sửa tự động.", column)
                }));
                continue;
            }
            let key = (db_name.clone(), table.clone(), record_id.clone(), column.clone());
            if !seen_keys.insert(key) {
                deduplicated_count += 1;
                continue;
            }
            unique_dbs.insert(db_name.clone(), ());
            normalized.push(NormalizedFix {
                database: db_name.clone(),
                table: table.clone(),
                record_id: record_id.clone(),
                column,
                before,
                after,
            });
        }
    }

    let mut backups = Vec::new();
    if !unique_dbs.is_empty() {
        fs::create_dir_all(backups_dir)?;
        for db_name in unique_dbs.keys() {
            let bfile = backups_dir.join(format!("pre-recfix-{}", backup_filename(db_name)?));
            let (saved, _) = client.backup(db_name, &bfile, |_| {})?;
            let size = fs::metadata(&saved).map(|m| m.len()).unwrap_or(0);
            if size == 0 {
                return Err(SnekBoxError::Service(format!(
                    "Backup DB '{}' rỗng, đã hủy toàn bộ cập nhật.",
                    db_name
                )));
            }
            backups.push(json!({
                "database": db_name,
                "file": saved.display().to_string(),
                "bytes": size
            }));
        }
    }

    let mut applied = Vec::new();
    for fix in normalized {
        let check_sql = format!(
            "SELECT COALESCE(`{}`, '') FROM `{}`.`{}` WHERE id = {} LIMIT 1",
            fix.column, fix.database, fix.table, fix.record_id
        );
        let current_val = client
            .execute_query(&fix.database, &check_sql, false, 1)
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first().cloned()))
            .map(|s| decode_db_cell(&s))
            .unwrap_or_default();
        if current_val != fix.before {
            skipped.push(json!({
                "database": fix.database,
                "table": fix.table,
                "recordId": fix.record_id,
                "column": fix.column,
                "reason": "Dữ liệu đã thay đổi sau lần quét."
            }));
            continue;
        }
        let sql = format!(
            "UPDATE `{}`.`{}` SET `{}` = '{}' WHERE id = {} AND COALESCE(`{}`, '') = '{}' LIMIT 1",
            fix.database,
            fix.table,
            fix.column,
            escape_sql_string(&fix.after),
            fix.record_id,
            fix.column,
            escape_sql_string(&fix.before)
        );
        match client.execute_query(&fix.database, &sql, true, 1) {
            Ok(_) => applied.push(json!({
                "database": fix.database,
                "table": fix.table,
                "recordId": fix.record_id,
                "column": fix.column,
                "before": fix.before,
                "after": fix.after
            })),
            Err(e) => skipped.push(json!({
                "database": fix.database,
                "table": fix.table,
                "recordId": fix.record_id,
                "column": fix.column,
                "reason": e.to_string()
            })),
        }
    }

    Ok(json!({
        "applied": applied,
        "skipped": skipped,
        "backups": backups,
        "deduplicatedCount": deduplicated_count
    }))
}

pub fn clean_unused_uploads(
    directory: &Path,
    files: &[String],
    locked: bool,
    lock_reason: &str,
) -> Result<Value> {
    if locked {
        return Err(SnekBoxError::Conflict(if lock_reason.is_empty() {
            "Đã khóa dọn ảnh thừa vì chưa đối chiếu đủ dữ liệu DB.".into()
        } else {
            lock_reason.to_string()
        }));
    }
    let upload_root = directory.join("upload");
    let canon_root = fs::canonicalize(&upload_root).unwrap_or_else(|_| upload_root.clone());
    let mut removed = 0usize;
    let mut freed_bytes = 0u64;
    for rel in files {
        let trimmed = rel.trim().replace('\\', "/");
        if trimmed.is_empty() || trimmed.contains("..") {
            continue;
        }
        let target = upload_root.join(trimmed.trim_start_matches('/'));
        let Ok(meta) = fs::symlink_metadata(&target) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let Ok(canon_target) = fs::canonicalize(&target) else {
            continue;
        };
        if !canon_target.starts_with(&canon_root) {
            continue;
        }
        let size = meta.len();
        if fs::remove_file(&canon_target).is_ok() {
            removed += 1;
            freed_bytes += size;
        }
    }
    Ok(json!({ "removed": removed, "freedBytes": freed_bytes }))
}

pub fn format_validation_report(report: &Value, format: &str) -> String {
    if format == "json" {
        return sanitize_secret_text(&serde_json::to_string_pretty(report).unwrap_or_default());
    }
    let mut lines = vec![
        format!("# Báo cáo NASANI · {}", report["project"].as_str().unwrap_or("")),
        String::new(),
        format!("- Scan ID: `{}`", report["scanId"].as_str().unwrap_or("")),
        format!("- Thời điểm: {}", report["checkedAt"].as_str().unwrap_or("")),
        format!("- Database: `{}`", report["database"].as_str().unwrap_or("")),
        format!("- Điểm: **{}/100**", report["score"].as_i64().unwrap_or(0)),
        format!("- Số lỗi: **{}**", report["summary"]["error"].as_u64().unwrap_or(0)),
        format!("- Số cảnh báo: **{}**", report["summary"]["warn"].as_u64().unwrap_or(0)),
        String::new(),
    ];
    if report["dbCoverage"]["complete"] != true {
        lines.push(format!(
            "> Cảnh báo DB chưa đầy đủ: {}",
            report["dbCoverage"]["cleanupUploadsLockReason"].as_str().unwrap_or("")
        ));
        lines.push(String::new());
    }
    if let Some(checks) = report.get("checks").and_then(|v| v.as_array()) {
        lines.push("## Tổng hợp kiểm tra".into());
        for c in checks {
            lines.push(format!(
                "- [{}] **{}**: {}",
                c["severity"].as_str().unwrap_or("ok").to_ascii_uppercase(),
                c["title"].as_str().unwrap_or(""),
                c["detail"].as_str().unwrap_or("")
            ));
        }
        lines.push(String::new());
    }
    if let Some(findings) = report.get("findings").and_then(|v| v.as_array()) {
        if !findings.is_empty() {
            lines.push("## Chi tiết phát hiện".into());
            for f in findings {
                lines.push(format!(
                    "- [{}] `{}`: {}",
                    f["severity"].as_str().unwrap_or("warn").to_ascii_uppercase(),
                    f["code"].as_str().unwrap_or(""),
                    f["message"].as_str().unwrap_or("")
                ));
            }
        }
    }
    sanitize_secret_text(&lines.join("\n"))
}

pub fn format_comparison_report(diff: &Value, format: &str) -> String {
    if format == "json" {
        return sanitize_secret_text(&serde_json::to_string_pretty(diff).unwrap_or_default());
    }
    let mut lines = vec![
        format!("# So sánh quét NASANI · {}", diff["project"].as_str().unwrap_or("")),
        String::new(),
        format!("- Lần quét gốc: `{}`", diff["baseScanId"].as_str().unwrap_or("")),
        format!("- Lần quét đích: `{}`", diff["targetScanId"].as_str().unwrap_or("")),
        format!("- Chênh lệch điểm: **{}**", diff["scoreDelta"].as_i64().unwrap_or(0)),
        format!("- Lỗi mới: **{}**", diff["summary"]["new"].as_u64().unwrap_or(0)),
        format!("- Còn tồn tại: **{}**", diff["summary"]["persisting"].as_u64().unwrap_or(0)),
        format!("- Đã hết: **{}**", diff["summary"]["resolved"].as_u64().unwrap_or(0)),
        format!("- Chưa kiểm tra được: **{}**", diff["summary"]["unchecked"].as_u64().unwrap_or(0)),
        String::new(),
    ];
    for (key, title) in [
        ("new", "Lỗi mới phát sinh"),
        ("persisting", "Lỗi còn tồn tại"),
        ("unchecked", "Chưa kiểm tra được"),
        ("resolved", "Lỗi đã hết"),
    ] {
        if let Some(items) = diff.get(key).and_then(|v| v.as_array()) {
            if !items.is_empty() {
                lines.push(format!("## {}", title));
                for it in items {
                    let extra = it["uncheckedReason"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!(" — {}", s))
                        .unwrap_or_default();
                    lines.push(format!(
                        "- [{}] `{}`: {}{}",
                        it["severity"].as_str().unwrap_or("warn").to_ascii_uppercase(),
                        it["code"].as_str().unwrap_or(""),
                        it["message"].as_str().unwrap_or(""),
                        extra
                    ));
                }
                lines.push(String::new());
            }
        }
    }
    sanitize_secret_text(&lines.join("\n"))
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
            repair_namespace_string("NASANICOREModelsWebhookModel"),
            r"\NASANICORE\Models\WebhookModel"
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
            "<?php return ['logo' => ['kind' => 'static'], 'slider' => ['kind' => 'album'], 'favicon' => ['images_photo' => true]];",
        )
        .unwrap();
        let kinds = parse_photo_kinds(tmp.path());
        assert_eq!(kinds.get("logo").map(|s| s.as_str()), Some("static"));
        assert_eq!(kinds.get("slider").map(|s| s.as_str()), Some("album"));
        assert_eq!(kinds.get("favicon").map(|s| s.as_str()), Some("static"));
    }

    #[test]
    fn locks_upload_cleanup_when_db_coverage_incomplete() {
        let tmp = tempfile::tempdir().unwrap();
        let res = clean_unused_uploads(tmp.path(), &["a.jpg".into()], true, "DB offline");
        assert!(res.is_err());
    }
}
