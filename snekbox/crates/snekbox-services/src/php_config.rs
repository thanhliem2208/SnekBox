use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::Utc;
use snekbox_config::{RegistryData, Settings};
use snekbox_core::{
    render_template, EditableConfigData, EditableConfigSaved, SnekBoxError, PhpExtensionInfo,
    Result,
};
use snekbox_storage::{load_sites, write_text_atomic, WorkspacePaths};
use rand::RngCore;
use regex::Regex;
use serde_json::json;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;

pub fn list_php_extensions(php_dir: &Path) -> Result<Vec<PhpExtensionInfo>> {
    if !php_dir.exists() {
        return Err(SnekBoxError::NotFound(
            "Không tìm thấy thư mục PHP runtime.".into(),
        ));
    }
    let ini_path = php_dir.join("php.ini");
    let ext_dir = php_dir.join("ext");
    let ini_text = fs::read_to_string(&ini_path).unwrap_or_default();
    static EXT_LINE_RE: OnceLock<Regex> = OnceLock::new();
    let re = EXT_LINE_RE
        .get_or_init(|| Regex::new(r#"(?i)^\s*(?:zend_)?extension\s*=\s*"?([^";\r\n]+)"?"#).unwrap());

    let mut enabled_set: HashSet<String> = HashSet::new();
    for line in ini_text.lines() {
        if let Some(caps) = re.captures(line) {
            let raw = caps[1]
                .trim()
                .to_ascii_lowercase()
                .trim_start_matches("php_")
                .trim_end_matches(".dll")
                .to_string();
            if !raw.is_empty() {
                enabled_set.insert(raw);
            }
        }
    }

    let mut result = Vec::new();
    let mut seen = HashSet::new();
    if ext_dir.exists() {
        if let Ok(entries) = fs::read_dir(&ext_dir) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else { continue };
                if !ft.is_file() {
                    continue;
                }
                let dll = entry.file_name().to_string_lossy().into_owned();
                let lower = dll.to_ascii_lowercase();
                if !lower.starts_with("php_") || !lower.ends_with(".dll") {
                    continue;
                }
                let name = lower
                    .trim_start_matches("php_")
                    .trim_end_matches(".dll")
                    .to_string();
                seen.insert(name.clone());
                result.push(PhpExtensionInfo {
                    enabled: enabled_set.contains(&name),
                    name,
                    dll,
                    installed: true,
                });
            }
        }
    }

    for name in enabled_set {
        if seen.contains(&name) {
            continue;
        }
        result.push(PhpExtensionInfo {
            dll: format!("php_{}.dll", name),
            name,
            enabled: true,
            installed: false,
        });
    }

    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}

pub fn set_php_extension(
    php_dir: &Path,
    ext_name: &str,
    enabled: bool,
) -> Result<Vec<PhpExtensionInfo>> {
    let clean = ext_name
        .trim()
        .to_ascii_lowercase()
        .trim_start_matches("php_")
        .trim_end_matches(".dll")
        .to_string();
    static NAME_RE: OnceLock<Regex> = OnceLock::new();
    let name_re = NAME_RE.get_or_init(|| Regex::new(r"^[a-z0-9_]+$").unwrap());
    if !name_re.is_match(&clean) {
        return Err(SnekBoxError::Validation("Tên extension không hợp lệ.".into()));
    }
    let ini_path = php_dir.join("php.ini");
    if !ini_path.exists() {
        return Err(SnekBoxError::NotFound(
            "Chưa tìm thấy file php.ini cho runtime này.".into(),
        ));
    }
    let original = fs::read_to_string(&ini_path)?;
    let bak_path = php_dir.join("php.ini.bak");
    fs::write(&bak_path, original.as_bytes())?;
    let eol = if original.contains("\r\n") { "\r\n" } else { "\n" };

    let active_re = Regex::new(&format!(
        r#"(?i)^\s*extension\s*=\s*"?(?:php_)?{}(?:\.dll)?"?\s*$"#,
        regex::escape(&clean)
    ))
    .map_err(|e| SnekBoxError::Other(e.to_string()))?;
    let comment_re = Regex::new(&format!(
        r#"(?i)^\s*;+\s*extension\s*=\s*"?(?:php_)?{}(?:\.dll)?"?\s*$"#,
        regex::escape(&clean)
    ))
    .map_err(|e| SnekBoxError::Other(e.to_string()))?;

    let mut touched = false;
    let mut updated: Vec<String> = original
        .lines()
        .map(|line| {
            if enabled && comment_re.is_match(line) {
                touched = true;
                format!("extension={}", clean)
            } else if !enabled && active_re.is_match(line) {
                touched = true;
                format!(";extension={}", clean)
            } else {
                if enabled && active_re.is_match(line) {
                    touched = true;
                }
                line.to_string()
            }
        })
        .collect();

    if !touched && enabled {
        updated.push(format!("extension={}", clean));
    }

    write_text_atomic(&ini_path, &updated.join(eol), false)?;
    list_php_extensions(php_dir)
}

