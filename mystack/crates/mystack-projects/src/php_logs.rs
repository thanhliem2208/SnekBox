use mystack_core::{Result, SiteRecord};
use mystack_storage::WorkspacePaths;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const HEAD_HASH_BYTES: usize = 256;
const DEFAULT_TAIL_BYTES: u64 = 256 * 1024;
const MAX_GROUPS: usize = 80;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogCursor {
    pub file_path: String,
    pub label: String,
    pub is_site_dedicated: bool,
    pub offset: u64,
    pub size: u64,
    pub head_hash: String,
    pub head_len: usize,
}

#[derive(Debug, Clone)]
pub struct DiscoveredLog {
    pub file_path: PathBuf,
    pub label: String,
    pub is_site_dedicated: bool,
}

fn head_hash_n(file_path: &Path, max_bytes: usize) -> (String, usize) {
    if max_bytes == 0 {
        return (String::new(), 0);
    }
    let Ok(mut f) = File::open(file_path) else {
        return (String::new(), 0);
    };
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return (String::new(), 0);
    }
    let mut hasher = Sha256::new();
    hasher.update(&buf[..n]);
    (hex::encode(hasher.finalize()), n)
}

fn read_range_utf8(file_path: &Path, start: u64, end: u64) -> String {
    if end <= start {
        return String::new();
    }
    let len = (end - start) as usize;
    let Ok(mut f) = File::open(file_path) else {
        return String::new();
    };
    let _ = f.seek(SeekFrom::Start(start));
    let mut buf = vec![0u8; len];
    let n = f.read(&mut buf).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

pub fn discover_project_log_files(paths: &WorkspacePaths, site: &SiteRecord) -> Vec<DiscoveredLog> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let push_unique = |out: &mut Vec<DiscoveredLog>, seen: &mut HashSet<String>, file_path: PathBuf, label: String, is_site_dedicated: bool| {
        let key = file_path.to_string_lossy().to_ascii_lowercase();
        if seen.insert(key) {
            out.push(DiscoveredLog {
                file_path,
                label,
                is_site_dedicated,
            });
        }
    };

    for dir in [paths.logs.clone(), paths.service_logs_dir()] {
        for name in ["php-error.log", "apache-error.log", "apache.log"] {
            let p = dir.join(name);
            if p.exists() {
                push_unique(&mut out, &mut seen, p, name.to_string(), false);
            }
        }
    }

    let site_dir = Path::new(&site.directory);
    if site_dir.exists() {
        for rel in [
            "storage/logs/laravel.log",
            "wp-content/debug.log",
            "logs/error.log",
            "logs/php_error.log",
            "caches/error.log",
        ] {
            let full = site_dir.join(rel);
            if full.exists() {
                push_unique(&mut out, &mut seen, full, rel.to_string(), true);
            }
        }
        let laravel_dir = site_dir.join("storage").join("logs");
        if laravel_dir.is_dir() {
            let mut dated: Vec<(String, PathBuf)> = fs::read_dir(&laravel_dir)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with("laravel-") && name.ends_with(".log") {
                        Some((name, e.path()))
                    } else {
                        None
                    }
                })
                .collect();
            dated.sort_by(|a, b| b.0.cmp(&a.0));
            for (name, p) in dated.into_iter().take(3) {
                push_unique(&mut out, &mut seen, p, format!("storage/logs/{}", name), true);
            }
        }
    }
    out
}

pub fn create_log_cursors(log_files: &[DiscoveredLog]) -> HashMap<String, LogCursor> {
    let mut map = HashMap::new();
    for item in log_files {
        let key = item.file_path.display().to_string();
        let size = fs::metadata(&item.file_path).map(|m| m.len()).unwrap_or(0);
        let (hh, hl) = if size > 0 {
            head_hash_n(&item.file_path, HEAD_HASH_BYTES)
        } else {
            (String::new(), 0)
        };
        map.insert(
            key.clone(),
            LogCursor {
                file_path: key,
                label: item.label.clone(),
                is_site_dedicated: item.is_site_dedicated,
                offset: size,
                size,
                head_hash: hh,
                head_len: hl,
            },
        );
    }
    map
}

