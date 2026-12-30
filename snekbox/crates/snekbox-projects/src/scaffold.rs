use chrono::{Datelike, Local};
use snekbox_core::{normalize_site_name, SnekBoxError, Result};
use snekbox_database::DatabaseClient;
use snekbox_git::clone_repo;
use snekbox_services::installer::extract_zip_safe;
use rand::RngCore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

const IGNORED_PARENTS: &[&str] = &["toolv2", ".well-known", "node_modules", "vendor"];
const PROJECT_MARKERS: &[&str] = &[
    "index.php",
    "artisan",
    "wp-config.php",
    "wp-load.php",
    "composer.json",
    "package.json",
    ".env",
];

pub fn current_month_folder() -> String {
    let now = Local::now();
    format!("{}t{}", now.year() % 100, now.month())
}

pub fn normalize_project_name(value: &str) -> String {
    let mut folded = String::new();
    for ch in value.nfd() {
        let code = ch as u32;
        if (0x0300..=0x036f).contains(&code) {
            continue;
        }
        match ch {
            'đ' | 'Đ' => folded.push('d'),
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => {
                folded.push(c.to_ascii_lowercase());
            }
            _ => folded.push('_'),
        }
    }
    let mut collapsed = String::new();
    let mut prev_us = false;
    for ch in folded.chars() {
        if ch == '_' {
            if !prev_us && !collapsed.is_empty() {
                collapsed.push('_');
                prev_us = true;
            }
        } else {
            collapsed.push(ch);
            prev_us = false;
        }
    }
    collapsed.trim_matches('_').to_string()
}

pub fn normalize_parent_name(value: &str) -> String {
    let cleaned = normalize_project_name(value.trim());
    if cleaned.is_empty()
        || cleaned == "."
        || cleaned == ".."
        || cleaned.starts_with('.')
        || IGNORED_PARENTS.contains(&cleaned.as_str())
    {
        String::new()
    } else {
        cleaned
    }
}

fn has_project_marker(dir: &Path) -> bool {
    PROJECT_MARKERS.iter().any(|m| dir.join(m).exists())
        || dir.join("public").join("index.php").exists()
}

pub fn list_parents(www: &Path) -> Value {
    let cur = current_month_folder();
    if !www.exists() {
        return json!({ "currentMonth": cur, "parents": [] });
    }
    let mut parents: Vec<String> = fs::read_dir(www)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let ft = e.file_type().ok()?;
            if !ft.is_dir() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || IGNORED_PARENTS.contains(&name.to_ascii_lowercase().as_str()) {
                return None;
            }
            Some(name)
        })
        .collect();
    parents.sort_by(|a, b| {
        if a == &cur {
            std::cmp::Ordering::Less
        } else if b == &cur {
            std::cmp::Ordering::Greater
        } else {
            a.cmp(b)
        }
    });
    json!({ "currentMonth": cur, "parents": parents })
}

pub fn list_sql_samples(sql_samples_dir: &Path) -> Vec<Value> {
    let _ = fs::create_dir_all(sql_samples_dir);
    let mut out: Vec<Value> = fs::read_dir(sql_samples_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_file() {
                return None;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.to_ascii_lowercase().ends_with(".sql") {
                return None;
            }
            Some(json!({
                "name": name,
                "label": name,
                "path": p.display().to_string()
            }))
        })
        .collect();
    out.sort_by(|a, b| {
        let an = a["name"].as_str().unwrap_or("");
        let bn = b["name"].as_str().unwrap_or("");
        let ap = if an.eq_ignore_ascii_case("database_null.sql") { 0 } else { 1 };
        let bp = if bn.eq_ignore_ascii_case("database_null.sql") { 0 } else { 1 };
        ap.cmp(&bp).then_with(|| an.cmp(bn))
    });
    out
}

