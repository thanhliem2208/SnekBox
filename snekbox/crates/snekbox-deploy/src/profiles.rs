use chrono::Utc;
use snekbox_core::Result;
use snekbox_storage::write_json_atomic;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn default_db_port() -> u16 {
    3306
}

pub fn is_legacy_encrypted_secret(value: &str) -> bool {
    value.trim().starts_with("enc:")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeployProfile {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub secure: bool,
    pub remote_path: String,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub demo_url: String,
    #[serde(default, alias = "dbHost")]
    pub remote_db_host: String,
    #[serde(default = "default_db_port", alias = "dbPort")]
    pub remote_db_port: u16,
    #[serde(default, alias = "dbName")]
    pub remote_db_name: String,
    #[serde(default, alias = "dbUser")]
    pub remote_db_user: String,
    #[serde(default, alias = "dbPassword")]
    pub remote_db_pass: String,
    #[serde(default)]
    pub requires_password_reentry: bool,
    #[serde(default)]
    pub requires_db_password_reentry: bool,
    #[serde(default)]
    pub updated_at: String,
}

pub fn load_profiles_raw(file: &Path) -> Vec<DeployProfile> {
    if !file.exists() {
        return Vec::new();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<DeployProfile>>(&s).ok())
        .unwrap_or_default()
}

pub fn sanitize_profile_for_ui(profile: &DeployProfile) -> DeployProfile {
    let mut clean = profile.clone();
    if is_legacy_encrypted_secret(&clean.password) {
        clean.password.clear();
        clean.requires_password_reentry = true;
    } else {
        clean.requires_password_reentry = false;
    }
    if is_legacy_encrypted_secret(&clean.remote_db_pass) {
        clean.remote_db_pass.clear();
        clean.requires_db_password_reentry = true;
    } else {
        clean.requires_db_password_reentry = false;
    }
    clean
}

pub fn load_profiles(file: &Path) -> Vec<DeployProfile> {
    load_profiles_raw(file)
        .iter()
        .map(sanitize_profile_for_ui)
        .collect()
}

pub fn upsert_profile(file: &Path, raw: &Value) -> Result<DeployProfile> {
    let mut list = load_profiles_raw(file);
    let id = raw
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| format!("prof_{}", &Uuid::new_v4().simple().to_string()[..10]));
    let existing = list.iter().find(|p| p.id == id).cloned();
    let proto = raw
        .get("protocol")
        .and_then(|v| v.as_str())
        .unwrap_or("ftp")
        .to_ascii_lowercase();
    let default_port = if proto == "sftp" { 22 } else { 21 };

    let pick_str = |k: &str, alt: Option<&str>, def: &str| -> String {
        raw.get(k)
            .and_then(|v| v.as_str())
            .or_else(|| alt.and_then(|ak| raw.get(ak).and_then(|v| v.as_str())))
            .map(|s| s.to_string())
            .unwrap_or_else(|| def.to_string())
    };
    let incoming_pass = raw.get("password").and_then(|v| v.as_str()).unwrap_or("");
    let password = if !incoming_pass.is_empty() {
        incoming_pass.to_string()
    } else {
        existing.as_ref().map(|e| e.password.clone()).unwrap_or_default()
    };
    let incoming_db_pass = raw
        .get("remoteDbPass")
        .and_then(|v| v.as_str())
        .or_else(|| raw.get("dbPassword").and_then(|v| v.as_str()))
        .unwrap_or("");
    let remote_db_pass = if !incoming_db_pass.is_empty() {
        incoming_db_pass.to_string()
    } else {
        existing
            .as_ref()
            .map(|e| e.remote_db_pass.clone())
            .unwrap_or_default()
    };
    let remote_db_port = raw
        .get("remoteDbPort")
        .and_then(|v| v.as_u64())
        .or_else(|| raw.get("dbPort").and_then(|v| v.as_u64()))
        .map(|p| p as u16)
        .unwrap_or(3306);

    let profile = DeployProfile {
        id: id.clone(),
        name: pick_str("name", None, "Hosting Profile"),
        protocol: proto,
        host: pick_str("host", None, ""),
        port: raw
            .get("port")
            .and_then(|v| v.as_u64())
            .map(|p| p as u16)
            .unwrap_or(default_port),
        user: pick_str("user", None, ""),
        password,
        secure: raw.get("secure").and_then(|v| v.as_bool()).unwrap_or(false),
        remote_path: pick_str("remotePath", None, "/public_html"),
        environment: pick_str("environment", None, "demo"),
        demo_url: pick_str("demoUrl", None, ""),
        remote_db_host: pick_str("remoteDbHost", Some("dbHost"), "localhost"),
        remote_db_port: if remote_db_port == 0 { 3306 } else { remote_db_port },
        remote_db_name: pick_str("remoteDbName", Some("dbName"), ""),
        remote_db_user: pick_str("remoteDbUser", Some("dbUser"), ""),
        remote_db_pass,
        requires_password_reentry: false,
        requires_db_password_reentry: false,
        updated_at: Utc::now().to_rfc3339(),
    };
    if let Some(pos) = list.iter().position(|p| p.id == id) {
        list[pos] = profile.clone();
    } else {
        list.push(profile.clone());
    }
    write_json_atomic(file, &list, true)?;
    Ok(sanitize_profile_for_ui(&profile))
}