fn normalize_slash(p: &str) -> String {
    p.replace('\\', "/").to_ascii_lowercase()
}

fn relative_to_project(project_dir: &str, file_path: &str) -> (String, bool) {
    let proj_norm = normalize_slash(project_dir).trim_end_matches('/').to_string();
    let file_norm = normalize_slash(file_path);
    if !proj_norm.is_empty() && file_norm.starts_with(&format!("{}/", proj_norm)) {
        let rel = file_path
            .replace('\\', "/")
            .chars()
            .skip(proj_norm.len() + 1)
            .collect::<String>();
        (rel, true)
    } else {
        (file_path.replace('\\', "/"), false)
    }
}

fn is_vendor_path(p: &str) -> bool {
    let low = normalize_slash(p);
    low.contains("/vendor/") || low.contains("/node_modules/")
}

fn is_compiled_view_path(p: &str) -> bool {
    let low = normalize_slash(p);
    low.ends_with(".php") && (low.contains("/storage/framework/views/") || low.contains("/caches/"))
}

fn resolve_blade_mapping(file_path: &str, target_line: u32) -> Option<Value> {
    if !is_compiled_view_path(file_path) {
        return None;
    }
    let p = Path::new(file_path);
    if !p.exists() {
        return Some(json!({
            "isCompiledView": true,
            "bladeMapped": false,
            "bladeLineMapped": false,
            "bladeFile": "",
            "bladeLine": 0,
            "bladeExists": false,
            "note": "Tệp view biên dịch không còn tồn tại."
        }));
    }
    let content = fs::read_to_string(p).ok()?;
    static PATH_RE: OnceLock<Regex> = OnceLock::new();
    let path_re = PATH_RE.get_or_init(|| Regex::new(r"/\*\*PATH\s+(.+?)\s+ENDPATH\*\*/").unwrap());
    static LINE_RE: OnceLock<Regex> = OnceLock::new();
    let line_re = LINE_RE.get_or_init(|| Regex::new(r"/\*\s*@line\s+(\d+)\s*\*/").unwrap());

    let blade_file = path_re
        .captures(&content)
        .map(|c| c[1].trim().to_string())
        .unwrap_or_default();
    if blade_file.is_empty() {
        return Some(json!({
            "isCompiledView": true,
            "bladeMapped": false,
            "bladeLineMapped": false,
            "bladeFile": "",
            "bladeLine": 0,
            "bladeExists": false,
            "note": "Không tìm thấy marker PATH trong view biên dịch."
        }));
    }
    let mut blade_line = 0u32;
    let mut blade_line_mapped = false;
    if target_line > 0 {
        for (idx, line) in content.lines().enumerate() {
            let line_no = (idx + 1) as u32;
            if line_no > target_line {
                break;
            }
            if let Some(cap) = line_re.captures(line) {
                if let Ok(n) = cap[1].parse::<u32>() {
                    blade_line = n;
                    blade_line_mapped = true;
                }
            }
        }
    }
    let blade_exists = Path::new(&blade_file).exists();
    Some(json!({
        "isCompiledView": true,
        "bladeMapped": true,
        "bladeLineMapped": blade_line_mapped,
        "bladeFile": blade_file,
        "bladeLine": blade_line,
        "bladeExists": blade_exists,
        "note": if blade_exists {
            if blade_line_mapped { "Ánh xạ từ view biên dịch Blade." } else { "Đã tìm thấy tệp Blade (chưa ánh xạ dòng)." }
        } else {
            "Tệp Blade gốc không còn tồn tại."
        }
    }))
}

struct ParsedEvent {
    event_type: String,
    severity: String,
    timestamp: String,
    message: String,
    referer_host: String,
    raw_lines: Vec<String>,
    frames: Vec<Value>,
}

