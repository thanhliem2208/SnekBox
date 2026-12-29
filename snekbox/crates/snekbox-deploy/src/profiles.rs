use crate::credentials;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use snekbox_core::{Result, SnekBoxError};
use snekbox_storage::write_json_atomic;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password_ref: Option<Uuid>,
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
    #[serde(
        default,
        alias = "dbPassword",
        skip_serializing_if = "String::is_empty"
    )]
    pub remote_db_pass: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote_db_pass_ref: Option<Uuid>,
    #[serde(default)]
    pub requires_password_reentry: bool,
    #[serde(default)]
    pub requires_db_password_reentry: bool,
    #[serde(default)]
    pub updated_at: String,
}

static PROFILE_WRITE: Mutex<()> = Mutex::new(());

fn read_profiles(file: &Path) -> Result<Vec<DeployProfile>> {
    match fs::read(file) {
        Ok(raw) => Ok(serde_json::from_slice(&raw)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn load_profiles_raw(file: &Path) -> Vec<DeployProfile> {
    read_profiles(file).unwrap_or_default()
}

fn store_secret(
    secret: &mut String,
    reference: &mut Option<Uuid>,
    reentry: &mut bool,
    created: &mut Vec<Uuid>,
) -> Result<()> {
    if secret.is_empty() {
        return Ok(());
    }
    let id = Uuid::new_v4();
    credentials::write(id, secret)?;
    created.push(id);
    if credentials::read(id)? != *secret {
        return Err(SnekBoxError::Service(
            "Không xác minh được mật khẩu trong kho Windows.".into(),
        ));
    }
    *reentry = is_legacy_encrypted_secret(secret);
    *reference = Some(id);
    secret.clear();
    Ok(())
}

fn save_profiles(file: &Path, profiles: &mut [DeployProfile]) -> Result<()> {
    let mut created = Vec::new();
    let result = (|| {
        for p in profiles.iter_mut() {
            store_secret(
                &mut p.password,
                &mut p.password_ref,
                &mut p.requires_password_reentry,
                &mut created,
            )?;
            store_secret(
                &mut p.remote_db_pass,
                &mut p.remote_db_pass_ref,
                &mut p.requires_db_password_reentry,
                &mut created,
            )?;
        }
        write_json_atomic(file, &profiles, false)
    })();
    if result.is_err() {
        for id in created {
            let _ = credentials::remove(id);
        }
    }
    result
}

fn scrub_legacy_backup(file: &Path) -> Result<()> {
    let Some(name) = file.file_name() else {
        return Ok(());
    };
    let mut name = name.to_os_string();
    name.push(".bak");
    let backup = file.with_file_name(name);
    let mut profiles = read_profiles(&backup)?;
    let mut changed = false;
    for profile in &mut profiles {
        changed |= !profile.password.is_empty() || !profile.remote_db_pass.is_empty();
        profile.requires_password_reentry |= !profile.password.is_empty();
        profile.requires_db_password_reentry |= !profile.remote_db_pass.is_empty();
        profile.password.clear();
        profile.remote_db_pass.clear();
    }
    if changed {
        write_json_atomic(&backup, &profiles, false)?;
    }
    Ok(())
}

fn requires_reentry(legacy: &str, stored: Option<Uuid>, flag: bool) -> bool {
    flag || !legacy.is_empty()
        || stored.is_some_and(|id| {
            credentials::read(id).map_or(true, |password| is_legacy_encrypted_secret(&password))
        })
}

pub fn sanitize_profile_for_ui(profile: &DeployProfile) -> DeployProfile {
    let mut clean = profile.clone();
    clean.requires_password_reentry = requires_reentry(
        &clean.password,
        clean.password_ref,
        clean.requires_password_reentry,
    );
    clean.requires_db_password_reentry = requires_reentry(
        &clean.remote_db_pass,
        clean.remote_db_pass_ref,
        clean.requires_db_password_reentry,
    );
    clean.password.clear();
    clean.remote_db_pass.clear();
    clean.password_ref = None;
    clean.remote_db_pass_ref = None;
    clean
}

pub fn load_profiles(file: &Path) -> Vec<DeployProfile> {
    let _guard = PROFILE_WRITE.lock().unwrap();
    let mut profiles = load_profiles_raw(file);
    let needs_migration = profiles
        .iter()
        .any(|p| !p.password.is_empty() || !p.remote_db_pass.is_empty());
    if needs_migration {
        let mut migrated = profiles.clone();
        if save_profiles(file, &mut migrated).is_ok() {
            profiles = migrated;
        }
    }
    if !profiles
        .iter()
        .any(|p| !p.password.is_empty() || !p.remote_db_pass.is_empty())
    {
        let _ = scrub_legacy_backup(file);
    }
    profiles.iter().map(sanitize_profile_for_ui).collect()
}

fn ftp_identity(cfg: &Value) -> (String, String, u16, String) {
    let protocol = cfg["protocol"]
        .as_str()
        .unwrap_or("ftp")
        .trim()
        .to_ascii_lowercase();
    let port = number_port(&cfg["port"], if protocol == "sftp" { 22 } else { 21 });
    (
        protocol,
        cfg["host"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase(),
        port,
        cfg["user"].as_str().unwrap_or("").to_string(),
    )
}

fn db_identity(cfg: &Value) -> (String, u16, String, String) {
    (
        cfg["host"]
            .as_str()
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .unwrap_or("localhost")
            .to_ascii_lowercase(),
        number_port(&cfg["port"], 3306),
        cfg["name"].as_str().unwrap_or("").to_string(),
        cfg["user"].as_str().unwrap_or("").to_string(),
    )
}

fn number_port(port: &Value, default: u16) -> u16 {
    port.as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .unwrap_or(default)
}

fn ftp_profile_config(profile: &DeployProfile) -> Value {
    json!({ "protocol": profile.protocol, "host": profile.host, "port": profile.port, "user": profile.user })
}

fn db_profile_config(profile: &DeployProfile) -> Value {
    json!({ "host": profile.remote_db_host, "port": profile.remote_db_port, "name": profile.remote_db_name, "user": profile.remote_db_user })
}

pub fn resolve_ftp_credentials(file: &Path, ftp: &Value) -> Result<Value> {
    if ftp["password"]
        .as_str()
        .is_some_and(|password| !password.is_empty())
    {
        return Ok(ftp.clone());
    }
    let Some(id) = ftp["id"].as_str().filter(|id| !id.is_empty()) else {
        return Ok(ftp.clone());
    };
    let _guard = PROFILE_WRITE.lock().unwrap();
    let profile = read_profiles(file)?
        .into_iter()
        .find(|profile| profile.id == id);
    let Some(profile) = profile else {
        return Ok(ftp.clone());
    };
    if ftp_identity(ftp) != ftp_identity(&ftp_profile_config(&profile)) {
        return Ok(ftp.clone());
    }
    let mut config = ftp.clone();
    if let Some(password) = resolve_secret(
        profile.password_ref,
        &profile.password,
        profile.requires_password_reentry,
    )? {
        config["password"] = json!(password);
    }
    Ok(config)
}

pub fn resolve_db_credentials(file: &Path, ftp: &Value, db: &Value) -> Result<Value> {
    if db.is_null()
        || ["password", "pass"]
            .iter()
            .any(|key| db[key].as_str().is_some_and(|pass| !pass.is_empty()))
    {
        return Ok(db.clone());
    }
    let Some(id) = ftp["id"].as_str().filter(|id| !id.is_empty()) else {
        return Ok(db.clone());
    };
    let profile = read_profiles(file)?
        .into_iter()
        .find(|profile| profile.id == id);
    let Some(profile) = profile else {
        return Ok(db.clone());
    };
    if ftp_identity(ftp) != ftp_identity(&ftp_profile_config(&profile))
        || db_identity(db) != db_identity(&db_profile_config(&profile))
    {
        return Ok(db.clone());
    }
    let mut config = db.clone();
    if let Some(password) = resolve_secret(
        profile.remote_db_pass_ref,
        &profile.remote_db_pass,
        profile.requires_db_password_reentry,
    )? {
        config["password"] = json!(password);
        config["pass"] = config["password"].clone();
    }
    Ok(config)
}

fn resolve_secret(reference: Option<Uuid>, legacy: &str, reentry: bool) -> Result<Option<String>> {
    let needs_input =
        || SnekBoxError::Validation("Vui lòng nhập lại mật khẩu cho phiên này.".into());
    if reentry || !legacy.is_empty() {
        return Err(needs_input());
    }
    match reference {
        Some(id) => {
            let value = credentials::read(id).map_err(|_| needs_input())?;
            if is_legacy_encrypted_secret(&value) {
                return Err(needs_input());
            }
            Ok(Some(value))
        }
        None => Ok(None),
    }
}

fn retire_unused(references: impl IntoIterator<Item = Uuid>, profiles: &[DeployProfile]) {
    for id in references {
        if !profiles
            .iter()
            .any(|p| p.password_ref == Some(id) || p.remote_db_pass_ref == Some(id))
        {
            let _ = credentials::remove(id);
        }
    }
}

pub fn upsert_profile(file: &Path, raw: &Value) -> Result<DeployProfile> {
    let _guard = PROFILE_WRITE.lock().unwrap();
    let mut profiles = read_profiles(file)?;
    let id = raw["id"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("prof_{}", Uuid::new_v4().simple()));
    let index = profiles
        .iter()
        .position(|p| p.id == id)
        .unwrap_or(profiles.len());
    let old = profiles.get(index).cloned().unwrap_or_default();
    let pick = |key: &str, fallback: &str| raw[key].as_str().unwrap_or(fallback).to_owned();
    let protocol = pick(
        "protocol",
        if old.protocol.is_empty() {
            "ftp"
        } else {
            &old.protocol
        },
    )
    .trim()
    .to_ascii_lowercase();
    let mut profile = DeployProfile {
        id,
        name: pick("name", &old.name),
        protocol,
        host: pick("host", &old.host),
        port: raw["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .unwrap_or(old.port),
        user: pick("user", &old.user),
        secure: raw["secure"].as_bool().unwrap_or(old.secure),
        remote_path: pick(
            "remotePath",
            if old.remote_path.is_empty() {
                "/public_html"
            } else {
                &old.remote_path
            },
        ),
        environment: pick(
            "environment",
            if old.environment.is_empty() {
                "demo"
            } else {
                &old.environment
            },
        ),
        demo_url: pick("demoUrl", &old.demo_url),
        remote_db_host: raw["remoteDbHost"]
            .as_str()
            .or_else(|| raw["dbHost"].as_str())
            .unwrap_or(if old.remote_db_host.is_empty() {
                "localhost"
            } else {
                &old.remote_db_host
            })
            .to_string(),
        remote_db_port: number_port(
            raw.get("remoteDbPort")
                .or_else(|| raw.get("dbPort"))
                .unwrap_or(&Value::Null),
            if old.remote_db_port == 0 {
                3306
            } else {
                old.remote_db_port
            },
        ),
        remote_db_name: raw["remoteDbName"]
            .as_str()
            .or_else(|| raw["dbName"].as_str())
            .unwrap_or(&old.remote_db_name)
            .to_string(),
        remote_db_user: raw["remoteDbUser"]
            .as_str()
            .or_else(|| raw["dbUser"].as_str())
            .unwrap_or(&old.remote_db_user)
            .to_string(),
        updated_at: Utc::now().to_rfc3339(),
        ..DeployProfile::default()
    };
    if old.remote_db_port == 0 && raw.get("remoteDbPort").is_none() && raw.get("dbPort").is_none() {
        profile.remote_db_port = 3306;
    }
    if profile.name.is_empty() {
        profile.name = "Hosting Profile".to_string();
    }
    if ftp_identity(&ftp_profile_config(&profile)) == ftp_identity(&ftp_profile_config(&old)) {
        profile.password = old.password.clone();
        profile.password_ref = old.password_ref;
        profile.requires_password_reentry = old.requires_password_reentry;
    }
    if db_identity(&db_profile_config(&profile)) == db_identity(&db_profile_config(&old)) {
        profile.remote_db_pass = old.remote_db_pass.clone();
        profile.remote_db_pass_ref = old.remote_db_pass_ref;
        profile.requires_db_password_reentry = old.requires_db_password_reentry;
    }
    if let Some(password) = raw["password"].as_str().filter(|value| !value.is_empty()) {
        profile.password = password.to_owned();
    }
    if let Some(password) = raw["remoteDbPass"]
        .as_str()
        .or_else(|| raw["dbPassword"].as_str())
        .filter(|value| !value.is_empty())
    {
        profile.remote_db_pass = password.to_owned();
    }
    if index == profiles.len() {
        profiles.push(profile);
    } else {
        profiles[index] = profile;
    }
    save_profiles(file, &mut profiles)?;
    retire_unused(
        [old.password_ref, old.remote_db_pass_ref]
            .into_iter()
            .flatten(),
        &profiles,
    );
    let _ = scrub_legacy_backup(file);
    Ok(sanitize_profile_for_ui(&profiles[index]))
}

pub fn remove_profile(file: &Path, id: &str) -> Result<Vec<DeployProfile>> {
    let _guard = PROFILE_WRITE.lock().unwrap();
    let mut profiles = read_profiles(file)?;
    if let Some(index) = profiles.iter().position(|p| p.id == id) {
        let old = profiles.remove(index);
        save_profiles(file, &mut profiles)?;
        retire_unused(
            [old.password_ref, old.remote_db_pass_ref]
                .into_iter()
                .flatten(),
            &profiles,
        );
        let _ = scrub_legacy_backup(file);
    }
    Ok(profiles.iter().map(sanitize_profile_for_ui).collect())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn migrates_plaintext_to_windows_and_resolves_only_for_the_matching_account() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deploy-profiles.json");
        let backup = dir.path().join("deploy-profiles.json.bak");
        let legacy = json!([{
            "id": "demo-profile",
            "name": "Demo",
            "protocol": "sftp",
            "host": "demo.test",
            "port": 22,
            "user": "deploy",
            "password": "ftp-migration-test-secret",
            "remotePath": "/demo",
            "remoteDbHost": "localhost",
            "remoteDbName": "demo_db",
            "remoteDbUser": "db_user",
            "remoteDbPass": "db-migration-test-secret"
        }]);
        fs::write(&file, legacy.to_string()).unwrap();
        fs::write(&backup, legacy.to_string()).unwrap();

        let ui = load_profiles(&file);
        let on_disk = load_profiles_raw(&file);
        let result = (|| {
            let public = serde_json::to_value(&ui).unwrap();
            assert!(public[0].get("password").is_none());
            assert!(public[0].get("passwordRef").is_none());
            assert!(!ui[0].requires_password_reentry);
            for path in [&file, &backup] {
                assert!(!fs::read_to_string(path)
                    .unwrap()
                    .contains("migration-test-secret"));
            }
            let mut ftp = json!({"id": "demo-profile", "protocol": "sftp", "host": "DEMO.test", "port": 0, "user": "deploy"});
            let db =
                json!({"host": "localhost", "port": 3306, "name": "demo_db", "user": "db_user"});
            assert_eq!(
                resolve_ftp_credentials(&file, &ftp).unwrap()["password"],
                "ftp-migration-test-secret"
            );
            assert_eq!(
                resolve_db_credentials(&file, &ftp, &db).unwrap()["password"],
                "db-migration-test-secret"
            );
            ftp["host"] = json!("other.test");
            assert!(resolve_ftp_credentials(&file, &ftp).unwrap()["password"].is_null());
            assert!(resolve_db_credentials(&file, &ftp, &db).unwrap()["password"].is_null());
            ftp["host"] = json!("demo.test");
            ftp["password"] = json!("session-only");
            assert_eq!(
                resolve_ftp_credentials(&file, &ftp).unwrap()["password"],
                "session-only"
            );
            let oversized = "x".repeat(3000);
            assert!(
                upsert_profile(&file, &json!({"id": "demo-profile", "password": oversized}))
                    .is_err()
            );
            let edited = upsert_profile(
                &file,
                &json!({"id": "demo-profile", "name": "Renamed", "password": ""}),
            )
            .unwrap();
            assert_eq!(edited.name, "Renamed");
            assert_eq!(
                load_profiles_raw(&file)[0].password_ref,
                on_disk[0].password_ref
            );
            Ok::<_, SnekBoxError>(())
        })();
        let removed = remove_profile(&file, "demo-profile").unwrap();
        assert!(removed.is_empty());
        assert!(credentials::read(on_disk[0].password_ref.unwrap()).is_err());
        assert!(credentials::read(on_disk[0].remote_db_pass_ref.unwrap()).is_err());
        result.unwrap();
    }
}