pub fn list_sources(www: &Path, toolv2_dir: &Path, sql_samples_dir: &Path) -> Value {
    let mut folders = Vec::new();
    let push_folder = |folders: &mut Vec<Value>, id: String, label: String, full: PathBuf| {
        if has_project_marker(&full) {
            folders.push(json!({
                "id": id,
                "label": label,
                "path": full.display().to_string(),
                "hasVendor": full.join("vendor").exists(),
                "hasNodeModules": full.join("node_modules").exists(),
                "hasEnv": full.join(".env").exists() || full.join(".env.example").exists()
            }));
        }
    };
    if www.exists() {
        if let Ok(entries) = fs::read_dir(www) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else { continue };
                if !ft.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || IGNORED_PARENTS.contains(&name.to_ascii_lowercase().as_str()) {
                    continue;
                }
                let full = entry.path();
                if has_project_marker(&full) {
                    push_folder(&mut folders, name.clone(), name, full);
                } else if let Ok(children) = fs::read_dir(&full) {
                    for child in children.flatten() {
                        let Ok(cft) = child.file_type() else { continue };
                        if !cft.is_dir() {
                            continue;
                        }
                        let cname = child.file_name().to_string_lossy().into_owned();
                        if cname.starts_with('.') || IGNORED_PARENTS.contains(&cname.to_ascii_lowercase().as_str()) {
                            continue;
                        }
                        let rel = format!("{}/{}", name, cname);
                        push_folder(&mut folders, rel.clone(), rel, child.path());
                    }
                }
            }
        }
    }
    let priority_rank = |label: &str| -> u8 {
        let low = label.to_ascii_lowercase();
        if low.contains("nasani_85v2") {
            0
        } else if low.contains("nasani_85") {
            1
        } else {
            2
        }
    };
    folders.sort_by(|a, b| {
        let al = a["label"].as_str().unwrap_or("");
        let bl = b["label"].as_str().unwrap_or("");
        priority_rank(al).cmp(&priority_rank(bl)).then_with(|| al.cmp(bl))
    });
    let mut zips = Vec::new();
    if toolv2_dir.exists() {
        if let Ok(entries) = fs::read_dir(toolv2_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.to_ascii_lowercase().ends_with(".zip") {
                        zips.push(json!({ "name": name, "path": p.display().to_string() }));
                    }
                }
            }
        }
    }
    zips.sort_by(|a, b| {
        let an = a["name"].as_str().unwrap_or("");
        let bn = b["name"].as_str().unwrap_or("");
        priority_rank(an).cmp(&priority_rank(bn)).then_with(|| an.cmp(bn))
    });
    let sql_samples = list_sql_samples(sql_samples_dir);
    let default_sql = sql_samples
        .first()
        .and_then(|v| v.get("path"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    json!({
        "folders": folders,
        "zips": zips,
        "sqlSamples": sql_samples,
        "defaultSql": default_sql
    })
}

pub fn random_key() -> String {
    let mut buf = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{:02x}", b)).collect()
}

pub fn read_env_template(source_dir: &str) -> Result<String> {
    if !source_dir.trim().is_empty() {
        let base = Path::new(source_dir);
        for name in [".env", ".env.example"] {
            let p = base.join(name);
            if p.try_exists()? {
                return Ok(fs::read_to_string(p)?);
            }
        }
    }
    Ok("ENVIRONMENT=dev\nCACHE_CSS=false\nCACHE_JS=false\nRANDOMKEY=\nSITE_PATH=/\nAPP_URL=\"http://localhost${SITE_PATH}\"\nAPP_TIMEZONE=Asia/Ho_Chi_Minh\nDB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3306\nDB_DATABASE=\nDB_USERNAME=root\nDB_PASSWORD=\n".into())
}

pub fn normalize_env_vars(vars: &HashMap<String, String>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in vars {
        let mapped = match k.as_str() {
            "randomKey" => "RANDOMKEY",
            "sitePath" => "SITE_PATH",
            "appUrl" => "APP_URL",
            "dbHost" => "DB_HOST",
            "dbPort" => "DB_PORT",
            "dbDatabase" => "DB_DATABASE",
            "dbUsername" => "DB_USERNAME",
            "dbPassword" => "DB_PASSWORD",
            other => other,
        };
        let val = if mapped == "APP_URL" && !v.starts_with('"') && !v.is_empty() {
            format!("\"{}\"", v.trim_matches('"'))
        } else {
            v.clone()
        };
        out.insert(mapped.to_string(), val);
    }
    out
}

pub fn render_env(template: &str, vars: &HashMap<String, String>) -> String {
    let normalized = normalize_env_vars(vars);
    let assignments = regex::Regex::new(concat!(
        r"(?m)^\x{feff}?[ \t]*(?:export[ \t]+)?(?P<key>[A-Za-z_][A-Za-z0-9_.-]*)[ \t]*=[ \t]*",
        r#"(?P<value>"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*'|[^\r\n#]*?)"#,
        r"(?P<suffix>[ \t]*(?:#[^\r\n]*)?\r?$)",
    )).expect("valid dotenv assignment pattern");
    let mut output = String::new();
    let mut seen = std::collections::HashSet::new();
    let mut cursor = 0;
    for assignment in assignments.captures_iter(template) {
        let key = assignment.name("key").unwrap().as_str();
        let Some(replacement) = normalized.get(key) else { continue };
        let value = assignment.name("value").unwrap();
        output.push_str(&template[cursor..value.start()]);
        output.push_str(replacement);
        if assignment["suffix"].starts_with('#') {
            output.push(' ');
        }
        cursor = value.end();
        seen.insert(key);
    }
    output.push_str(&template[cursor..]);
    let newline = if template.contains("\r\n") { "\r\n" } else { "\n" };
    let mut missing: Vec<_> = normalized.keys().filter(|k| !seen.contains(k.as_str())).collect();
    missing.sort();
    for key in missing {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push_str(newline);
        }
        output.push_str(key);
        output.push('=');
        output.push_str(&normalized[key]);
        output.push_str(newline);
    }
    output
}