pub fn read_editable_config(key: &str, file_path: &Path) -> Result<EditableConfigData> {
    if !file_path.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy tệp cấu hình.".into()));
    }
    let content = fs::read_to_string(file_path)?;
    let bak_name = format!(
        "{}.bak",
        file_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    let has_backup = file_path.with_file_name(bak_name).exists();
    Ok(EditableConfigData {
        key: key.to_string(),
        path: file_path.display().to_string(),
        content,
        has_backup,
    })
}

pub fn write_editable_config(file_path: &Path, content: &str) -> Result<EditableConfigSaved> {
    let bytes = content.len();
    write_text_atomic(file_path, content, true)?;
    Ok(EditableConfigSaved {
        path: file_path.display().to_string(),
        saved_at: Utc::now().to_rfc3339(),
        bytes,
    })
}

pub fn prepare_phpmyadmin(paths: &WorkspacePaths, settings: &Settings) -> Result<()> {
    let pma_index = paths.bin.join("phpmyadmin").join("index.php");
    if !pma_index.exists() {
        return Ok(());
    }
    let temp_dir = paths.phpmyadmin_tmp_dir();
    fs::create_dir_all(&temp_dir)?;
    let secret_file = paths.phpmyadmin_secret_file();
    if let Some(parent) = secret_file.parent() {
        fs::create_dir_all(parent)?;
    }
    if !secret_file.exists() {
        let mut raw = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut raw);
        let encoded = STANDARD.encode(raw);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&secret_file)?;
        f.write_all(encoded.as_bytes())?;
    }
    let pma_secret = fs::read_to_string(&secret_file)?.trim().to_string();
    static SECRET_RE: OnceLock<Regex> = OnceLock::new();
    let re = SECRET_RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9+/]{32}$").unwrap());
    if !re.is_match(&pma_secret) {
        return Err(SnekBoxError::Validation(
            "Secret phpMyAdmin không hợp lệ.".into(),
        ));
    }
    let pma_temp = temp_dir
        .display()
        .to_string()
        .replace('\\', "/")
        .replace('\'', "\\'");
    let tpl_path = paths.templates.join("pma.config.tpl");
    if !tpl_path.exists() {
        return Ok(());
    }
    let tpl = fs::read_to_string(&tpl_path)?;
    let rendered = render_template(
        &tpl,
        &json!({
            "mysqlPort": settings.mysql_port,
            "pmaTemp": pma_temp,
            "pmaSecret": pma_secret
        }),
    );
    let target = paths.bin.join("phpmyadmin").join("config.inc.php");
    write_text_atomic(&target, &rendered, false)?;
    Ok(())
}

