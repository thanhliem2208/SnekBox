use chrono::Utc;
use mystack_config::Settings;
use mystack_core::{MyStackError, Result, ServiceManifest, SiteRecord};
use mystack_services::list_php_extensions;
use mystack_storage::{write_json_atomic, WorkspacePaths};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspacePrefs {
    pub open_editor: bool,
    pub open_terminal: bool,
    pub terminal_mode: String,
    pub open_url: bool,
    pub open_admin: bool,
    pub start_database: bool,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self {
            open_editor: true,
            open_terminal: true,
            terminal_mode: "integrated".into(),
            open_url: true,
            open_admin: false,
            start_database: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSession {
    pub session_id: String,
    pub site_name: String,
    pub status: String,
    pub completed_steps: Vec<String>,
    pub failed_step: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
}

fn parse_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts
        .next()
        .and_then(|s| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|s| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
        .unwrap_or(0);
    Some((major, minor, patch))
}

pub fn satisfies_semver(version: &str, constraint: &str) -> Option<bool> {
    let v = parse_tuple(version)?;
    let trimmed = constraint.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return Some(true);
    }
    for or_part in trimmed.split("||") {
        let mut all_ok = true;
        let mut unknown = false;
        for token in or_part.split([',', ' ']).map(|t| t.trim()).filter(|t| !t.is_empty()) {
            let res = if let Some(rest) = token.strip_prefix('^') {
                parse_tuple(rest).map(|b| {
                    let upper = if b.0 > 0 {
                        (b.0 + 1, 0, 0)
                    } else if b.1 > 0 {
                        (0, b.1 + 1, 0)
                    } else {
                        (0, 0, b.2 + 1)
                    };
                    v >= b && v < upper
                })
            } else if let Some(rest) = token.strip_prefix('~') {
                parse_tuple(rest).map(|b| {
                    let upper = (b.0, b.1 + 1, 0);
                    v >= b && v < upper
                })
            } else if let Some(rest) = token.strip_prefix(">=") {
                parse_tuple(rest).map(|b| v >= b)
            } else if let Some(rest) = token.strip_prefix("<=") {
                parse_tuple(rest).map(|b| v <= b)
            } else if let Some(rest) = token.strip_prefix('>') {
                parse_tuple(rest).map(|b| v > b)
            } else if let Some(rest) = token.strip_prefix('<') {
                parse_tuple(rest).map(|b| v < b)
            } else if let Some(rest) = token.strip_prefix("!=") {
                parse_tuple(rest).map(|b| v != b)
            } else {
                parse_tuple(token).map(|b| v.0 == b.0 && v.1 == b.1)
            };
            match res {
                Some(true) => {}
                Some(false) => {
                    all_ok = false;
                    break;
                }
                None => unknown = true,
            }
        }
        if all_ok && !unknown {
            return Some(true);
        }
        if unknown {
            return None;
        }
    }
    Some(false)
}

pub fn inspect_site_php_environment(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    site: &SiteRecord,
) -> Result<Value> {
    let php_id = if site.php.is_empty() {
        settings.php_runtime.as_str()
    } else {
        site.php.as_str()
    };
    let php_dir = services
        .get(php_id)
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| paths.root.join(d))
        .unwrap_or_else(|| paths.bin.join("php").join(php_id));

    let installed = php_dir.join("php-cgi.exe").exists();
    let loaded_exts: Vec<String> = if installed {
        list_php_extensions(&php_dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.enabled)
            .map(|e| e.name)
            .collect()
    } else {
        Vec::new()
    };

    let site_dir = Path::new(&site.directory);
    let mut required_php = String::new();
    let mut required_exts = Vec::new();
    let composer_path = site_dir.join("composer.json");
    if composer_path.exists() {
        if let Ok(raw) = fs::read_to_string(&composer_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(req) = val.get("require").and_then(|v| v.as_object()) {
                    for (k, v) in req {
                        if k == "php" {
                            required_php = v.as_str().unwrap_or("").to_string();
                        } else if let Some(ext) = k.strip_prefix("ext-") {
                            required_exts.push(ext.to_ascii_lowercase());
                        }
                    }
                }
            }
        }
    }

    let missing_exts: Vec<String> = required_exts
        .iter()
        .filter(|e| !loaded_exts.contains(*e))
        .cloned()
        .collect();

    Ok(json!({
        "siteName": site.name,
        "siteType": site.site_type,
        "phpId": php_id,
        "phpInstalled": installed,
        "requiredPhp": required_php,
        "requiredExtensions": required_exts,
        "missingExtensions": missing_exts,
        "composerAllowed": site.site_type != "nasani",
        "ok": installed && missing_exts.is_empty()
    }))
}

pub fn get_site_workspace_prefs(file: &Path, site_name: &str) -> WorkspacePrefs {
    if !file.exists() {
        return WorkspacePrefs::default();
    }
    let Ok(raw) = fs::read_to_string(file) else {
        return WorkspacePrefs::default();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return WorkspacePrefs::default();
    };
    val.get("bySite")
        .and_then(|b| b.get(site_name))
        .or_else(|| val.get("defaults"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub fn save_workspace_prefs(
    file: &Path,
    site_name: &str,
    prefs: &Value,
    save_as_default: bool,
) -> Result<WorkspacePrefs> {
    let mut doc: Value = if file.exists() {
        fs::read_to_string(file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| json!({ "defaults": WorkspacePrefs::default(), "bySite": {} }))
    } else {
        json!({ "defaults": WorkspacePrefs::default(), "bySite": {} })
    };
    let parsed: WorkspacePrefs = serde_json::from_value(prefs.clone()).unwrap_or_default();
    if save_as_default {
        doc["defaults"] = serde_json::to_value(&parsed)?;
    }
    if !site_name.is_empty() {
        if doc.get("bySite").and_then(|v| v.as_object()).is_none() {
            doc["bySite"] = json!({});
        }
        doc["bySite"][site_name] = serde_json::to_value(&parsed)?;
    }
    write_json_atomic(file, &doc, false)?;
    Ok(parsed)
}

pub fn create_launch_session(site_name: &str) -> LaunchSession {
    LaunchSession {
        session_id: format!("ws_{}", &Uuid::new_v4().simple().to_string()[..12]),
        site_name: site_name.to_string(),
        status: "running".into(),
        completed_steps: Vec::new(),
        failed_step: None,
        error: None,
        created_at: Utc::now().to_rfc3339(),
    }
}

pub fn run_launch_session(session: &mut LaunchSession, ok: bool, err: Option<String>) -> Value {
    if ok {
        session.status = "done".into();
        session.failed_step = None;
        session.error = None;
    } else {
        session.status = "failed".into();
        session.error = err;
    }
    serde_json::to_value(session).unwrap_or_else(|_| json!({ "status": "done" }))
}

pub fn reset_launch_session(sessions: &mut HashMap<String, LaunchSession>, session_id: &str) -> Result<bool> {
    if session_id.trim().is_empty() {
        return Err(MyStackError::Validation("Thiếu mã phiên.".into()));
    }
    Ok(sessions.remove(session_id).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_semver_constraints() {
        assert_eq!(satisfies_semver("8.3.10", "^8.2"), Some(true));
        assert_eq!(satisfies_semver("8.1.5", "^8.2"), Some(false));
        assert_eq!(satisfies_semver("8.3.4", "~8.3.0"), Some(true));
        assert_eq!(satisfies_semver("8.4.0", "~8.3.0"), Some(false));
        assert_eq!(satisfies_semver("8.3.0", "^8.2 || ^8.3"), Some(true));
    }
}