fn classify_header(line: &str) -> Option<(String, String, String, String, String)> {
    static FCGID_RE: OnceLock<Regex> = OnceLock::new();
    let fcgid_re = FCGID_RE.get_or_init(|| {
        Regex::new(r"mod_fcgid:\s+stderr:\s*(.+?)(?:,\s*referer:\s*https?://([^/:\s]+).*)?$").unwrap()
    });
    static REFERER_RE: OnceLock<Regex> = OnceLock::new();
    let referer_re = REFERER_RE.get_or_init(|| Regex::new(r"referer:\s*https?://([^/:\s]+)").unwrap());
    static TS_RE: OnceLock<Regex> = OnceLock::new();
    let ts_re = TS_RE.get_or_init(|| Regex::new(r"^\[([^\]]+)\]").unwrap());
    static LARAVEL_RE: OnceLock<Regex> = OnceLock::new();
    let laravel_re = LARAVEL_RE.get_or_init(|| {
        Regex::new(r"^\[(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}[^\]]*)\]\s+[A-Za-z0-9_.-]+\.(ERROR|CRITICAL|ALERT|EMERGENCY|WARNING|NOTICE):\s*(.+)$").unwrap()
    });

    if let Some(cap) = laravel_re.captures(line) {
        let lvl = cap[2].to_ascii_uppercase();
        let sev = if matches!(lvl.as_str(), "WARNING" | "NOTICE") {
            "warning"
        } else {
            "error"
        };
        return Some((
            format!("Laravel {}", lvl),
            sev.into(),
            cap[1].to_string(),
            cap[3].trim().to_string(),
            String::new(),
        ));
    }

    let referer_host = referer_re
        .captures(line)
        .map(|c| c[1].to_ascii_lowercase())
        .unwrap_or_default();
    let timestamp = ts_re
        .captures(line)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let body = fcgid_re
        .captures(line)
        .map(|c| c[1].trim().to_string())
        .unwrap_or_else(|| line.trim().to_string());

    let (etype, sev) = if body.contains("Fatal error") {
        ("Fatal error", "error")
    } else if body.contains("Parse error") {
        ("Parse error", "error")
    } else if body.contains("Uncaught") || body.contains("Exception") {
        ("Uncaught Exception", "error")
    } else if body.contains("PHP Warning") || body.contains("Warning:") {
        ("Warning", "warning")
    } else if body.contains("PHP Notice") || body.contains("Deprecated") {
        ("Notice", "warning")
    } else if body.contains("ERROR") {
        ("Error", "error")
    } else {
        return None;
    };
    Some((etype.into(), sev.into(), timestamp, body, referer_host))
}

fn push_frame_from_line(frames: &mut Vec<Value>, line: &str, project_dir: &str) {
    static TRACE_RE: OnceLock<Regex> = OnceLock::new();
    let trace_re = TRACE_RE.get_or_init(|| {
        Regex::new(r"#\d+\s+([A-Za-z]:\\[^(\r\n]+\.php|/[^(\r\n]+\.php)\((\d+)\):\s*(.*)").unwrap()
    });
    static LOC_RE: OnceLock<Regex> = OnceLock::new();
    let loc_re = LOC_RE.get_or_init(|| {
        Regex::new(r"([A-Za-z]:\\[^\s:()]+\.php|/[^\s:()]+\.php)(?::|\s+on\s+line\s+)(\d+)").unwrap()
    });

    if let Some(cap) = trace_re.captures(line) {
        let file = cap[1].to_string();
        let line_no = cap[2].parse::<u32>().unwrap_or(0);
        let call = cap[3].trim().to_string();
        let (rel, in_proj) = relative_to_project(project_dir, &file);
        let exists = Path::new(&file).exists();
        frames.push(json!({
            "file": file,
            "line": line_no,
            "relativePath": rel,
            "call": call,
            "inProject": in_proj,
            "isVendor": is_vendor_path(&file),
            "exists": exists
        }));
    } else if let Some(cap) = loc_re.captures(line) {
        let file = cap[1].to_string();
        let line_no = cap[2].parse::<u32>().unwrap_or(0);
        let (rel, in_proj) = relative_to_project(project_dir, &file);
        let exists = Path::new(&file).exists();
        frames.push(json!({
            "file": file,
            "line": line_no,
            "relativePath": rel,
            "call": "",
            "inProject": in_proj,
            "isVendor": is_vendor_path(&file),
            "exists": exists
        }));
    }
}

