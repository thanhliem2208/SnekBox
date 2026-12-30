use crate::atomic::{read_json_strict, write_json_atomic};
use crate::paths::{LayoutMode, WorkspacePaths};
use snekbox_config::Settings;
use snekbox_core::validation::strip_windows_path_prefix;
use snekbox_core::{
    normalize_site_name, valid_domain_label, valid_site_name, SnekBoxError, Result,
    ServiceManifest, SiteRecord,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const ALLOWED_SITE_KEYS: &[&str] = &[
    "name",
    "path",
    "php",
    "docroot",
    "https",
    "enabled",
    "tag",
    "color",
    "note",
    "archived",
    "lastOpenedAt",
    "dbName",
    "deployProfileId",
];

#[derive(Debug, Default, Clone)]
pub struct EnvInfo {
    pub db_database: String,
    pub app_url: String,
    pub site_path: String,
    pub environment: String,
    pub has_env: bool,
}

pub fn inside_dir(parent: &Path, target: &Path) -> bool {
    let Ok(p) = fs::canonicalize(parent) else {
        return false;
    };
    let Ok(t) = fs::canonicalize(target) else {
        return false;
    };
    let ps = p.to_string_lossy().to_ascii_lowercase();
    let ts = t.to_string_lossy().to_ascii_lowercase();
    if ts == ps {
        return true;
    }
    let sep = std::path::MAIN_SEPARATOR;
    let prefix = if ps.ends_with(sep) {
        ps
    } else {
        format!("{}{}", ps, sep)
    };
    ts.starts_with(&prefix)
}

pub fn resolve_site_directory(www: &Path, value_path: &str) -> Result<PathBuf> {
    let path = strip_windows_path_prefix(value_path.trim());
    let trimmed = path.as_ref();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| (c as u32) < 0x20 || matches!(c, '"' | '<' | '>' | '|' | '?' | '*'))
    {
        return Err(SnekBoxError::Validation(
            "Đường dẫn thư mục site không hợp lệ.".into(),
        ));
    }
    let candidate = Path::new(trimmed);
    let is_abs = candidate.is_absolute();
    let target = if is_abs {
        candidate.to_path_buf()
    } else {
        www.join(candidate)
    };
    if !target.exists() || !target.is_dir() {
        return Err(SnekBoxError::NotFound(format!(
            "Thư mục site không tồn tại: {}",
            trimmed
        )));
    }
    if !is_abs && !inside_dir(www, &target) {
        return Err(SnekBoxError::Security(
            "Đường dẫn tương đối của site phải nằm trong www.".into(),
        ));
    }
    Ok(fs::canonicalize(&target).unwrap_or(target))
}