pub fn compute_db_name(parent: &str, folder: &str) -> String {
    let raw = if parent.trim().is_empty() {
        folder.to_string()
    } else {
        format!("{}_{}", parent.trim(), folder)
    };
    let clean: String = raw
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    let trimmed = clean.trim_matches('_').to_string();
    trimmed.chars().take(60).collect()
}

fn find_single_root(dir: &Path) -> PathBuf {
    let Ok(entries) = fs::read_dir(dir) else {
        return dir.to_path_buf();
    };
    let mut files = 0usize;
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type() {
            if ft.is_file() {
                files += 1;
            } else if ft.is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    if files == 0 && dirs.len() == 1 {
        dirs.remove(0)
    } else {
        dir.to_path_buf()
    }
}

pub fn copy_folder(src: &Path, dst: &Path, skip_cache: bool) -> Result<()> {
    fs::create_dir_all(dst)?;
    let skip_names = ["caches", "compiled", "thumbs", "node_modules", "vendor"];
    let empty_dirs = ["caches", "compiled"];
    let junction_dirs = ["node_modules", "vendor"];
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if lower == ".git" {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if ft.is_dir() {
            if skip_cache && skip_names.contains(&lower.as_str()) {
                if empty_dirs.contains(&lower.as_str()) {
                    let _ = fs::create_dir_all(&to);
                } else if junction_dirs.contains(&lower.as_str()) {
                    #[cfg(target_os = "windows")]
                    {
                        let _ = std::process::Command::new("cmd.exe")
                            .args([
                                "/C",
                                "mklink",
                                "/J",
                                &to.display().to_string(),
                                &from.display().to_string(),
                            ])
                            .output();
                    }
                }
                continue;
            }
            copy_folder(&from, &to, skip_cache)?;
        } else if ft.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub fn scaffold_project<F>(
    www: &Path,
    parent: &str,
    project_name: &str,
    source_type: &str,
    source_path: &str,
    git_url: &str,
    speed_mode: &str,
    overwrite: bool,
    overwrite_db: bool,
    env_vars: &HashMap<String, String>,
    db_client: Option<&DatabaseClient>,
    db_name: &str,
    db_mode: &str,
    sql_file: &str,
    clone_from_db: &str,
    tmp_dir: &Path,
    mut on_progress: F,
) -> Result<Value>
where
    F: FnMut(Value),
{
    let folder = normalize_project_name(project_name);
    let site_name = normalize_site_name(project_name);
    if folder.is_empty() || site_name.is_empty() {
        return Err(SnekBoxError::Validation("Tên dự án không hợp lệ.".into()));
    }
    let parent_clean = normalize_parent_name(parent);
    let base_dir = if parent_clean.is_empty() {
        www.to_path_buf()
    } else {
        www.join(&parent_clean)
    };
    fs::create_dir_all(&base_dir)?;
    let dest_dir = base_dir.join(&folder);
    let replacing = dest_dir.try_exists()?;
    if replacing && !overwrite {
        return Err(SnekBoxError::Conflict("Thư mục dự án đã tồn tại.".into()));
    }
    let prepared = base_dir.join(format!(".scaffold-{}", uuid::Uuid::new_v4()));
    if db_mode == "clone" && clone_from_db.trim().eq_ignore_ascii_case(db_name.trim()) {
        return Err(SnekBoxError::Conflict("Database nguồn và đích phải khác nhau.".into()));
    }
    if db_mode == "clone" && clone_from_db.trim().is_empty() {
        return Err(SnekBoxError::Validation("Chưa chọn database nguồn.".into()));
    }
    if !source_path.is_empty() && !matches!(source_type, "zip" | "git") {
        let source = Path::new(source_path).canonicalize()?;
        if base_dir.canonicalize()?.starts_with(&source)
            || (replacing && source.starts_with(dest_dir.canonicalize()?))
        {
            return Err(SnekBoxError::Validation("Thư mục nguồn và đích phải tách biệt.".into()));
        }
    }

    let mut created_db = false;
    let mut env_content = String::new();

    let run_res = (|| -> Result<Option<PathBuf>> {
        on_progress(json!({ "stage": "source", "label": "Đang chuẩn bị mã nguồn…", "percent": 20 }));
        match source_type {
            "zip" => {
                if source_path.trim().is_empty() {
                    return Err(SnekBoxError::Validation("Chưa chọn file ZIP nguồn.".into()));
                }
                let staging = tmp_dir.join(format!("zip-{}", Local::now().timestamp_millis()));
                let _ = fs::create_dir_all(&staging);
                let ex_res = (|| -> Result<()> {
                    extract_zip_safe(Path::new(source_path), &staging)?;
                    let root = find_single_root(&staging);
                    copy_folder(&root, &prepared, false)?;
                    Ok(())
                })();
                let _ = fs::remove_dir_all(&staging);
                ex_res?;
            }
            "git" => {
                clone_repo(git_url, &prepared)?;
            }
            _ => {
                if !source_path.trim().is_empty() {
                    let src = Path::new(source_path);
                    if !src.exists() {
                        return Err(SnekBoxError::NotFound("Không tìm thấy thư mục nguồn.".into()));
                    }
                    copy_folder(src, &prepared, speed_mode != "full")?;
                } else {
                    fs::create_dir_all(&prepared)?;
                    fs::write(
                        prepared.join("index.php"),
                        format!("<?php\necho '<h1>{}</h1><p>PHP ' . PHP_VERSION . '</p>';\n", site_name),
                    )?;
                }
            }
        }

        on_progress(json!({ "stage": "env", "label": "Đang tạo file .env…", "percent": 55 }));
        let env_path = dest_dir.join(".env");
        let tpl = if replacing && env_path.try_exists()? {
            fs::read_to_string(env_path)?
        } else {
            read_env_template(&prepared.to_string_lossy())?
        };
        let mut merged_env = normalize_env_vars(env_vars);
        merged_env.entry("RANDOMKEY".into()).or_insert_with(random_key);
        if !db_name.is_empty() {
            merged_env
                .entry("DB_DATABASE".into())
                .or_insert_with(|| db_name.to_string());
        }
        env_content = render_env(&tpl, &merged_env);
        snekbox_storage::write_text_atomic(&prepared.join(".env"), &env_content, false)?;

        if db_mode != "none" && !db_name.trim().is_empty() {
            on_progress(json!({ "stage": "database", "label": "Đang khởi tạo database…", "percent": 75 }));
            let client = db_client.ok_or_else(|| {
                SnekBoxError::Service("Máy chủ database chưa chạy để tạo database.".into())
            })?;
            if db_mode == "clone" {
                client.clone_database(clone_from_db, db_name, tmp_dir, |_, _, _| {})?;
                created_db = true;
            } else {
                let _write = client.begin_write(db_name)?;
                if overwrite_db && client.exists(db_name)? {
                    client.safety_backup(db_name, &tmp_dir.join("database-backups"))?;
                    client.recreate(db_name)?;
                } else {
                    client.create(db_name)?;
                }
                created_db = true;
                if db_mode == "sample" {
                    client.restore(db_name, Path::new(sql_file), |_, _| {})?;
                }
            }
        }
        if replacing {
            let backup = base_dir.join(format!(".scaffold-old-{}", uuid::Uuid::new_v4()));
            fs::rename(&dest_dir, &backup)?;
            if let Err(err) = fs::rename(&prepared, &dest_dir) {
                fs::rename(&backup, &dest_dir)?;
                return Err(err.into());
            }
            return Ok(Some(backup));
        } else {
            fs::rename(&prepared, &dest_dir)?;
        }
        Ok(None)
    })();

    if let Err(err) = run_res {
        if created_db && !db_name.trim().is_empty() {
            if let Some(client) = db_client {
                let _ = client.drop(db_name, db_name);
            }
        }
        if prepared.try_exists()? {
            fs::remove_dir_all(&prepared)?;
        }
        return Err(err);
    }
    if let Ok(Some(backup)) = run_res {
        fs::remove_dir_all(backup)?;
    }

    let relative_path = if parent_clean.is_empty() {
        folder.clone()
    } else {
        format!("{}/{}", parent_clean, folder)
    };
    on_progress(json!({ "stage": "done", "label": "Hoàn tất khởi tạo dự án.", "percent": 100 }));
    Ok(json!({
        "siteName": site_name,
        "projectName": project_name,
        "folder": folder,
        "parent": parent_clean,
        "relativePath": relative_path,
        "destDir": dest_dir.display().to_string(),
        "dbName": db_name,
        "dbMode": db_mode,
        "envContent": env_content
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn create(www: &Path, source: &Path, db_mode: &str) -> Result<Value> {
        let vars = HashMap::from([("randomKey".into(), "new-key".into())]);
        scaffold_project(
            www, "", "shop", "folder", source.to_str().unwrap(), "", "full",
            true, false, &vars, None, "shop_db", db_mode, "", "", &www.join("tmp"), |_| {},
        )
    }

    #[test]
    fn overwriting_preserves_custom_destination_settings_and_formatting() {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        let www = root.path().join("www");
        let destination = www.join("shop");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&destination).unwrap();
        fs::write(source.join(".env"), "TEMPLATE_ONLY=yes\n").unwrap();
        let original = "\u{feff}export DB_DATABASE = old  # database\r\nCUSTOM=\"a=b#c\"\r\nNOTE=\"first\r\nRANDOMKEY=literal\r\nlast\"\r\n# RANDOMKEY=disabled\r\nRANDOMKEY=old";
        fs::write(destination.join(".env"), original).unwrap();
        create(&www, &source, "none").unwrap();
        let expected = original.replace(" = old ", " = shop_db ").replace("RANDOMKEY=old", "RANDOMKEY=new-key");
        assert_eq!(fs::read_to_string(destination.join(".env")).unwrap(), expected);
        assert_eq!(fs::read_to_string(source.join(".env")).unwrap(), "TEMPLATE_ONLY=yes\n");
    }

    #[test]
    fn fresh_project_keeps_source_settings_and_appends_missing_keys() {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        let www = root.path().join("www");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join(".env.example"), "EXAMPLE_ONLY=yes\n").unwrap();
        fs::write(source.join(".env"), "DB_PASSWORD='custom'\r\nFEATURE=true").unwrap();
        create(&www, &source, "none").unwrap();
        assert_eq!(fs::read_to_string(www.join("shop/.env")).unwrap(),
            "DB_PASSWORD='custom'\r\nFEATURE=true\r\nDB_DATABASE=shop_db\r\nRANDOMKEY=new-key\r\n");
    }

    #[test]
    fn failed_creation_leaves_original_env_on_disk() {
        let root = tempdir().unwrap();
        let www = root.path().join("www");
        let source = root.path().join("source");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(www.join("shop")).unwrap();
        let original = b"MY_FEATURE=custom\n";
        fs::write(www.join("shop/.env"), original).unwrap();
        assert!(create(&www, &source, "empty").is_err());
        assert_eq!(fs::read(www.join("shop/.env")).unwrap(), original);
        assert_eq!(fs::read_dir(www).unwrap().count(), 1);
    }

    #[test]
    fn example_is_used_only_when_source_env_is_absent() {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        let www = root.path().join("www");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join(".env.example"), "CUSTOM=example\n").unwrap();
        create(&www, &source, "none").unwrap();
        let env_path = www.join("shop/.env");
        assert!(fs::read_to_string(&env_path).unwrap().starts_with("CUSTOM=example\n"));
        fs::write(&env_path, [0xff, 0xfe, 0x41]).unwrap();
        assert!(create(&www, &source, "none").is_err());
        assert_eq!(fs::read(env_path).unwrap(), [0xff, 0xfe, 0x41]);
    }
}