fn site_matches(site: &SiteRecord, event: &ParsedEvent) -> bool {
    let dir_norm = normalize_slash(&site.directory).trim_end_matches('/').to_string();
    let host_low = site.host.to_ascii_lowercase();
    let name_low = site.name.to_ascii_lowercase();
    if !event.referer_host.is_empty() && !host_low.is_empty() && event.referer_host == host_low {
        return true;
    }
    for f in &event.frames {
        let file_norm = normalize_slash(f["file"].as_str().unwrap_or(""));
        if !dir_norm.is_empty() && file_norm.starts_with(&format!("{}/", dir_norm)) {
            return true;
        }
    }
    let msg_norm = normalize_slash(&event.message);
    if !dir_norm.is_empty() && msg_norm.contains(&dir_norm) {
        return true;
    }
    if !host_low.is_empty() && msg_norm.contains(&host_low) {
        return true;
    }
    if !name_low.is_empty() && msg_norm.contains(&format!("/{}/", name_low)) {
        return true;
    }
    false
}

fn finalize_event(
    event: ParsedEvent,
    site: &SiteRecord,
    source_label: &str,
    bucket: &mut Vec<Value>,
    index_map: &mut HashMap<String, usize>,
) {
    let target_frame = event
        .frames
        .iter()
        .find(|f| f["inProject"].as_bool() == Some(true) && f["isVendor"].as_bool() != Some(true))
        .or_else(|| event.frames.iter().find(|f| is_compiled_view_path(f["file"].as_str().unwrap_or(""))))
        .or_else(|| event.frames.iter().find(|f| f["inProject"].as_bool() == Some(true)))
        .or_else(|| event.frames.first());

    let vendor_only = !event.frames.is_empty()
        && event.frames.iter().all(|f| f["isVendor"].as_bool() == Some(true));

    let (target_file, target_line, target_rel, target_in_proj, target_exists) = if let Some(tf) = target_frame {
        (
            tf["file"].as_str().unwrap_or("").to_string(),
            tf["line"].as_u64().unwrap_or(0) as u32,
            tf["relativePath"].as_str().unwrap_or("").to_string(),
            tf["inProject"].as_bool().unwrap_or(false),
            tf["exists"].as_bool().unwrap_or(false),
        )
    } else {
        (String::new(), 0, String::new(), false, false)
    };
    let deleted = !target_file.is_empty() && target_in_proj && !target_exists;
    let blade_info = if !target_file.is_empty() {
        resolve_blade_mapping(&target_file, target_line)
    } else {
        None
    };

    let msg_prefix: String = event.message.chars().take(120).collect();
    let key = format!("{}|{}|{}|{}", event.event_type, target_file, target_line, msg_prefix);
    if let Some(&pos) = index_map.get(&key) {
        let count = bucket[pos]["count"].as_u64().unwrap_or(1) + 1;
        bucket[pos]["count"] = json!(count);
        if !event.timestamp.is_empty() {
            bucket[pos]["lastSeen"] = json!(event.timestamp);
        }
        return;
    }

    let raw_sample = event.raw_lines.join("\n");
    let group = json!({
        "key": key,
        "type": event.event_type,
        "severity": event.severity,
        "message": event.message.chars().take(500).collect::<String>(),
        "count": 1,
        "firstSeen": event.timestamp,
        "lastSeen": event.timestamp,
        "sourceLabel": source_label,
        "target": {
            "file": target_file,
            "line": target_line,
            "relativePath": target_rel,
            "inProject": target_in_proj,
            "exists": target_exists,
            "deleted": deleted
        },
        "vendorOnly": vendor_only,
        "bladeInfo": blade_info,
        "frames": event.frames,
        "rawSample": raw_sample.chars().take(2000).collect::<String>()
    });
    if bucket.len() < MAX_GROUPS {
        index_map.insert(key, bucket.len());
        bucket.push(group);
    }
    let _ = site;
}