pub fn format_stored_path(www: &Path, directory: &Path) -> String {
    if www.exists() && inside_dir(www, directory) {
        if let (Ok(pw), Ok(pd)) = (fs::canonicalize(www), fs::canonicalize(directory)) {
            if let Ok(rel) = pd.strip_prefix(&pw) {
                let s = rel.to_string_lossy().replace('\\', "/");
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    strip_windows_path_prefix(&directory.to_string_lossy()).into_owned()
}

pub fn is_nasani_project(dir: &Path) -> bool {
    let config_dir = dir.join("config");
    if let Ok(entries) = fs::read_dir(&config_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("type-") && name.ends_with(".php") && entry.path().is_file() {
                return true;
            }
        }
    }
    let app_cfg = config_dir.join("app.php");
    if let Ok(content) = fs::read_to_string(app_cfg) {
        let lower = content.to_ascii_lowercase();
        if lower.contains("nasanicore") || lower.contains("nasani") {
            return true;
        }
    }
    false
}

pub fn detect_env_info(dir: &Path) -> EnvInfo {
    let mut info = EnvInfo::default();
    let env_file = dir.join(".env");
    if !env_file.exists() {
        return info;
    }
    info.has_env = true;
    let Ok(raw) = fs::read_to_string(env_file) else {
        return info;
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
        let mut val = v.trim();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = &val[1..val.len() - 1];
        }
        match key {
            "DB_DATABASE" => info.db_database = val.to_string(),
            "APP_URL" => info.app_url = val.to_string(),
            "SITE_PATH" => info.site_path = val.to_string(),
            "ENVIRONMENT" | "APP_ENV" => info.environment = val.to_string(),
            _ => {}
        }
    }
    info
}

fn detect_group(www: &Path, directory: &Path) -> String {
    if !www.exists() || !directory.exists() || !inside_dir(www, directory) {
        return "external".into();
    }
    if let (Ok(pw), Ok(pd)) = (fs::canonicalize(www), fs::canonicalize(directory)) {
        if let Ok(rel) = pd.strip_prefix(&pw) {
            let parts: Vec<_> = rel.components().collect();
            if parts.len() >= 2 {
                return parts[0].as_os_str().to_string_lossy().into_owned();
            }
        }
    }
    "root".into()
}

pub fn resolve_docroot(directory: &Path, value: &str) -> Result<PathBuf> {
    if value
        .chars()
        .any(|c| (c as u32) < 0x20 || matches!(c, '"' | '<' | '>'))
        || Path::new(value).is_absolute()
    {
        return Err(SnekBoxError::Validation(
            "Document root phải là thư mục con tương đối của site.".into(),
        ));
    }
    let target = if value.is_empty() || value == "." {
        directory.to_path_buf()
    } else {
        directory.join(value)
    };
    if !target.exists() || !target.is_dir() || !inside_dir(directory, &target) {
        return Err(SnekBoxError::Validation(
            "Document root không tồn tại hoặc nằm ngoài thư mục site.".into(),
        ));
    }
    Ok(target)
}

fn build_base_site(name: &str, directory: &Path, tld: &str) -> SiteRecord {
    let public_dir = directory.join("public");
    let docroot = if public_dir.join("index.php").exists() {
        public_dir
    } else {
        directory.to_path_buf()
    };
    let site_type = if is_nasani_project(directory) {
        "nasani"
    } else if directory.join("artisan").exists() {
        "laravel"
    } else if directory.join("wp-config.php").exists() || directory.join("wp-load.php").exists() {
        "wordpress"
    } else {
        "php"
    };
    let admin_path = match site_type {
        "wordpress" => "/wp-admin",
        "nasani" | "laravel" => "/admin",
        _ => "",
    };
    SiteRecord {
        name: name.to_string(),
        host: format!("{}.{}", name, tld),
        directory: directory.display().to_string(),
        docroot: docroot.display().to_string(),
        site_type: site_type.to_string(),
        admin_path: admin_path.to_string(),
        enabled: true,
        has_git: directory.join(".git").exists(),
        ..SiteRecord::default()
    }
}

pub fn scan_sites(www: &Path, tld: &str) -> Result<Vec<SiteRecord>> {
    crate::performance::record(|metrics| metrics.site_scans += 1);
    if !www.exists() {
        return Ok(Vec::new());
    }
    if !valid_domain_label(tld) {
        return Err(SnekBoxError::Validation("Đuôi domain không hợp lệ.".into()));
    }
    let mut dirs = Vec::new();
    for entry in fs::read_dir(www)? {
        let Ok(entry) = entry else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let raw_name = entry.file_name().to_string_lossy().into_owned();
        if raw_name.starts_with('.') {
            continue;
        }
        let full = entry.path();
        if inside_dir(www, &full) {
            dirs.push((raw_name, full));
        }
    }
    let mut by_name: BTreeMap<String, SiteRecord> = BTreeMap::new();
    for (raw, full) in &dirs {
        if valid_site_name(raw) {
            by_name.insert(raw.clone(), build_base_site(raw, full, tld));
        }
    }
    for (raw, full) in &dirs {
        if valid_site_name(raw) {
            continue;
        }
        let norm = normalize_site_name(raw);
        if valid_site_name(&norm) && !by_name.contains_key(&norm) {
            by_name.insert(norm.clone(), build_base_site(&norm, full, tld));
        }
    }
    Ok(by_name.into_values().collect())
}

fn read_configured_map(paths: &WorkspacePaths) -> Result<BTreeMap<String, Value>> {
    if paths.layout == LayoutMode::V1 {
        let file = paths.sites_file();
        if !file.exists() {
            return Ok(BTreeMap::new());
        }
        let value: Value = read_json_strict(&file)?;
        let obj = value
            .as_object()
            .ok_or_else(|| SnekBoxError::Validation("Cấu hình sites.json phải là object.".into()))?;
        return Ok(obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    let dir = paths.sites_config_dir();
    if !dir.exists() {
        return Ok(BTreeMap::new());
    }
    let mut map = BTreeMap::new();
    for entry in fs::read_dir(&dir)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let val: Value = read_json_strict(&path)?;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let id = val
            .get("id")
            .and_then(|v| v.as_str())
            .or_else(|| val.get("name").and_then(|v| v.as_str()))
            .unwrap_or(&stem)
            .to_string();
        if valid_site_name(&id) {
            map.insert(id, val);
        }
    }
    Ok(map)
}

fn write_site_entry(paths: &WorkspacePaths, name: &str, entry: &Value) -> Result<()> {
    if paths.layout == LayoutMode::V1 {
        let file = paths.sites_file();
        let mut map = read_configured_map(paths)?;
        map.insert(name.to_string(), entry.clone());
        let obj: Map<String, Value> = map.into_iter().collect();
        write_json_atomic(&file, &Value::Object(obj), true)?;
        return Ok(());
    }
    let file = paths.site_config_file(name);
    let mut cloned = entry.clone();
    if let Some(obj) = cloned.as_object_mut() {
        obj.entry("id".to_string())
            .or_insert_with(|| Value::String(name.to_string()));
    }
    write_json_atomic(&file, &cloned, true)?;
    Ok(())
}

fn delete_site_entry(paths: &WorkspacePaths, name: &str) -> Result<()> {
    if paths.layout == LayoutMode::V1 {
        let file = paths.sites_file();
        let mut map = read_configured_map(paths)?;
        if map.remove(name).is_some() {
            let obj: Map<String, Value> = map.into_iter().collect();
            write_json_atomic(&file, &Value::Object(obj), true)?;
        }
        return Ok(());
    }
    let file = paths.site_config_file(name);
    if file.exists() {
        fs::remove_file(file)?;
    }
    Ok(())
}

pub fn load_sites(paths: &WorkspacePaths, settings: &Settings) -> Result<Vec<SiteRecord>> {
    if !valid_domain_label(&settings.tld) {
        return Err(SnekBoxError::Validation("Đuôi domain không hợp lệ.".into()));
    }
    let configured = read_configured_map(paths)?;
    let mut by_name: BTreeMap<String, SiteRecord> = scan_sites(&paths.www, &settings.tld)?
        .into_iter()
        .map(|s| (s.name.clone(), s))
        .collect();

    for (name, val) in &configured {
        if !valid_site_name(name) {
            continue;
        }
        if let Some(raw_path) = val.get("path").and_then(|v| v.as_str()) {
            let stripped = raw_path
                .strip_prefix("www/")
                .or_else(|| raw_path.strip_prefix("www\\"))
                .unwrap_or(raw_path);
            if !stripped.trim().is_empty() {
                if let Ok(dir) = resolve_site_directory(&paths.www, stripped) {
                    by_name.insert(name.clone(), build_base_site(name, &dir, &settings.tld));
                }
            }
        }
    }

    let mut out = Vec::with_capacity(by_name.len());
    for (name, mut site) in by_name {
        let cfg = configured.get(&name).and_then(|v| v.as_object());
        let php_override = cfg
            .and_then(|c| c.get("php"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let docroot_override = cfg
            .and_then(|c| c.get("docroot").or_else(|| c.get("documentRoot")))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let path_override = cfg
            .and_then(|c| c.get("path"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let https = cfg
            .and_then(|c| c.get("https").or_else(|| c.get("ssl")))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let enabled = cfg
            .and_then(|c| c.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let tag = cfg
            .and_then(|c| c.get("tag"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let color = cfg
            .and_then(|c| c.get("color"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let note = cfg
            .and_then(|c| c.get("note"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let archived = cfg
            .and_then(|c| c.get("archived"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let last_opened_at = cfg
            .and_then(|c| c.get("lastOpenedAt"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let deploy_profile_id = cfg
            .and_then(|c| c.get("deployProfileId"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cfg_db_name = cfg
            .and_then(|c| {
                c.get("dbName").and_then(|v| v.as_str()).or_else(|| {
                    c.get("database")
                        .and_then(|d| d.get("name"))
                        .and_then(|v| v.as_str())
                })
            })
            .unwrap_or("")
            .to_string();

        let dir_path = PathBuf::from(&site.directory);
        let env_info = detect_env_info(&dir_path);

        let effective_php = if php_override.is_empty() {
            settings.php_runtime.clone()
        } else {
            php_override.clone()
        };

        let resolved_docroot = if !docroot_override.is_empty() {
            resolve_docroot(&dir_path, &docroot_override)
                .unwrap_or_else(|_| PathBuf::from(&site.docroot))
        } else {
            PathBuf::from(&site.docroot)
        };

        site.php = effective_php;
        site.php_override = php_override;
        site.docroot_override = docroot_override;
        site.path_override = path_override;
        site.https = https;
        site.enabled = enabled;
        site.tag = tag;
        site.color = color;
        site.note = note;
        site.archived = archived;
        site.last_opened_at = last_opened_at;
        site.deploy_profile_id = deploy_profile_id;
        site.detected_db = env_info.db_database.clone();
        site.db_name = if !cfg_db_name.is_empty() {
            cfg_db_name
        } else {
            env_info.db_database
        };
        site.has_env = env_info.has_env;
        site.app_url = env_info.app_url;
        site.group = detect_group(&paths.www, &dir_path);
        site.docroot = resolved_docroot.display().to_string();
        out.push(site);
    }

    Ok(out)
}

pub fn apply_https(sites: Vec<SiteRecord>, settings: &Settings) -> Vec<SiteRecord> {
    sites
        .into_iter()
        .map(|mut s| {
            s.https = settings.https_all_sites || s.https;
            s
        })
        .collect()
}

pub fn set_site(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    value: &Value,
) -> Result<Vec<SiteRecord>> {
    set_site_with_previous(paths, settings, services, value).map(|(sites, _)| sites)
}

pub fn set_site_with_previous(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    value: &Value,
) -> Result<(Vec<SiteRecord>, Option<Value>)> {
    let obj = value
        .as_object()
        .ok_or_else(|| SnekBoxError::Validation("Cấu hình site không hợp lệ.".into()))?;
    for key in obj.keys() {
        if !ALLOWED_SITE_KEYS.contains(&key.as_str()) {
            return Err(SnekBoxError::Validation(format!(
                "Trường cấu hình site không hợp lệ: {}",
                key
            )));
        }
    }
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !valid_site_name(&name) {
        return Err(SnekBoxError::Validation("Tên site không hợp lệ.".into()));
    }

    let existing = load_sites(paths, settings)?
        .into_iter()
        .find(|s| s.name == name);

    let custom_dir = if let Some(raw_p) = obj.get("path").and_then(|v| v.as_str()) {
        if raw_p.trim().is_empty() {
            None
        } else {
            Some(resolve_site_directory(&paths.www, raw_p)?)
        }
    } else {
        None
    };

    let site_dir = if let Some(ref d) = custom_dir {
        d.clone()
    } else if let Some(ref ex) = existing {
        PathBuf::from(&ex.directory)
    } else {
        return Err(SnekBoxError::NotFound("Không tìm thấy site trong www/.".into()));
    };

    if let Some(php_val) = obj.get("php").and_then(|v| v.as_str()) {
        if !php_val.is_empty() {
            let valid = services.get(php_val).map(|m| m.is_php()).unwrap_or(false);
            if !valid {
                return Err(SnekBoxError::Validation("Chọn PHP đã đăng ký.".into()));
            }
        }
    }
    if let Some(dr) = obj.get("docroot").and_then(|v| v.as_str()) {
        resolve_docroot(&site_dir, dr)?;
    }

    let previous = read_configured_map(paths)?.remove(&name);
    let mut next_obj = previous.as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if obj.contains_key("path") {
        if let Some(d) = custom_dir {
            next_obj.insert(
                "path".into(),
                Value::String(format_stored_path(&paths.www, &d)),
            );
        } else {
            next_obj.remove("path");
        }
    }

    for key in [
        "php",
        "docroot",
        "tag",
        "color",
        "note",
        "lastOpenedAt",
        "dbName",
        "deployProfileId",
    ] {
        if let Some(v) = obj.get(key) {
            let s = v.as_str().unwrap_or("");
            if !s.is_empty() {
                let limit = if key == "note" { 1000 } else { 256 };
                let truncated: String = s.chars().take(limit).collect();
                next_obj.insert(key.to_string(), Value::String(truncated));
            } else {
                next_obj.remove(key);
            }
        }
    }

    for key in ["https", "enabled", "archived"] {
        if let Some(v) = obj.get(key) {
            let b = v
                .as_bool()
                .ok_or_else(|| SnekBoxError::Validation(format!("{} phải là boolean.", key)))?;
            next_obj.insert(key.to_string(), Value::Bool(b));
        }
    }

    write_site_entry(paths, &name, &Value::Object(next_obj))?;
    let sites = load_sites(paths, settings).inspect_err(|_| {
        let _ = restore_site_config(paths, &name, previous.as_ref());
    })?;
    Ok((sites, previous))
}

pub fn restore_site_config(paths: &WorkspacePaths, name: &str, previous: Option<&Value>) -> Result<()> {
    if !valid_site_name(name) {
        return Err(SnekBoxError::Validation("Tên site không hợp lệ.".into()));
    }
    match previous {
        Some(entry) => write_site_entry(paths, name, entry),
        None => delete_site_entry(paths, name),
    }
}

pub fn remove_site(paths: &WorkspacePaths, settings: &Settings, name: &str) -> Result<Vec<SiteRecord>> {
    if !valid_site_name(name) {
        return Err(SnekBoxError::Validation("Tên site không hợp lệ.".into()));
    }
    delete_site_entry(paths, name)?;
    load_sites(paths, settings)
}

pub fn create_site(www: &Path, value: &Value) -> Result<(String, PathBuf)> {
    let raw_name = value
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !valid_site_name(&raw_name) {
        return Err(SnekBoxError::Validation(
            "Tên site chỉ gồm chữ thường, số và dấu gạch ngang.".into(),
        ));
    }
    let parent_dir = if let Some(pp) = value.get("parentPath").and_then(|v| v.as_str()) {
        if !pp.trim().is_empty() {
            resolve_site_directory(www, pp)?
        } else {
            www.to_path_buf()
        }
    } else {
        www.to_path_buf()
    };
    fs::create_dir_all(&parent_dir)?;
    let directory = parent_dir.join(&raw_name);
    if directory.exists() {
        return Err(SnekBoxError::Conflict("Thư mục site đã tồn tại.".into()));
    }

    if let Some(source_site) = value.get("sourceSite").and_then(|v| v.as_str()) {
        let src_name = source_site.trim().to_ascii_lowercase();
        if !valid_site_name(&src_name) {
            return Err(SnekBoxError::Validation("Site mẫu không hợp lệ.".into()));
        }
        let src_dir = if let Some(sd) = value.get("sourceDir").and_then(|v| v.as_str()) {
            resolve_site_directory(www, sd)?
        } else {
            let p = www.join(&src_name);
            if !p.exists() || !inside_dir(www, &p) {
                return Err(SnekBoxError::NotFound(
                    "Không tìm thấy site mẫu trong www.".into(),
                ));
            }
            p
        };
        copy_dir_recursive(&src_dir, &directory)?;
        return Ok((raw_name, directory));
    }

    let use_public = value.get("template").and_then(|v| v.as_str()) == Some("public");
    let docroot = if use_public {
        directory.join("public")
    } else {
        directory.clone()
    };
    fs::create_dir_all(&docroot)?;
    let php = format!(
        "<?php\nheader('Content-Type: text/html; charset=utf-8');\necho '<h1>{}</h1><p>PHP ' . PHP_VERSION . '</p>';\n",
        raw_name
    );
    fs::write(docroot.join("index.php"), php)?;
    Ok((raw_name, directory))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if ft.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub fn clear_site_cache(directory: &Path) -> Result<(usize, usize)> {
    if !directory.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy thư mục site.".into()));
    }
    let cache_dirs = [
        PathBuf::from("thumbs"),
        PathBuf::from("caches"),
        PathBuf::from("cache"),
        PathBuf::from("storage").join("framework").join("views"),
    ];
    let mut cleared_dirs = 0usize;
    let mut removed_files = 0usize;
    for rel in cache_dirs {
        let full = directory.join(rel);
        if !full.exists() || !full.is_dir() {
            continue;
        }
        cleared_dirs += 1;
        for entry in fs::read_dir(&full)? {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(name.as_str(), ".gitkeep" | ".htaccess" | "index.html") {
                continue;
            }
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else { continue };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                let _ = fs::remove_dir_all(&p);
                removed_files += 1;
            } else if meta.is_file() {
                let _ = fs::remove_file(&p);
                removed_files += 1;
            }
        }
    }
    Ok((cleared_dirs, removed_files))
}