pub fn remove_profile(file: &Path, id: &str) -> Result<Vec<DeployProfile>> {
    let list: Vec<DeployProfile> = load_profiles_raw(file)
        .into_iter()
        .filter(|p| p.id != id)
        .collect();
    write_json_atomic(file, &list, true)?;
    Ok(list.iter().map(sanitize_profile_for_ui).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn masks_legacy_enc_secrets_and_preserves_until_reentered() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("deploy-profiles.json");
        let legacy = json!([{
            "id": "dp_legacy",
            "name": "Legacy Demo",
            "protocol": "ftp",
            "host": "demo.example.com",
            "port": 21,
            "user": "deploy",
            "password": "enc:YWJj",
            "remotePath": "/public_html",
            "remoteDbHost": "localhost",
            "remoteDbPort": 3306,
            "remoteDbName": "demo_db",
            "remoteDbUser": "demo_u",
            "remoteDbPass": "enc:ZGVm"
        }]);
        fs::write(&file, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();

        let loaded = load_profiles(&file);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].password, "");
        assert_eq!(loaded[0].remote_db_pass, "");
        assert!(loaded[0].requires_password_reentry);
        assert!(loaded[0].requires_db_password_reentry);

        let edited = upsert_profile(
            &file,
            &json!({
                "id": "dp_legacy",
                "name": "Legacy Renamed",
                "protocol": "ftp",
                "host": "demo.example.com",
                "port": 21,
                "user": "deploy",
                "password": "",
                "remotePath": "/public_html",
                "remoteDbPass": ""
            }),
        )
        .unwrap();
        assert!(edited.requires_password_reentry);
        assert!(edited.requires_db_password_reentry);
        let raw_after = load_profiles_raw(&file);
        assert_eq!(raw_after[0].password, "enc:YWJj");
        assert_eq!(raw_after[0].remote_db_pass, "enc:ZGVm");

        let updated = upsert_profile(
            &file,
            &json!({
                "id": "dp_legacy",
                "name": "Legacy Renamed",
                "protocol": "ftp",
                "host": "demo.example.com",
                "port": 21,
                "user": "deploy",
                "password": "new_plain_password",
                "remotePath": "/public_html",
                "remoteDbPass": "new_db_password"
            }),
        )
        .unwrap();
        assert!(!updated.requires_password_reentry);
        assert!(!updated.requires_db_password_reentry);
        let raw_final = load_profiles_raw(&file);
        assert_eq!(raw_final[0].password, "new_plain_password");
        assert_eq!(raw_final[0].remote_db_pass, "new_db_password");
    }
}
