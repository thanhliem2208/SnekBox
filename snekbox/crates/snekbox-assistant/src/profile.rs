use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{SnekBoxError, Result};
use snekbox_storage::write_json_atomic;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

const PROFILE_FORMAT: &str = "snekbox-profile";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedProfile {
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    pub settings: Value,
    pub sites: Value,
    pub services: Vec<Value>,
}

pub fn export_profile(file: &Path, settings: &Settings, sites: &Value, services: Vec<Value>) -> Result<ExportedProfile> {
    let mut s_json = settings.to_json()?;
    if let Some(obj) = s_json.as_object_mut() {
        obj.insert("vipKey".into(), Value::String(String::new()));
    }
    let profile = ExportedProfile {
        format: PROFILE_FORMAT.into(),
        version: 1,
        exported_at: Utc::now().to_rfc3339(),
        settings: s_json,
        sites: sites.clone(),
        services,
    };
    write_json_atomic(file, &profile, false)?;
    Ok(profile)
}

pub fn import_profile(file: &Path) -> Result<ExportedProfile> {
    let meta = fs::metadata(file)?;
    if meta.len() > 1024 * 1024 {
        return Err(SnekBoxError::Validation("Profile vượt quá giới hạn 1 MB.".into()));
    }
    let profile: ExportedProfile = serde_json::from_str(&fs::read_to_string(file)?)?;
    if profile.format != PROFILE_FORMAT || profile.version != 1 {
        return Err(SnekBoxError::Validation("Unsupported SnekBox profile.".into()));
    }
    Ok(profile)
}

pub fn preview_profile(profile: &ExportedProfile, installed_ids: &HashSet<String>) -> Value {
    let mut services_out = Vec::new();
    let mut needs_install = Vec::new();
    for item in &profile.services {
        let (id, requires_approval) = if let Some(s) = item.as_str() {
            (s.to_string(), false)
        } else {
            (
                item.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                true,
            )
        };
        let installed = installed_ids.contains(&id);
        if !installed {
            needs_install.push(id.clone());
        }
        services_out.push(json!({
            "id": id,
            "installed": installed,
            "manifest": item,
            "requiresApproval": requires_approval
        }));
    }
    json!({
        "settings": profile.settings,
        "sites": profile.sites,
        "services": services_out,
        "needsInstall": needs_install
    })
}

pub fn apply_profile(
    settings_file: &Path,
    current: &Settings,
    profile: &ExportedProfile,
) -> Result<Settings> {
    let mut next = current.merge_patch(&profile.settings)?;
    next.autostart = Vec::new();
    next.validate()?;
    write_json_atomic(settings_file, &next, true)?;
    Ok(next)
}
