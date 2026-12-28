use chrono::DateTime;
use hmac::{Hmac, Mac};
use snekbox_core::{valid_domain_label, SnekBoxError, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;

pub const VIP_OFFLINE_SECRET: &str = "aura-snekbox-vip-2026-9f4c8e2a1b7d";
const LEGACY_VIP_OFFLINE_SECRET: &str = "aura-mystack-vip-2026-9f4c8e2a1b7d";
pub const VIP_ONLINE_VERIFY_URL: &str = "https://auracode.io.vn/api/verify.php";

const VALID_THEMES: &[&str] = &["dark", "light", "system"];
const VALID_EDITORS: &[&str] = &[
    "vscode",
    "cursor",
    "windsurf",
    "phpstorm",
    "antigravity",
    "custom",
];
const VALID_VIEWS: &[&str] = &[
    "dashboard",
    "services",
    "sites",
    "databases",
    "terminal",
    "git",
    "deploy",
    "backup",
    "nasani",
    "multilang",
    "tools",
    "logs",
    "settings",
];

fn default_apache_port() -> u16 { 80 }
fn default_apache_ssl_port() -> u16 { 443 }
fn default_mysql_port() -> u16 { 3306 }
fn default_database_server() -> String { "mariadb".to_string() }
fn default_mysql_version() -> String { "mysql84".to_string() }
fn default_tld() -> String { "test".to_string() }
fn default_php_runtime() -> String { "php84".to_string() }
fn default_autostart() -> Vec<String> { vec!["mariadb".to_string(), "apache".to_string()] }
fn default_true() -> bool { true }
fn default_theme() -> String { "dark".to_string() }
fn default_editor() -> String { "vscode".to_string() }
fn default_node_version() -> String { "node22".to_string() }
fn default_backup_retention() -> u32 { 10 }
fn default_last_view() -> String { "dashboard".to_string() }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "default_apache_port")]
    pub apache_port: u16,
    #[serde(default = "default_apache_ssl_port")]
    pub apache_ssl_port: u16,
    #[serde(default)]
    pub https_all_sites: bool,
    #[serde(default = "default_mysql_port")]
    pub mysql_port: u16,
    #[serde(default = "default_database_server")]
    pub database_server: String,
    #[serde(default = "default_mysql_version")]
    pub mysql_version: String,
    #[serde(default = "default_tld")]
    pub tld: String,
    #[serde(default = "default_php_runtime")]
    pub php_runtime: String,
    #[serde(default = "default_autostart")]
    pub autostart: Vec<String>,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default)]
    pub vip_key: String,
    #[serde(default)]
    pub vip_verify_url: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub compact_mode: bool,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub pinned_nav: Vec<String>,
    #[serde(default = "default_editor")]
    pub default_editor: String,
    #[serde(default)]
    pub custom_editor_path: String,
    #[serde(default)]
    pub auto_restart_services: bool,
    #[serde(default = "default_node_version")]
    pub node_version: String,
    #[serde(default = "default_backup_retention")]
    pub backup_retention: u32,
    #[serde(default = "default_last_view")]
    pub last_view: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            apache_port: default_apache_port(),
            apache_ssl_port: default_apache_ssl_port(),
            https_all_sites: false,
            mysql_port: default_mysql_port(),
            database_server: default_database_server(),
            mysql_version: default_mysql_version(),
            tld: default_tld(),
            php_runtime: default_php_runtime(),
            autostart: default_autostart(),
            close_to_tray: true,
            start_minimized: false,
            launch_at_login: false,
            vip_key: String::new(),
            vip_verify_url: String::new(),
            theme: default_theme(),
            compact_mode: false,
            sidebar_collapsed: false,
            pinned_nav: Vec::new(),
            default_editor: default_editor(),
            custom_editor_path: String::new(),
            auto_restart_services: false,
            node_version: default_node_version(),
            backup_retention: default_backup_retention(),
            last_view: default_last_view(),
            extra: Map::new(),
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<()> {
        static ID_RE: OnceLock<Regex> = OnceLock::new();
        static VER_RE: OnceLock<Regex> = OnceLock::new();
        static PIN_RE: OnceLock<Regex> = OnceLock::new();
        let id_re = ID_RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]+$").unwrap());
        let ver_re = VER_RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9._-]+$").unwrap());
        let pin_re = PIN_RE.get_or_init(|| Regex::new(r"^[a-z0-9-]+$").unwrap());

        if self.apache_port == 0 {
            return Err(SnekBoxError::Validation("apachePort must be between 1 and 65535".into()));
        }
        if self.apache_ssl_port == 0 {
            return Err(SnekBoxError::Validation("apacheSslPort must be between 1 and 65535".into()));
        }
        if self.mysql_port == 0 {
            return Err(SnekBoxError::Validation("mysqlPort must be between 1 and 65535".into()));
        }
        let mut ports = HashSet::new();
        ports.insert(self.apache_port);
        ports.insert(self.apache_ssl_port);
        ports.insert(self.mysql_port);
        if ports.len() != 3 {
            return Err(SnekBoxError::Validation("Mỗi dịch vụ phải dùng cổng khác nhau".into()));
        }
        if !valid_domain_label(&self.tld) {
            return Err(SnekBoxError::Validation("Đuôi domain (tld) không hợp lệ".into()));
        }
        let mut seen = HashSet::new();
        for svc in &self.autostart {
            if !id_re.is_match(svc) || !seen.insert(svc.as_str()) {
                return Err(SnekBoxError::Validation("autostart must be unique valid service ids".into()));
            }
        }
        if !id_re.is_match(&self.php_runtime) {
            return Err(SnekBoxError::Validation("Invalid PHP runtime".into()));
        }
        if !matches!(self.database_server.as_str(), "mariadb" | "mysql") {
            return Err(SnekBoxError::Validation("Kiểu máy chủ phải là MariaDB hoặc MySQL".into()));
        }
        if self.mysql_version.contains("..") || !ver_re.is_match(&self.mysql_version) {
            return Err(SnekBoxError::Validation("Phiên bản MySQL không hợp lệ".into()));
        }
        if self.vip_key.len() > 128 {
            return Err(SnekBoxError::Validation("Key VIP không hợp lệ".into()));
        }
        if self.vip_verify_url.len() > 512 {
            return Err(SnekBoxError::Validation("URL xác thực Key VIP không hợp lệ".into()));
        }
        let url_trimmed = self.vip_verify_url.trim();
        if !url_trimmed.is_empty()
            && !url_trimmed.to_ascii_lowercase().starts_with("http://")
            && !url_trimmed.to_ascii_lowercase().starts_with("https://")
        {
            return Err(SnekBoxError::Validation("URL xác thực Key VIP phải bắt đầu bằng http:// hoặc https://".into()));
        }
        if !VALID_THEMES.contains(&self.theme.as_str()) {
            return Err(SnekBoxError::Validation("Giao diện không hợp lệ".into()));
        }
        for pin in &self.pinned_nav {
            if !pin_re.is_match(pin) {
                return Err(SnekBoxError::Validation("Danh sách ghim điều hướng không hợp lệ".into()));
            }
        }
        if !VALID_EDITORS.contains(&self.default_editor.as_str()) {
            return Err(SnekBoxError::Validation("Editor mặc định không hợp lệ".into()));
        }
        if self.custom_editor_path.len() > 512 {
            return Err(SnekBoxError::Validation("Đường dẫn editor tùy chỉnh không hợp lệ".into()));
        }
        if self.node_version.contains("..") || !ver_re.is_match(&self.node_version) {
            return Err(SnekBoxError::Validation("Phiên bản Node.js không hợp lệ".into()));
        }
        if !(1..=100).contains(&self.backup_retention) {
            return Err(SnekBoxError::Validation("Số bản backup giữ lại phải từ 1 đến 100".into()));
        }
        if !VALID_VIEWS.contains(&self.last_view.as_str()) {
            return Err(SnekBoxError::Validation("Tab cuối cùng không hợp lệ".into()));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<Value> {
        Ok(serde_json::to_value(self)?)
    }

    pub fn merge_patch(&self, patch: &Value) -> Result<Settings> {
        let obj = patch
            .as_object()
            .ok_or_else(|| SnekBoxError::Validation("Settings must be an object".into()))?;
        let mut current = self.to_json()?;
        let map = current.as_object_mut().unwrap();
        for (k, v) in obj {
            map.insert(k.clone(), v.clone());
        }
        let next: Settings = serde_json::from_value(current)?;
        next.validate()?;
        Ok(next)
    }
}

