use chrono::Utc;
use mystack_config::Settings;
use mystack_core::{MyStackError, Result, ServiceManifest, SiteRecord};
use mystack_services::list_php_extensions;
use mystack_storage::{load_sites, write_json_atomic, WorkspacePaths};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use uuid::Uuid;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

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
    #[serde(default)]
    pub steps: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_report: Option<Value>,
    #[serde(default)]
    pub ui_actions: Vec<Value>,
}

fn parse_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw
        .trim()
        .trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts
        .next()
        .and_then(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() { None } else { digits.parse().ok() }
        })
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() { None } else { digits.parse().ok() }
        })
        .unwrap_or(0);
    Some((major, minor, patch))
}

fn count_numeric_parts(raw: &str) -> usize {
    raw.trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .filter(|s| !s.is_empty() && !matches!(s.to_ascii_lowercase().as_str(), "*" | "x"))
        .count()
}

fn strip_stability_and_alias(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some(pos) = s.to_ascii_lowercase().find(" as ") {
        s = s[..pos].trim().to_string();
    }
    if let Some(pos) = s.find('@') {
        s = s[..pos].trim().to_string();
    }
    s
}

fn normalize_wildcard(token: &str) -> Option<(Option<u64>, Option<u64>, Option<u64>)> {
    let clean = token.trim().trim_start_matches(['v', 'V']);
    let parts: Vec<&str> = clean.split('.').collect();
    if parts.is_empty() {
        return None;
    }
    let parse_opt = |s: &str| -> Option<Option<u64>> {
        let low = s.to_ascii_lowercase();
        if low == "*" || low == "x" {
            Some(None)
        } else {
            s.parse::<u64>().ok().map(Some)
        }
    };
    let maj = parse_opt(parts[0])?;
    let min = if parts.len() > 1 { parse_opt(parts[1])? } else { None };
    let pat = if parts.len() > 2 { parse_opt(parts[2])? } else { None };
    Some((maj, min, pat))
}

fn match_wildcard(v: (u64, u64, u64), w: (Option<u64>, Option<u64>, Option<u64>)) -> bool {
    if let Some(maj) = w.0 {
        if v.0 != maj {
            return false;
        }
    }
    if let Some(min) = w.1 {
        if v.1 != min {
            return false;
        }
    }
    if let Some(pat) = w.2 {
        if v.2 != pat {
            return false;
        }
    }
    true
}

