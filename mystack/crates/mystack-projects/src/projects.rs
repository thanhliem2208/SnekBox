use crate::scaffold::{copy_folder, normalize_parent_name, normalize_project_name};
use chrono::Utc;
use mystack_config::Settings;
use mystack_core::{normalize_site_name, MyStackError, Result, ServiceManifest};
use mystack_database::DatabaseClient;
use mystack_storage::{load_sites, set_site, write_json_atomic, write_text_atomic, WorkspacePaths};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPreset {
    pub id: String,
    pub name: String,
    pub php_runtime: String,
    pub source_type: String,
    pub source_path: String,
    pub db_mode: String,
    pub sql_file: String,
    pub access_mode: String,
    pub speed_mode: String,
    pub description: String,
    pub built_in: bool,
}

fn default_presets() -> Vec<ProjectPreset> {
    vec![
        ProjectPreset {
            id: "preset_nasani_standard".into(),
            name: "NASANI Standard".into(),
            php_runtime: "php84".into(),
            source_type: "folder".into(),
            source_path: String::new(),
            db_mode: "sample".into(),
            sql_file: "database_null.sql".into(),
            access_mode: "vhost".into(),
            speed_mode: "turbo".into(),
            description: "Core chuẩn NASANICORE kèm database_null.sql".into(),
            built_in: true,
        },
        ProjectPreset {
            id: "preset_nasani_shop".into(),
            name: "NASANI Shop".into(),
            php_runtime: "php84".into(),
            source_type: "folder".into(),
            source_path: String::new(),
            db_mode: "sample".into(),
            sql_file: "shop.sql".into(),
            access_mode: "vhost".into(),
            speed_mode: "turbo".into(),
            description: "Template bán hàng NASANICORE".into(),
            built_in: true,
        },
        ProjectPreset {
            id: "preset_nasani_landing".into(),
            name: "NASANI Landing".into(),
            php_runtime: "php83".into(),
            source_type: "folder".into(),
            source_path: String::new(),
            db_mode: "sample".into(),
            sql_file: "landing.sql".into(),
            access_mode: "vhost".into(),
            speed_mode: "turbo".into(),
            description: "Landing page nhẹ chạy PHP 8.3".into(),
            built_in: true,
        },
        ProjectPreset {
            id: "preset_wordpress".into(),
            name: "WordPress".into(),
            php_runtime: "php83".into(),
            source_type: "folder".into(),
            source_path: String::new(),
            db_mode: "empty".into(),
            sql_file: String::new(),
            access_mode: "vhost".into(),
            speed_mode: "full".into(),
            description: "Dự án WordPress với database rỗng".into(),
            built_in: true,
        },
    ]
}

pub fn parse_env_map(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in content.lines() {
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
        map.insert(key.to_string(), val.to_string());
    }
    map
}

pub fn read_project_env(directory: &Path) -> Result<Value> {
    if !directory.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let env_path = directory.join(".env");
    let example_path = directory.join(".env.example");
    let target = if env_path.exists() {
        &env_path
    } else if example_path.exists() {
        &example_path
    } else {
        &env_path
    };
    let content = if target.exists() {
        fs::read_to_string(target).unwrap_or_default()
    } else {
        String::new()
    };
    Ok(json!({
        "path": env_path.display().to_string(),
        "exists": env_path.exists(),
        "usingExample": !env_path.exists() && example_path.exists(),
        "hasBackup": directory.join(".env.bak").exists(),
        "content": content,
        "parsed": parse_env_map(&content)
    }))
}

pub fn write_project_env(directory: &Path, content: &str) -> Result<Value> {
    if !directory.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let env_path = directory.join(".env");
    write_text_atomic(&env_path, content, true)?;
    read_project_env(directory)
}