pub fn load_settings(file: &Path) -> Result<Settings> {
    if !file.exists() {
        return Ok(Settings::default());
    }
    let raw = fs::read_to_string(file)?;
    let parsed: Value = serde_json::from_str(&raw).map_err(|e| {
        SnekBoxError::Validation(format!("Cấu hình {} bị lỗi cú pháp JSON: {}", file.display(), e))
    })?;
    if !parsed.is_object() {
        return Err(SnekBoxError::Validation("Settings must be an object".into()));
    }
    let settings: Settings = serde_json::from_value(parsed)?;
    settings.validate()?;
    Ok(settings)
}

pub fn save_settings(file: &Path, settings: &Settings) -> Result<Settings> {
    settings.validate()?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = format!("{}\n", serde_json::to_string_pretty(settings)?);
    let tmp = file.with_extension("json.tmp");
    if file.exists() {
        let _ = fs::copy(file, file.with_extension("json.bak"));
    }
    fs::write(&tmp, payload.as_bytes())?;
    let verify: Value = serde_json::from_str(&fs::read_to_string(&tmp)?)?;
    if !verify.is_object() {
        let _ = fs::remove_file(&tmp);
        return Err(SnekBoxError::Storage("Xác minh ghi settings thất bại".into()));
    }
    fs::rename(&tmp, file)?;
    Ok(settings.clone())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VipCache {
    pub valid: bool,
    pub mode: String,
    pub key_hash: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VipStatus {
    pub active: bool,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

fn hash_vip_key(key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(key.trim().as_bytes());
    hex::encode(hasher.finalize())
}

fn compute_vip_sig(clean_id: &str) -> String {
    compute_vip_sig_with_secret(clean_id, VIP_OFFLINE_SECRET)
}

fn compute_vip_sig_with_secret(clean_id: &str, secret: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts any key size");
    mac.update(clean_id.as_bytes());
    let digest = hex::encode(mac.finalize().into_bytes());
    digest[..12].to_ascii_uppercase()
}

pub fn generate_offline_vip_key(id: &str) -> Result<String> {
    let clean: String = id
        .trim()
        .to_ascii_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if !(2..=16).contains(&clean.len()) {
        return Err(SnekBoxError::Validation(
            "ID key nội bộ phải từ 2 đến 16 ký tự chữ/số (A-Z, 0-9).".into(),
        ));
    }
    Ok(format!("SNEKBOX-{}-{}", clean, compute_vip_sig(&clean)))
}

pub fn is_valid_offline_vip_key(key: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^(?:SNEKBOX|MYSTACK)-([A-Z0-9]{2,16})-([A-F0-9]{12})$").unwrap());
    let trimmed = key.trim().to_ascii_uppercase();
    let Some(caps) = re.captures(&trimmed) else {
        return false;
    };
    let secret = if trimmed.starts_with("MYSTACK-") {
        LEGACY_VIP_OFFLINE_SECRET
    } else {
        VIP_OFFLINE_SECRET
    };
    let expected = compute_vip_sig_with_secret(&caps[1], secret);
    let actual = caps[2].as_bytes();
    let exp_bytes = expected.as_bytes();
    if actual.len() != exp_bytes.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in actual.iter().zip(exp_bytes.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

pub fn load_vip_cache(file: &Path) -> Option<VipCache> {
    if !file.exists() {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_vip_cache(file: &Path, cache: &VipCache) -> Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = format!("{}\n", serde_json::to_string_pretty(cache)?);
    let tmp = file.with_extension("json.tmp");
    fs::write(&tmp, content.as_bytes())?;
    fs::rename(&tmp, file)?;
    Ok(())
}

fn is_online_cache_valid(vip_key: &str, cache: &VipCache) -> bool {
    if vip_key.trim().is_empty() || !cache.valid {
        return false;
    }
    if cache.key_hash != hash_vip_key(vip_key) {
        return false;
    }
    if let Some(ref exp) = cache.expires_at {
        if let Ok(dt) = DateTime::parse_from_rfc3339(exp) {
            if dt.timestamp_millis() <= chrono::Utc::now().timestamp_millis() {
                return false;
            }
        }
    }
    true
}

pub async fn verify_online_vip_key(
    key: &str,
    verify_url: &str,
    cache_file: Option<&Path>,
) -> Result<VipCache> {
    let trimmed_key = key.trim();
    let clean_url = verify_url.trim();
    if trimmed_key.is_empty() {
        return Err(SnekBoxError::Validation("Vui lòng nhập Key VIP.".into()));
    }
    let lower = clean_url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(SnekBoxError::Validation(
            "URL xác thực Key VIP online phải bắt đầu bằng http:// hoặc https://".into(),
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| SnekBoxError::Other(e.to_string()))?;
    let res = client
        .post(clean_url)
        .json(&serde_json::json!({
            "key": trimmed_key,
            "app": "snekbox",
            "platform": "win32"
        }))
        .send()
        .await
        .map_err(|e| SnekBoxError::Other(format!("Không kết nối được máy chủ xác thực VIP: {}", e)))?;
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    let parsed: Option<Value> = serde_json::from_str(&body).ok();
    let valid = status.is_success()
        && parsed
            .as_ref()
            .map(|p| {
                p.get("valid").and_then(|v| v.as_bool()) == Some(true)
                    || p.get("ok").and_then(|v| v.as_bool()) == Some(true)
            })
            .unwrap_or(false);
    if !valid {
        let msg = parsed
            .as_ref()
            .and_then(|p| p.get("error").or_else(|| p.get("message")))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("Key VIP không hợp lệ (HTTP {}).", status.as_u16()));
        return Err(SnekBoxError::Validation(msg));
    }
    let p = parsed.unwrap_or(Value::Null);
    let cache = VipCache {
        valid: true,
        mode: "online".to_string(),
        key_hash: hash_vip_key(trimmed_key),
        plan: p
            .get("plan")
            .and_then(|v| v.as_str())
            .unwrap_or("vip")
            .to_string(),
        expires_at: p
            .get("expiresAt")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        checked_at: chrono::Utc::now().to_rfc3339(),
    };
    if let Some(cf) = cache_file {
        save_vip_cache(cf, &cache)?;
    }
    Ok(cache)
}

pub fn get_vip_status(settings: &Settings, vip_cache: Option<&VipCache>) -> VipStatus {
    let key = settings.vip_key.trim();
    if key.is_empty() {
        return VipStatus {
            active: false,
            mode: "none".to_string(),
            expires_at: None,
        };
    }
    if is_valid_offline_vip_key(key) {
        return VipStatus {
            active: true,
            mode: "offline".to_string(),
            expires_at: None,
        };
    }
    if let Some(cache) = vip_cache {
        if is_online_cache_valid(key, cache) {
            return VipStatus {
                active: true,
                mode: "online".to_string(),
                expires_at: cache.expires_at.clone(),
            };
        }
    }
    VipStatus {
        active: false,
        mode: "invalid".to_string(),
        expires_at: None,
    }
}

pub fn has_vip_access(settings: &Settings, vip_cache: Option<&VipCache>) -> bool {
    get_vip_status(settings, vip_cache).active
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_ports_and_tld() {
        let mut s = Settings::default();
        assert!(s.validate().is_ok());
        s.apache_ssl_port = 80;
        assert!(s.validate().is_err());
        s.apache_ssl_port = 443;
        s.tld = "BAD_TLD".to_string();
        assert!(s.validate().is_err());
    }

    #[test]
    fn preserves_unknown_extra_fields() {
        let raw = json!({
            "apachePort": 8080,
            "customFutureField": { "enabled": true }
        });
        let s: Settings = serde_json::from_value(raw).unwrap();
        assert_eq!(s.apache_port, 8080);
        assert_eq!(s.extra.get("customFutureField"), Some(&json!({ "enabled": true })));
        let serialized = s.to_json().unwrap();
        assert_eq!(serialized.get("customFutureField"), Some(&json!({ "enabled": true })));
    }

    #[test]
    fn accepts_legacy_vip_keys_without_rewriting_the_license() {
        let signature = compute_vip_sig_with_secret("TEAM01", LEGACY_VIP_OFFLINE_SECRET);
        let key = format!("MYSTACK-TEAM01-{}", signature);
        let mut settings = Settings::default();
        settings.vip_key = key.clone();
        assert!(is_valid_offline_vip_key(&key));
        assert!(has_vip_access(&settings, None));
        assert_eq!(settings.vip_key, key);
        assert!(!is_valid_offline_vip_key(&format!("SNEKBOX-TEAM01-{}", signature)));
        assert!(!is_valid_offline_vip_key("MYSTACK-TEAM01-000000000000"));
        assert!(!is_valid_offline_vip_key(&generate_offline_vip_key("TEAM01").unwrap().replace("SNEKBOX-", "MYSTACK-")));
    }

    #[test]
    fn preserves_legacy_online_cache_expiration_and_key_binding() {
        let key = "MYSTACK-TEAM01-123456789ABC";
        let mut cache = VipCache {
            valid: true,
            mode: "online".into(),
            key_hash: hash_vip_key(key),
            plan: "vip".into(),
            expires_at: Some("2999-01-01T00:00:00Z".into()),
            checked_at: "2026-01-01T00:00:00Z".into(),
        };
        assert!(is_online_cache_valid(key, &cache));
        assert!(!is_online_cache_valid("SNEKBOX-TEAM01-123456789ABC", &cache));
        cache.expires_at = Some("2000-01-01T00:00:00Z".into());
        assert!(!is_online_cache_valid(key, &cache));
        cache.expires_at = None;
        cache.valid = false;
        assert!(!is_online_cache_valid(key, &cache));
    }

    #[test]
    fn verifies_offline_vip_key() {
        let key = generate_offline_vip_key("TEAM01").unwrap();
        assert!(is_valid_offline_vip_key(&key));
        assert!(!is_valid_offline_vip_key("SNEKBOX-TEAM01-000000000000"));
        let mut s = Settings::default();
        s.vip_key = key;
        assert!(has_vip_access(&s, None));
        assert_eq!(get_vip_status(&s, None).mode, "offline");
    }
}
