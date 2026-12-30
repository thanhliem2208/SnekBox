use snekbox_core::{ExeSpec, SnekBoxError, RegistryError, Result, ServiceManifest};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryData {
    pub services: Vec<ServiceManifest>,
    pub errors: Vec<RegistryError>,
}

impl RegistryData {
    pub fn by_id_map(&self) -> HashMap<String, ServiceManifest> {
        self.services
            .iter()
            .map(|s| (s.id.clone(), s.clone()))
            .collect()
    }

    pub fn list_by_kind(&self, kind: &str) -> Vec<&ServiceManifest> {
        self.services
            .iter()
            .filter(|s| s.kind.as_deref() == Some(kind))
            .collect()
    }

    pub fn refresh_php_runtimes(&mut self, root: &Path, bin_dir: &Path) -> Vec<ServiceManifest> {
        let discovered = discover_php(root, bin_dir, &self.by_id_map());
        if !discovered.is_empty() {
            self.services.extend(discovered.iter().cloned());
            self.sort_services();
        }
        discovered
    }

    fn sort_services(&mut self) {
        self.services.sort_by(|a, b| {
            a.order
                .unwrap_or(0)
                .cmp(&b.order.unwrap_or(0))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
}

pub fn validate_manifest(manifest: &ServiceManifest) -> Result<()> {
    static ID_RE: OnceLock<Regex> = OnceLock::new();
    let id_re = ID_RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]+$").unwrap());
    if manifest.id.is_empty() || manifest.id.len() > 80 || !id_re.is_match(&manifest.id) {
        return Err(SnekBoxError::Validation(
            "Manifest cần id gồm chữ, số, gạch ngang hoặc gạch dưới.".into(),
        ));
    }
    if let Some(ref t) = manifest.service_type {
        if !matches!(t.as_str(), "runtime" | "service" | "webapp" | "tool") {
            return Err(SnekBoxError::Validation("Loại manifest không hợp lệ.".into()));
        }
    }
    if let Some(ref exe) = manifest.exe {
        let candidates = exe.candidates();
        if candidates.is_empty() || candidates.iter().any(|c| c.is_empty()) {
            return Err(SnekBoxError::Validation("Manifest exe không hợp lệ.".into()));
        }
    }
    for tpl in &manifest.templates {
        if tpl.from.is_empty() || tpl.to.is_empty() {
            return Err(SnekBoxError::Validation("Manifest templates không hợp lệ.".into()));
        }
    }
    if let Some(ref post) = manifest.post_install {
        for tpl in &post.templates {
            if tpl.from.is_empty() || tpl.to.is_empty() {
                return Err(SnekBoxError::Validation("Manifest postInstall.templates không hợp lệ.".into()));
            }
        }
    }
    Ok(())
}

fn read_manifest_dir(dir: &Path, errors: &mut Vec<RegistryError>) -> Vec<ServiceManifest> {
    if !dir.exists() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let file_str = path.display().to_string();
        match fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| serde_json::from_str::<ServiceManifest>(&raw).map_err(|e| e.to_string()))
            .and_then(|mut m| {
                validate_manifest(&m).map_err(|e| e.to_string())?;
                m.source = Some(file_str.clone());
                Ok(m)
            }) {
            Ok(manifest) => out.push(manifest),
            Err(error) => errors.push(RegistryError {
                file: file_str,
                error,
            }),
        }
    }
    out
}