pub fn load_presets(file: &Path) -> Vec<ProjectPreset> {
    if !file.exists() {
        return default_presets();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<ProjectPreset>>(&s).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(default_presets)
}

pub fn save_preset(file: &Path, raw: &Value) -> Result<ProjectPreset> {
    let mut list = load_presets(file);
    let id = raw
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| format!("preset_{}", Utc::now().timestamp_millis()));
    let preset = ProjectPreset {
        id: id.clone(),
        name: raw
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Preset mới")
            .trim()
            .chars()
            .take(80)
            .collect(),
        php_runtime: raw
            .get("phpRuntime")
            .and_then(|v| v.as_str())
            .unwrap_or("php84")
            .to_string(),
        source_type: match raw.get("sourceType").and_then(|v| v.as_str()) {
            Some("zip") => "zip".into(),
            Some("git") => "git".into(),
            _ => "folder".into(),
        },
        source_path: raw
            .get("sourcePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        db_mode: match raw.get("dbMode").and_then(|v| v.as_str()) {
            Some("empty") => "empty".into(),
            Some("sample") => "sample".into(),
            Some("clone") => "clone".into(),
            _ => "none".into(),
        },
        sql_file: raw
            .get("sqlFile")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        access_mode: if raw.get("accessMode").and_then(|v| v.as_str()) == Some("path") {
            "path".into()
        } else {
            "vhost".into()
        },
        speed_mode: if raw.get("speedMode").and_then(|v| v.as_str()) == Some("full") {
            "full".into()
        } else {
            "turbo".into()
        },
        description: raw
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(200)
            .collect(),
        built_in: raw.get("builtIn").and_then(|v| v.as_bool()).unwrap_or(false),
    };
    if let Some(pos) = list.iter().position(|p| p.id == id) {
        list[pos] = preset.clone();
    } else {
        list.push(preset.clone());
    }
    write_json_atomic(file, &list, false)?;
    Ok(preset)
}

pub fn remove_preset(file: &Path, id: &str) -> Result<Vec<ProjectPreset>> {
    let list: Vec<ProjectPreset> = load_presets(file)
        .into_iter()
        .filter(|p| p.id != id)
        .collect();
    write_json_atomic(file, &list, false)?;
    Ok(list)
}

pub fn clone_project(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    source_name: &str,
    target_name: &str,
    target_parent: &str,
    clone_db: bool,
    speed_mode: &str,
    db_client: Option<&DatabaseClient>,
) -> Result<Value> {
    let all = load_sites(paths, settings)?;
    let source = all
        .into_iter()
        .find(|s| s.name == source_name)
        .ok_or_else(|| MyStackError::NotFound("Không tìm thấy dự án nguồn.".into()))?;
    let folder = normalize_project_name(target_name);
    let site_name = normalize_site_name(target_name);
    if folder.is_empty() || site_name.is_empty() {
        return Err(MyStackError::Validation("Tên dự án mới không hợp lệ.".into()));
    }
    let parent_clean = normalize_parent_name(target_parent);
    let base_dir = if parent_clean.is_empty() {
        paths.www.clone()
    } else {
        paths.www.join(&parent_clean)
    };
    let dest_dir = base_dir.join(&folder);
    if dest_dir.exists() {
        return Err(MyStackError::Conflict("Thư mục dự án đích đã tồn tại.".into()));
    }
    copy_folder(
        Path::new(&source.directory),
        &dest_dir,
        speed_mode != "full",
    )?;

    let mut cloned_db = String::new();
    if clone_db && !source.db_name.is_empty() {
        if let Some(client) = db_client {
            let new_db = format!("{}_{}", folder, Utc::now().timestamp() % 1000);
            client.clone_database(&source.db_name, &new_db, &paths.job_tmp_dir("clone"), |_, _, _| {})?;
            cloned_db = new_db;
        }
    }

    let mut patch = json!({
        "name": site_name,
        "php": source.php,
        "enabled": false,
    });
    if !parent_clean.is_empty() {
        patch["path"] = Value::String(dest_dir.display().to_string());
    }
    if !cloned_db.is_empty() {
        patch["dbName"] = Value::String(cloned_db.clone());
    }
    set_site(paths, settings, services, &patch)?;
    Ok(json!({
        "siteName": site_name,
        "destDir": dest_dir.display().to_string(),
        "clonedDb": cloned_db
    }))
}