fn split_or_constraints(raw: &str) -> Vec<String> {
    raw.replace("||", "\x00")
        .replace('|', "\x00")
        .split('\x00')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn eval_single_token(v: (u64, u64, u64), token: &str) -> Option<bool> {
    let tok = token.trim();
    if tok.is_empty() || tok == "*" || tok.eq_ignore_ascii_case("x") {
        return Some(true);
    }
    if tok.to_ascii_lowercase().starts_with("dev-") {
        return None;
    }
    if let Some(rest) = tok.strip_prefix('^') {
        return parse_tuple(rest).map(|b| {
            let upper = if b.0 > 0 {
                (b.0 + 1, 0, 0)
            } else if b.1 > 0 {
                (0, b.1 + 1, 0)
            } else {
                (0, 0, b.2 + 1)
            };
            v >= b && v < upper
        });
    }
    if let Some(rest) = tok.strip_prefix('~') {
        let parts = count_numeric_parts(rest);
        return parse_tuple(rest).map(|b| {
            let upper = if parts <= 2 {
                (b.0 + 1, 0, 0)
            } else {
                (b.0, b.1 + 1, 0)
            };
            v >= b && v < upper
        });
    }
    if let Some(rest) = tok.strip_prefix(">=") {
        return parse_tuple(rest).map(|b| v >= b);
    }
    if let Some(rest) = tok.strip_prefix("<=") {
        if rest.contains('*') || rest.to_ascii_lowercase().contains('x') {
            return normalize_wildcard(rest).map(|w| {
                let upper = match w {
                    (Some(maj), None, _) => (maj + 1, 0, 0),
                    (Some(maj), Some(min), None) => (maj, min + 1, 0),
                    (Some(maj), Some(min), Some(pat)) => (maj, min, pat + 1),
                    _ => return true,
                };
                v < upper
            });
        }
        return parse_tuple(rest).map(|b| v <= b);
    }
    if let Some(rest) = tok.strip_prefix("!=").or_else(|| tok.strip_prefix("<>")) {
        return parse_tuple(rest).map(|b| v != b);
    }
    if let Some(rest) = tok.strip_prefix("==") {
        return parse_tuple(rest).map(|b| v == b);
    }
    if let Some(rest) = tok.strip_prefix('=') {
        return parse_tuple(rest).map(|b| v == b);
    }
    if let Some(rest) = tok.strip_prefix('>') {
        return parse_tuple(rest).map(|b| v > b);
    }
    if let Some(rest) = tok.strip_prefix('<') {
        return parse_tuple(rest).map(|b| v < b);
    }
    if tok.contains('*') || tok.to_ascii_lowercase().contains('x') {
        return normalize_wildcard(tok).map(|w| match_wildcard(v, w));
    }
    let parts = count_numeric_parts(tok);
    parse_tuple(tok).map(|b| match parts {
        1 => v.0 == b.0,
        2 => v.0 == b.0 && v.1 == b.1,
        _ => v == b,
    })
}

pub fn satisfies_semver(version: &str, constraint: &str) -> Option<bool> {
    let v = parse_tuple(version)?;
    let cleaned = strip_stability_and_alias(constraint);
    if cleaned.is_empty() || cleaned == "*" {
        return Some(true);
    }
    let mut saw_unknown = false;
    for or_part in split_or_constraints(&cleaned) {
        let hyphen_parts: Vec<&str> = or_part.split(" - ").map(str::trim).collect();
        if hyphen_parts.len() == 2 && !hyphen_parts[0].is_empty() && !hyphen_parts[1].is_empty() {
            let low = eval_single_token(v, &format!(">={}", hyphen_parts[0]));
            let high_tok = if count_numeric_parts(hyphen_parts[1]) < 3
                && !hyphen_parts[1].contains('*')
                && !hyphen_parts[1].to_ascii_lowercase().contains('x')
            {
                format!("<={}.*", hyphen_parts[1])
            } else {
                format!("<={}", hyphen_parts[1])
            };
            let high = eval_single_token(v, &high_tok);
            match (low, high) {
                (Some(true), Some(true)) => return Some(true),
                (None, _) | (_, None) => saw_unknown = true,
                _ => {}
            }
            continue;
        }
        let mut all_ok = true;
        let mut branch_unknown = false;
        for token in or_part
            .split([',', ' '])
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            match eval_single_token(v, token) {
                Some(true) => {}
                Some(false) => {
                    all_ok = false;
                    break;
                }
                None => branch_unknown = true,
            }
        }
        if all_ok && !branch_unknown {
            return Some(true);
        }
        if branch_unknown {
            saw_unknown = true;
        }
    }
    if saw_unknown {
        None
    } else {
        Some(false)
    }
}

fn normalize_ext_name(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    let stripped = low.strip_prefix("ext-").unwrap_or(&low);
    match stripped {
        "zend opcache" | "zend_opcache" => "opcache".into(),
        other => other.to_string(),
    }
}

struct ProbedRuntime {
    id: String,
    name: String,
    installed: bool,
    php_dir: PathBuf,
    php_exe: PathBuf,
    php_ini: PathBuf,
    loaded_ini: String,
    version: String,
    loaded_exts: HashSet<String>,
    dll_available_exts: HashSet<String>,
    probe_error: String,
}