pub fn ensure_apache_deps(
    paths: &WorkspacePaths,
    settings: &Settings,
    registry: &RegistryData,
) -> Result<()> {
    let fcgid_path = paths.bin.join("mod_fcgid").join("mod_fcgid.so");
    if !fcgid_path.exists() {
        return Err(SnekBoxError::NotFound(
            "Thiếu mod_fcgid (bin/mod_fcgid/mod_fcgid.so). Hãy cài mod_fcgid trước khi chạy Apache.".into(),
        ));
    }
    let services = registry.by_id_map();
    let php_base = paths.bin.join("php");
    fs::create_dir_all(&php_base)?;

    let active_php = services.get(&settings.php_runtime);
    let active_php_dir = active_php
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| paths.root.join(d))
        .unwrap_or_else(|| php_base.join(&settings.php_runtime));
    if !active_php_dir.join("php-cgi.exe").exists() {
        return Err(SnekBoxError::NotFound(format!(
            "Chưa cài {}. Hãy cài {} trong mục Dịch vụ.",
            settings.php_runtime, settings.php_runtime
        )));
    }

    let configured_sites = load_sites(paths, settings)?;
    for site in configured_sites.iter().filter(|s| s.enabled) {
        let Some(rt) = services.get(&site.php) else {
            return Err(SnekBoxError::NotFound(format!(
                "Site \"{}\" đang chọn PHP \"{}\" chưa được đăng ký.",
                site.name, site.php
            )));
        };
        let exe_dir = rt
            .install_dir
            .as_deref()
            .map(|d| paths.root.join(d))
            .unwrap_or_else(|| php_base.join(&site.php));
        if !rt.is_php() || !exe_dir.join("php-cgi.exe").exists() {
            return Err(SnekBoxError::NotFound(format!(
                "Site \"{}\" đang chọn PHP \"{}\" chưa được cài đặt hoặc thiếu php-cgi.exe.",
                site.name, site.php
            )));
        }
    }

    fs::create_dir_all(paths.runtime.join("php-sessions"))?;
    fs::create_dir_all(paths.runtime.join("php-tmp"))?;

    let required_exts = [
        "curl", "fileinfo", "gd", "intl", "mbstring", "mysqli", "openssl", "pdo_mysql", "zip",
    ];
    let tpl_path = paths.templates.join("php.ini.tpl");
    for rt in registry.list_by_kind("php") {
        let php_dir = rt
            .install_dir
            .as_deref()
            .map(|d| paths.root.join(d))
            .unwrap_or_else(|| php_base.join(&rt.id));
        if !php_dir.join("php-cgi.exe").exists() {
            continue;
        }
        let sessions_dir = paths.php_sessions_dir(&rt.id);
        let tmp_dir = paths.php_tmp_dir(&rt.id);
        fs::create_dir_all(&sessions_dir)?;
        fs::create_dir_all(&tmp_dir)?;

        let php_ini = php_dir.join("php.ini");
        if !php_ini.exists() {
            let dev_ini = php_dir.join("php.ini-development");
            let prod_ini = php_dir.join("php.ini-production");
            if dev_ini.exists() {
                fs::copy(&dev_ini, &php_ini)?;
            } else if prod_ini.exists() {
                fs::copy(&prod_ini, &php_ini)?;
            } else if tpl_path.exists() {
                let tpl = fs::read_to_string(&tpl_path)?;
                let vars = json!({
                    "root": paths.root.display().to_string(),
                    "bin": paths.bin.display().to_string(),
                    "data": paths.data.display().to_string(),
                    "runtime": paths.runtime.display().to_string(),
                    "logs": paths.logs.display().to_string(),
                    "www": paths.www.display().to_string(),
                    "phpRuntime": rt.id,
                    "apachePort": settings.apache_port,
                    "apacheSslPort": settings.apache_ssl_port,
                    "mysqlPort": settings.mysql_port,
                });
                write_text_atomic(&php_ini, &render_template(&tpl, &vars), false)?;
            } else {
                continue;
            }
        }

        let ini_text = fs::read_to_string(&php_ini).unwrap_or_default();
        let mut additions = Vec::new();
        let re_cgi = Regex::new(r"(?m)^\s*cgi\.fix_pathinfo\s*=").unwrap();
        let re_sess = Regex::new(r"(?m)^\s*session\.save_path\s*=").unwrap();
        let re_up = Regex::new(r"(?m)^\s*upload_tmp_dir\s*=").unwrap();
        let re_ext_dir = Regex::new(r"(?m)^\s*extension_dir\s*=").unwrap();

        if !re_cgi.is_match(&ini_text) {
            additions.push("cgi.fix_pathinfo=1".to_string());
        }
        if !re_sess.is_match(&ini_text) {
            additions.push(format!(
                "session.save_path=\"{}\"",
                sessions_dir.display().to_string().replace('\\', "/")
            ));
        }
        if !re_up.is_match(&ini_text) {
            additions.push(format!(
                "upload_tmp_dir=\"{}\"",
                tmp_dir.display().to_string().replace('\\', "/")
            ));
        }
        if !re_ext_dir.is_match(&ini_text) {
            additions.push("extension_dir=\"ext\"".to_string());
        }
        for ext in required_exts {
            let re_ext = Regex::new(&format!(r"(?m)^\s*extension\s*=\s*{}\b", ext)).unwrap();
            if !re_ext.is_match(&ini_text)
                && php_dir.join("ext").join(format!("php_{}.dll", ext)).exists()
            {
                additions.push(format!("extension={}", ext));
            }
        }
        if !additions.is_empty() {
            let mut f = OpenOptions::new().append(true).open(&php_ini)?;
            writeln!(f, "\n{}", additions.join("\n"))?;
        }
    }
    Ok(())
}