pub fn rename_project(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    old_name: &str,
    new_name: &str,
    rename_folder: bool,
) -> Result<Value> {
    let all = load_sites(paths, settings)?;
    let site = all
        .into_iter()
        .find(|s| s.name == old_name)
        .ok_or_else(|| MyStackError::NotFound("Không tìm thấy dự án cần đổi tên.".into()))?;
    let clean_new = normalize_site_name(new_name);
    if clean_new.is_empty() {
        return Err(MyStackError::Validation("Tên mới không hợp lệ.".into()));
    }
    let mut final_dir = PathBuf::from(&site.directory);
    if rename_folder {
        let parent = final_dir
            .parent()
            .ok_or_else(|| MyStackError::Validation("Không xác định được thư mục cha.".into()))?;
        let candidate = parent.join(&clean_new);
        if candidate.exists() && candidate != final_dir {
            return Err(MyStackError::Conflict("Thư mục tên mới đã tồn tại.".into()));
        }
        fs::rename(&final_dir, &candidate)?;
        final_dir = candidate;
    }
    let _ = mystack_storage::remove_site(paths, settings, old_name);
    let patch = json!({
        "name": clean_new,
        "path": final_dir.display().to_string(),
        "php": site.php,
        "https": site.https,
        "enabled": site.enabled,
        "tag": site.tag,
        "color": site.color,
        "note": site.note,
        "dbName": site.db_name
    });
    set_site(paths, settings, services, &patch)?;
    Ok(json!({
        "oldName": old_name,
        "newName": clean_new,
        "directory": final_dir.display().to_string()
    }))
}

pub fn run_composer_command<F>(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    site_name: &str,
    args: &[String],
    on_chunk: F,
) -> Result<Value>
where
    F: Fn(&str),
{
    let list = load_sites(paths, settings)?;
    let site = list
        .into_iter()
        .find(|s| s.name == site_name)
        .ok_or_else(|| MyStackError::NotFound("Không tìm thấy dự án.".into()))?;
    if site.site_type == "nasani" {
        return Err(MyStackError::Validation(
            "Không chạy Composer tự động cho dự án NASANI.".into(),
        ));
    }
    let php_dir = services
        .get(&site.php)
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| paths.root.join(d))
        .unwrap_or_else(|| paths.bin.join("php").join(&site.php));
    let php_exe = php_dir.join("php.exe");
    let phar = paths.bin.join("composer").join("composer.phar");
    if !php_exe.exists() {
        return Err(MyStackError::NotFound("Chưa cài PHP CLI cho dự án này.".into()));
    }
    if !phar.exists() {
        return Err(MyStackError::NotFound("Chưa cài Composer (composer.phar).".into()));
    }
    let mut cmd = Command::new(&php_exe);
    cmd.arg(&phar)
        .args(args)
        .arg("--no-interaction")
        .current_dir(&site.directory)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    let mut output_buf = String::new();
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(|l| l.ok()) {
            on_chunk(&line);
            output_buf.push_str(&line);
            output_buf.push('\n');
        }
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(MyStackError::Service(format!(
            "Composer thất bại (mã {:?}): {}",
            status.code(),
            output_buf.trim()
        )));
    }
    Ok(json!({ "ok": true, "output": output_buf }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_writes_env_with_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("shop");
        fs::create_dir_all(&proj).unwrap();
        write_project_env(&proj, "DB_DATABASE=\"shop_dev\"\n#comment\nAPP_ENV=local\n").unwrap();
        let res = read_project_env(&proj).unwrap();
        assert_eq!(res["parsed"]["DB_DATABASE"], "shop_dev");
        assert_eq!(res["parsed"]["APP_ENV"], "local");
        write_project_env(&proj, "DB_DATABASE=shop_v2\n").unwrap();
        assert!(proj.join(".env.bak").exists());
    }
}