fn probe_php_runtime(paths: &WorkspacePaths, php_id: &str, manifest: Option<&ServiceManifest>) -> ProbedRuntime {
    let php_dir = manifest
        .and_then(|m| m.install_dir.as_deref())
        .map(|d| paths.root.join(d))
        .unwrap_or_else(|| paths.bin.join("php").join(php_id));
    let name = manifest
        .map(|m| m.display_name().to_string())
        .unwrap_or_else(|| php_id.to_uppercase());
    let php_exe = php_dir.join("php.exe");
    let php_cgi = php_dir.join("php-cgi.exe");
    let php_ini = php_dir.join("php.ini");
    let installed = php_exe.exists() || php_cgi.exists();

    let mut version = String::new();
    let mut loaded_ini = String::new();
    let mut loaded_exts = HashSet::new();
    let mut dll_available_exts = HashSet::new();
    let mut probe_error = String::new();

    if installed {
        for ext in list_php_extensions(&php_dir).unwrap_or_default() {
            let norm = normalize_ext_name(&ext.name);
            if ext.installed {
                dll_available_exts.insert(norm.clone());
            }
            if ext.enabled {
                loaded_exts.insert(norm);
            }
        }
        if php_exe.exists() {
            let mut cmd = Command::new(&php_exe);
            if php_ini.exists() {
                cmd.args(["-c", &php_ini.display().to_string()]);
            }
            cmd.args([
                "-r",
                "echo json_encode(['version'=>PHP_VERSION,'ini'=>php_ini_loaded_file(),'extensions'=>get_loaded_extensions()]);",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            match cmd.output() {
                Ok(out) if out.status.success() => {
                    let text = String::from_utf8_lossy(&out.stdout);
                    if let Ok(parsed) = serde_json::from_str::<Value>(text.trim()) {
                        version = parsed["version"].as_str().unwrap_or("").to_string();
                        loaded_ini = parsed["ini"].as_str().unwrap_or("").to_string();
                        if let Some(arr) = parsed["extensions"].as_array() {
                            loaded_exts.clear();
                            for item in arr {
                                if let Some(s) = item.as_str() {
                                    loaded_exts.insert(normalize_ext_name(s));
                                }
                            }
                        }
                    }
                }
                Ok(out) => {
                    probe_error = String::from_utf8_lossy(&out.stderr).trim().to_string();
                }
                Err(e) => {
                    probe_error = e.to_string();
                }
            }
        }
    }

    ProbedRuntime {
        id: php_id.to_string(),
        name,
        installed,
        php_dir,
        php_exe,
        php_ini,
        loaded_ini,
        version,
        loaded_exts,
        dll_available_exts,
        probe_error,
    }
}

#[derive(Clone)]
struct Requirement {
    kind: String,
    extension: String,
    source: String,
    package_version: String,
    requirement: String,
    constraint: String,
}

fn collect_reqs_from_map(
    out: &mut Vec<Requirement>,
    map: &serde_json::Map<String, Value>,
    source: &str,
    package_version: &str,
) {
    for (k, v) in map {
        let Some(constraint) = v.as_str() else { continue };
        if k == "php" {
            out.push(Requirement {
                kind: "php".into(),
                extension: String::new(),
                source: source.to_string(),
                package_version: package_version.to_string(),
                requirement: "php".into(),
                constraint: constraint.to_string(),
            });
        } else if let Some(ext) = k.strip_prefix("ext-") {
            out.push(Requirement {
                kind: "extension".into(),
                extension: normalize_ext_name(ext),
                source: source.to_string(),
                package_version: package_version.to_string(),
                requirement: k.to_string(),
                constraint: constraint.to_string(),
            });
        }
    }
}

fn run_readonly_composer_platform_check(
    php_rt: &ProbedRuntime,
    phar: &Path,
    site_dir: &Path,
    has_lock: bool,
) -> Option<Vec<Value>> {
    if !php_rt.php_exe.exists() || !phar.exists() || !site_dir.join("composer.json").exists() {
        return None;
    }
    let mut cmd = Command::new(&php_rt.php_exe);
    cmd.arg(phar)
        .arg("check-platform-reqs")
        .arg("--no-plugins")
        .arg("--no-scripts")
        .arg("--no-interaction")
        .arg("--format=json");
    if has_lock {
        cmd.arg("--lock");
    }
    cmd.current_dir(site_dir)
        .env("PHPRC", &php_rt.php_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str::<Vec<Value>>(text.trim()).ok()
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
    let is_nasani = site.site_type == "nasani";
    let current = probe_php_runtime(paths, php_id, services.get(php_id));

    let site_dir = Path::new(&site.directory);
    let composer_json_path = site_dir.join("composer.json");
    let composer_lock_path = site_dir.join("composer.lock");
    let has_composer_json = composer_json_path.exists();
    let has_composer_lock = composer_lock_path.exists();

    let mut reqs: Vec<Requirement> = Vec::new();
    let mut required_php = String::new();
    let mut required_exts_set = BTreeSet::new();
    let mut composer_notes: Vec<String> = Vec::new();

    if has_composer_json {
        if let Ok(raw) = fs::read_to_string(&composer_json_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(req) = val.get("require").and_then(|v| v.as_object()) {
                    if let Some(p) = req.get("php").and_then(|v| v.as_str()) {
                        required_php = p.to_string();
                    }
                    collect_reqs_from_map(&mut reqs, req, "composer.json", "require");
                }
                if let Some(req_dev) = val.get("require-dev").and_then(|v| v.as_object()) {
                    collect_reqs_from_map(&mut reqs, req_dev, "composer.json", "require-dev");
                }
                if let Some(plat) = val
                    .get("config")
                    .and_then(|c| c.get("platform"))
                    .and_then(|v| v.as_object())
                {
                    if let Some(p) = plat.get("php").and_then(|v| v.as_str()) {
                        composer_notes.push(format!("composer.json config.platform.php = {}", p));
                    }
                }
            }
        }
    }

    if has_composer_lock {
        if let Ok(raw) = fs::read_to_string(&composer_lock_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                for section in ["packages", "packages-dev"] {
                    if let Some(pkgs) = val.get(section).and_then(|v| v.as_array()) {
                        for pkg in pkgs {
                            let pkg_name = pkg.get("name").and_then(|v| v.as_str()).unwrap_or(section);
                            let pkg_ver = pkg.get("version").and_then(|v| v.as_str()).unwrap_or("");
                            if let Some(req) = pkg.get("require").and_then(|v| v.as_object()) {
                                collect_reqs_from_map(&mut reqs, req, pkg_name, pkg_ver);
                            }
                        }
                    }
                }
                for plat_key in ["platform", "platform-dev"] {
                    if let Some(plat) = val.get(plat_key).and_then(|v| v.as_object()) {
                        collect_reqs_from_map(&mut reqs, plat, "composer.lock", plat_key);
                    }
                }
            }
        }
    }

    for r in &reqs {
        if r.kind == "extension" {
            required_exts_set.insert(r.extension.clone());
        }
    }

    let phar = paths.bin.join("composer").join("composer.phar");
    let composer_present = phar.exists();
    let mut composer_check_mode = "static".to_string();
    let mut issues: Vec<Value> = Vec::new();
    let mut unknowns: Vec<String> = Vec::new();
    let mut seen_issue_keys: HashSet<String> = HashSet::new();

    if is_nasani {
        composer_check_mode = "static_nasani".into();
        composer_notes.push(
            "Dự án NASANI: chỉ kiểm tra tĩnh, không tự động chạy Composer CLI.".into(),
        );
    } else if has_composer_json && composer_present && current.installed {
        if let Some(items) =
            run_readonly_composer_platform_check(&current, &phar, site_dir, has_composer_lock)
        {
            composer_check_mode = "composer_readonly".into();
            for item in items {
                let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if status == "failed" || status == "missing" {
                    let req_name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let constraint = item.get("required").and_then(|v| v.as_str()).unwrap_or("");
                    let actual = item.get("version").and_then(|v| v.as_str()).unwrap_or("");
                    let is_ext = req_name.starts_with("ext-");
                    let ext_name = if is_ext {
                        normalize_ext_name(req_name)
                    } else {
                        String::new()
                    };
                    let dll_avail = is_ext && current.dll_available_exts.contains(&ext_name);
                    let key = format!("composer:{}", req_name);
                    if seen_issue_keys.insert(key) {
                        issues.push(json!({
                            "kind": if is_ext { "extension" } else { "php" },
                            "extension": ext_name,
                            "source": "composer",
                            "packageVersion": "",
                            "requirement": req_name,
                            "constraint": constraint,
                            "actual": actual,
                            "dllAvailable": dll_avail,
                            "canEnableInIni": dll_avail,
                            "phpId": php_id,
                            "message": format!("{} yêu cầu {} (hiện tại: {})", req_name, constraint, if actual.is_empty() { "thiếu" } else { actual })
                        }));
                    }
                }
            }
        }
    }

    if !current.installed {
        issues.push(json!({
            "kind": "php",
            "extension": "",
            "source": "runtime",
            "packageVersion": "",
            "requirement": php_id,
            "constraint": "",
            "actual": "",
            "dllAvailable": false,
            "canEnableInIni": false,
            "phpId": php_id,
            "message": format!("Phiên bản {} chưa được cài đặt.", current.name)
        }));
    } else {
        for r in &reqs {
            if r.kind == "php" {
                let cmp_ver = if current.version.is_empty() {
                    ""
                } else {
                    current.version.as_str()
                };
                if !cmp_ver.is_empty() {
                    match satisfies_semver(cmp_ver, &r.constraint) {
                        Some(true) => {}
                        Some(false) => {
                            let key = format!("php:{}:{}", r.source, r.constraint);
                            if seen_issue_keys.insert(key) && !seen_issue_keys.contains("composer:php") {
                                issues.push(json!({
                                    "kind": "php",
                                    "extension": "",
                                    "source": r.source,
                                    "packageVersion": r.package_version,
                                    "requirement": "php",
                                    "constraint": r.constraint,
                                    "actual": cmp_ver,
                                    "dllAvailable": false,
                                    "canEnableInIni": false,
                                    "phpId": php_id,
                                    "message": format!("Yêu cầu PHP {} nhưng {} là {}", r.constraint, current.name, cmp_ver)
                                }));
                            }
                        }
                        None => {
                            let msg = format!("{} ({}): php {}", r.source, r.package_version, r.constraint);
                            if !unknowns.contains(&msg) {
                                unknowns.push(msg);
                            }
                        }
                    }
                }
            } else if r.kind == "extension" && !current.loaded_exts.contains(&r.extension) {
                let key = format!("ext:{}", r.extension);
                if seen_issue_keys.insert(key) && !seen_issue_keys.contains(&format!("composer:ext-{}", r.extension)) {
                    let dll_avail = current.dll_available_exts.contains(&r.extension);
                    issues.push(json!({
                        "kind": "extension",
                        "extension": r.extension,
                        "source": r.source,
                        "packageVersion": r.package_version,
                        "requirement": r.requirement,
                        "constraint": r.constraint,
                        "actual": "thiếu",
                        "dllAvailable": dll_avail,
                        "canEnableInIni": dll_avail,
                        "phpId": php_id,
                        "message": if dll_avail {
                            format!("Thiếu extension '{}' (DLL có sẵn, có thể bật trong php.ini).", r.extension)
                        } else {
                            format!("Thiếu extension '{}' (chưa có DLL trong {}).", r.extension, current.name)
                        }
                    }));
                }
            }
        }
    }

    let missing_exts: Vec<String> = required_exts_set
        .iter()
        .filter(|e| !current.loaded_exts.contains(*e))
        .cloned()
        .collect();

    let all_sites = load_sites(paths, settings).unwrap_or_default();
    let shared_ini_impact: Vec<String> = all_sites
        .iter()
        .filter(|s| s.name != site.name && s.php == php_id)
        .map(|s| s.name.clone())
        .collect();

    let mut php_ids: Vec<&ServiceManifest> = services.values().filter(|m| m.is_php()).collect();
    php_ids.sort_by(|a, b| a.id.cmp(&b.id));
    let mut compatible_runtimes = Vec::new();
    for rt_manifest in php_ids {
        let probed = if rt_manifest.id == php_id {
            probe_php_runtime(paths, &rt_manifest.id, Some(rt_manifest))
        } else {
            probe_php_runtime(paths, &rt_manifest.id, Some(rt_manifest))
        };
        if !probed.installed {
            continue;
        }
        let rt_missing: Vec<String> = required_exts_set
            .iter()
            .filter(|e| !probed.loaded_exts.contains(*e))
            .cloned()
            .collect();
        let php_ok = if !required_php.is_empty() && !probed.version.is_empty() {
            satisfies_semver(&probed.version, &required_php).unwrap_or(true)
        } else {
            true
        };
        let shared_with: Vec<String> = all_sites
            .iter()
            .filter(|s| s.name != site.name && s.php == probed.id)
            .map(|s| s.name.clone())
            .collect();
        compatible_runtimes.push(json!({
            "id": probed.id,
            "name": probed.name,
            "version": probed.version,
            "current": probed.id == php_id,
            "fullyCompatible": php_ok && rt_missing.is_empty(),
            "missingExtensions": rt_missing,
            "sharedWithSites": shared_with
        }));
    }

    let cli_detail = if !current.installed {
        format!("Chưa cài {}.", current.name)
    } else if !current.version.is_empty() {
        format!(
            "PHP {} ({}){}",
            current.version,
            current.id,
            if composer_present { " · Composer sẵn sàng" } else { " · Chưa cài Composer" }
        )
    } else {
        format!("Đã cài {} (chưa dò được CLI version).", current.name)
    };

    Ok(json!({
        "ok": current.installed && issues.is_empty(),
        "siteName": site.name,
        "siteType": site.site_type,
        "isNasani": is_nasani,
        "sitePhp": php_id,
        "defaultPhp": settings.php_runtime,
        "phpId": php_id,
        "phpInstalled": current.installed,
        "requiredPhp": required_php,
        "requiredExtensions": required_exts_set.into_iter().collect::<Vec<_>>(),
        "missingExtensions": missing_exts,
        "composerAllowed": !is_nasani,
        "composerCheckMode": composer_check_mode,
        "composerNotes": composer_notes,
        "hasComposerJson": has_composer_json,
        "hasComposerLock": has_composer_lock,
        "currentRuntime": {
            "id": current.id,
            "name": current.name,
            "version": current.version,
            "installed": current.installed,
            "phpIni": current.php_ini.display().to_string(),
            "loadedIni": current.loaded_ini,
            "probeError": current.probe_error
        },
        "issues": issues,
        "unknowns": unknowns,
        "compatibleRuntimes": compatible_runtimes,
        "sharedIniImpact": shared_ini_impact,
        "cliCheck": {
            "ok": current.installed && current.php_exe.exists(),
            "phpId": current.id,
            "phpExe": current.php_exe.display().to_string(),
            "phprc": current.php_dir.display().to_string(),
            "composerPresent": composer_present,
            "detail": cli_detail
        }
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
        steps: Vec::new(),
        env_report: None,
        ui_actions: Vec::new(),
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

pub fn reset_launch_session(
    sessions: &mut HashMap<String, LaunchSession>,
    session_id: &str,
) -> Result<bool> {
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
        assert_eq!(satisfies_semver("8.4.0", "~8.3"), Some(true));
        assert_eq!(satisfies_semver("8.3.0", "^8.2 || ^8.3"), Some(true));
        assert_eq!(satisfies_semver("8.2.5", "8.1 - 8.3"), Some(true));
        assert_eq!(satisfies_semver("8.4.0", "8.2.*"), Some(false));
        assert_eq!(satisfies_semver("8.2.9", "8.2.*"), Some(true));
        assert_eq!(satisfies_semver("8.2.0", "dev-main"), None);
    }
}