fn discover_php(
    root: &Path,
    bin_dir: &Path,
    by_id: &HashMap<String, ServiceManifest>,
) -> Vec<ServiceManifest> {
    static NAME_RE: OnceLock<Regex> = OnceLock::new();
    let name_re = NAME_RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9._-]+$").unwrap());
    let php_root = bin_dir.join("php");
    let Ok(entries) = fs::read_dir(&php_root) else {
        return Vec::new();
    };
    let mut discovered = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains("..") || !name_re.is_match(&name) {
            continue;
        }
        let path = entry.path();
        if !path.join("php-cgi.exe").is_file() {
            continue;
        }
        let already = by_id.values().any(|s| {
            s.is_php()
                && (s.id == name
                    || s.install_dir.as_deref().is_some_and(|dir| root.join(dir) == path))
        });
        if already {
            continue;
        }
        let id = name.replace('.', "_");
        if by_id.contains_key(&id) || discovered.iter().any(|s: &ServiceManifest| s.id == id) {
            continue;
        }
        let install_dir = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        discovered.push(ServiceManifest {
            id,
            name: Some(name),
            service_type: Some("runtime".to_string()),
            kind: Some("php".to_string()),
            install_dir: Some(install_dir.clone()),
            exe: Some(ExeSpec::Single(format!("{}/php-cgi.exe", install_dir))),
            check: Some(format!("{}/php-cgi.exe", install_dir)),
            order: Some(5),
            ..ServiceManifest::default()
        });
    }
    discovered
}

pub fn load_registry(
    bundled_services_dir: &Path,
    custom_services_dir: &Path,
    root: &Path,
    bin_dir: &Path,
) -> RegistryData {
    let mut errors = Vec::new();
    let mut by_id: HashMap<String, ServiceManifest> = HashMap::new();
    for m in read_manifest_dir(bundled_services_dir, &mut errors) {
        by_id.insert(m.id.clone(), m);
    }
    for m in read_manifest_dir(custom_services_dir, &mut errors) {
        by_id.insert(m.id.clone(), m);
    }
    for m in discover_php(root, bin_dir, &by_id) {
        by_id.insert(m.id.clone(), m);
    }
    let mut data = RegistryData {
        services: by_id.into_values().collect(),
        errors,
    };
    data.sort_services();
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn loads_real_bundled_manifests_and_discovers_php() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let bundled = manifest_dir.join("../../resources/services");
        let tmp = std::env::temp_dir().join(format!("snekbox-reg-test-{}", uuid::Uuid::new_v4()));
        let custom = tmp.join("services.d");
        let bin_php = tmp.join("bin/php/php-8.5");
        fs::create_dir_all(&bin_php).unwrap();
        fs::write(bin_php.join("php-cgi.exe"), b"").unwrap();
        fs::write(bin_php.join("php.exe"), b"").unwrap();
        let data = load_registry(&bundled, &custom, &tmp, &tmp.join("bin"));
        assert!(data.errors.is_empty(), "errors: {:?}", data.errors);
        assert!(data.services.len() >= 15);
        let by_id = data.by_id_map();
        for id in ["adminer", "cloudflared"] {
            assert_eq!(by_id[id].effective_type(), "tool");
        }
        assert!(data.services.iter().any(|s| s.id == "php-8_5" && s.is_php()));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn refresh_finds_an_extracted_php_folder_in_the_configured_bin() {
        let tmp = std::env::temp_dir().join(format!("snekbox-reg-test-{}", uuid::Uuid::new_v4()));
        let bin = tmp.join("custom-bin");
        let manifest_dir = tmp.join("services");
        let mut data = load_registry(&manifest_dir, &manifest_dir, &tmp, &bin);
        let folder = bin.join("php/php-8.5.12-1-nts-Win32-vs17-x64");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("php.exe"), b"").unwrap();
        assert!(data.refresh_php_runtimes(&tmp, &bin).is_empty());
        fs::write(folder.join("php-cgi.exe"), b"").unwrap();
        let added = data.refresh_php_runtimes(&tmp, &bin);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].id, "php-8_5_12-1-nts-Win32-vs17-x64");
        assert_eq!(
            added[0].install_dir.as_deref(),
            Some("custom-bin/php/php-8.5.12-1-nts-Win32-vs17-x64")
        );
        assert!(data.refresh_php_runtimes(&tmp, &bin).is_empty());
        assert_eq!(data.list_by_kind("php").len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