pub fn discover_mysql_versions(bin_dir: &Path) -> Vec<String> {
    let mysql_root = bin_dir.join("mysql");
    if !mysql_root.exists() {
        return vec!["mysql84".to_string()];
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9._-]+$").unwrap());
    let mut found = Vec::new();
    if let Ok(entries) = fs::read_dir(&mysql_root) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains("..") || !re.is_match(&name) {
                continue;
            }
            let p = entry.path();
            if p.join("bin").join("mysqld.exe").exists() || p.join("mysqld.exe").exists() {
                found.push(name);
            }
        }
    }
    found.sort();
    if found.is_empty() {
        vec!["mysql84".to_string()]
    } else {
        found
    }
}

pub fn discover_node_versions(bin_dir: &Path) -> Vec<String> {
    let node_root = bin_dir.join("nodejs");
    if !node_root.exists() {
        return vec!["node22".to_string()];
    }
    let mut found = Vec::new();
    if let Ok(entries) = fs::read_dir(&node_root) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            if entry.path().join("node.exe").exists() {
                found.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    if found.is_empty() {
        vec!["node22".to_string()]
    } else {
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_toggles_php_extensions_with_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let php_dir = tmp.path().join("php84");
        fs::create_dir_all(php_dir.join("ext")).unwrap();
        fs::write(php_dir.join("ext/php_curl.dll"), b"").unwrap();
        fs::write(php_dir.join("ext/php_intl.dll"), b"").unwrap();
        fs::write(php_dir.join("php.ini"), ";extension=curl\nextension=intl\n").unwrap();

        let initial = list_php_extensions(&php_dir).unwrap();
        assert_eq!(initial.len(), 2);
        assert!(!initial.iter().find(|e| e.name == "curl").unwrap().enabled);
        assert!(initial.iter().find(|e| e.name == "intl").unwrap().enabled);

        let updated = set_php_extension(&php_dir, "curl", true).unwrap();
        assert!(updated.iter().find(|e| e.name == "curl").unwrap().enabled);
        assert!(php_dir.join("php.ini.bak").exists());

        let disabled = set_php_extension(&php_dir, "intl", false).unwrap();
        assert!(!disabled.iter().find(|e| e.name == "intl").unwrap().enabled);
    }
}