pub fn analyze_project_logs(
    paths: &WorkspacePaths,
    site: &SiteRecord,
    all_sites: &[SiteRecord],
    cursors: Option<&HashMap<String, LogCursor>>,
    mode: &str,
) -> Result<Value> {
    let files = discover_project_log_files(paths, site);
    let mut next_cursors = HashMap::new();
    let mut project_groups = Vec::new();
    let mut project_idx = HashMap::new();
    let mut unattr_groups = Vec::new();
    let mut unattr_idx = HashMap::new();
    let mut ignored_other_sites = 0usize;
    let mut rotated_files = Vec::new();

    for item in files {
        let key = item.file_path.display().to_string();
        if !item.file_path.exists() {
            continue;
        }
        let size = fs::metadata(&item.file_path).map(|m| m.len()).unwrap_or(0);
        let prev = cursors.and_then(|c| c.get(&key));
        let (start, rotated) = if mode == "since" {
            if let Some(p) = prev {
                let (check_hash, _) = if p.head_len > 0 {
                    head_hash_n(&item.file_path, p.head_len)
                } else {
                    (String::new(), 0)
                };
                if size < p.offset || (!p.head_hash.is_empty() && p.head_hash != check_hash) {
                    rotated_files.push(item.label.clone());
                    (0u64, true)
                } else {
                    (p.offset, false)
                }
            } else {
                (size.saturating_sub(DEFAULT_TAIL_BYTES), false)
            }
        } else {
            (size.saturating_sub(DEFAULT_TAIL_BYTES), false)
        };
        let _ = rotated;
        let (hh, hl) = head_hash_n(&item.file_path, HEAD_HASH_BYTES);
        let chunk = read_range_utf8(&item.file_path, start, size);

        let mut events: Vec<ParsedEvent> = Vec::new();
        let mut current: Option<ParsedEvent> = None;
        for line in chunk.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let is_cont = line.trim_start().starts_with('#')
                || line.trim_start().starts_with("Stack trace:")
                || line.trim_start().starts_with("thrown in ")
                || line.trim_start().starts_with("Next ")
                || line.starts_with("  ")
                || line.starts_with('\t');
            if is_cont {
                if let Some(ref mut ev) = current {
                    ev.raw_lines.push(line.to_string());
                    push_frame_from_line(&mut ev.frames, line, &site.directory);
                    continue;
                }
            }
            if let Some((etype, sev, ts, msg, ref_host)) = classify_header(line) {
                if let Some(prev_ev) = current.take() {
                    events.push(prev_ev);
                }
                let mut frames = Vec::new();
                push_frame_from_line(&mut frames, &msg, &site.directory);
                current = Some(ParsedEvent {
                    event_type: etype,
                    severity: sev,
                    timestamp: ts,
                    message: msg,
                    referer_host: ref_host,
                    raw_lines: vec![line.to_string()],
                    frames,
                });
            }
        }
        if let Some(last_ev) = current.take() {
            events.push(last_ev);
        }

        for ev in events {
            if item.is_site_dedicated || site_matches(site, &ev) {
                finalize_event(ev, site, &item.label, &mut project_groups, &mut project_idx);
            } else if all_sites
                .iter()
                .any(|other| other.name != site.name && site_matches(other, &ev))
            {
                ignored_other_sites += 1;
            } else {
                finalize_event(ev, site, &item.label, &mut unattr_groups, &mut unattr_idx);
            }
        }

        next_cursors.insert(
            key.clone(),
            LogCursor {
                file_path: key,
                label: item.label,
                is_site_dedicated: item.is_site_dedicated,
                offset: size,
                size,
                head_hash: hh,
                head_len: hl,
            },
        );
    }

    Ok(json!({
        "siteName": site.name,
        "projectGroups": project_groups,
        "unattributedGroups": unattr_groups,
        "ignoredOtherSites": ignored_other_sites,
        "rotatedFiles": rotated_files,
        "nextCursors": next_cursors,
        "cursors": next_cursors
    }))
}
