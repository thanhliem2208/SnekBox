use snekbox_core::{Result, SiteRecord};
use snekbox_storage::WorkspacePaths;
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
const MAX_GROUP_BYTES: usize = 512 * 1024;
const MAX_LOG_LINE_BYTES: usize = 8 * 1024;
const MAX_TRACE_FRAMES: usize = 24;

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
    #[serde(default)]
    pub partial: bool,
    #[serde(default)]
    pub created_at_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<ParsedEvent>,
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

fn creation_time(metadata: &fs::Metadata) -> Option<u64> {
    metadata.created().ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|time| u64::try_from(time.as_millis()).ok())
}

fn is_partial_at(path: &Path, offset: u64) -> bool {
    if offset == 0 { return false; }
    let Ok(mut file) = File::open(path) else { return false; };
    let mut byte = [0];
    file.seek(SeekFrom::Start(offset - 1)).is_ok() && file.read_exact(&mut byte).is_ok() && byte[0] != b'\n'
}

struct LogChunk {
    bytes: Vec<u8>,
    next_offset: u64,
    partial: bool,
    clipped: bool,
}

fn read_log_chunk(
    path: &Path,
    start: u64,
    size: u64,
    discard_prefix: bool,
    follow: bool,
) -> Result<LogChunk> {
    if size <= start {
        return Ok(LogChunk { bytes: Vec::new(), next_offset: start, partial: discard_prefix, clipped: false });
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take((size - start).min(DEFAULT_TAIL_BYTES)).read_to_end(&mut bytes)?;
    let consumed = if follow {
        bytes.iter().rposition(|byte| *byte == b'\n').map(|i| i + 1).unwrap_or_else(|| {
            if bytes.len() as u64 == DEFAULT_TAIL_BYTES { bytes.len() } else { 0 }
        })
    } else {
        bytes.len()
    };
    let prefix = if discard_prefix {
        bytes[..consumed].iter().position(|byte| *byte == b'\n').map_or(consumed, |i| i + 1)
    } else {
        0
    };
    let partial = if consumed == 0 { discard_prefix } else { bytes[consumed - 1] != b'\n' };
    let clipped = follow && partial && !discard_prefix && consumed > 0;
    let kept = if clipped {
        let limit = consumed.min(MAX_LOG_LINE_BYTES);
        utf8_log_prefix(&bytes[..consumed], limit).len()
    } else if partial && follow {
        prefix
    } else {
        consumed
    };
    bytes.truncate(kept);
    bytes.drain(..prefix);
    Ok(LogChunk {
        bytes,
        next_offset: start + consumed as u64,
        partial,
        clipped,
    })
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
        let metadata = fs::metadata(&item.file_path).ok();
        let size = metadata.as_ref().map_or(0, |m| m.len());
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
                partial: is_partial_at(&item.file_path, size),
                created_at_millis: metadata.as_ref().and_then(creation_time),
                pending: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn log_chunk_advances_only_past_complete_lines() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"first\nsecond \xe1\xba").unwrap();
        let size = file.as_file().metadata().unwrap().len();
        let first = read_log_chunk(file.path(), 0, size, false, true).unwrap();
        assert_eq!(first.bytes.as_slice(), b"first\n");
        assert_eq!(first.next_offset, 6);
        assert!(!first.partial);
        file.write_all(b"\xbf\n").unwrap();
        let size = file.as_file().metadata().unwrap().len();
        let second = read_log_chunk(file.path(), first.next_offset, size, false, true).unwrap();
        assert_eq!(second.bytes.as_slice(), "second ế\n".as_bytes());
        assert_eq!(second.next_offset, size);
    }

    #[test]
    fn trace_split_across_chunks_is_grouped_once() {
        let first_line = b"PHP Warning: first\n";
        let header = b"PHP Fatal error: second\n";
        let first = LogChunk {
            bytes: [first_line.as_slice(), header.as_slice()].concat(),
            next_offset: (first_line.len() + header.len()) as u64,
            partial: false,
            clipped: false,
        };
        let mut events = Vec::new();
        let pending = visit_log_events(&first, "", None, |event| events.push(event));
        assert_eq!(events.len(), 1);

        let bytes = b"Stack trace:\n#0 /www/app.php(10): run()\n".to_vec();
        let second = LogChunk { next_offset: first.next_offset + bytes.len() as u64, bytes, partial: false, clipped: false };
        let last = visit_log_events(&second, "", pending, |event| events.push(event));
        events.extend(last);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].frames.len(), 1);
        assert_eq!(events[1].raw_sample.lines().count(), 3);
    }

    #[test]
    fn oversized_line_preserves_error_prefix_and_resumes_at_next_line() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        write!(file, "PHP Fatal error: {}\nPHP Warning: next\n", "x".repeat(DEFAULT_TAIL_BYTES as usize + 8)).unwrap();
        let size = file.as_file().metadata().unwrap().len();
        let first = read_log_chunk(file.path(), 0, size, false, true).unwrap();
        assert!(first.clipped);
        assert_eq!(first.bytes.len(), MAX_LOG_LINE_BYTES);
        let pending = visit_log_events(&first, "", None, |_| panic!("only one header"));
        let second = read_log_chunk(file.path(), first.next_offset, size, first.partial, true).unwrap();
        let mut events = Vec::new();
        let last = visit_log_events(&second, "", pending, |event| events.push(event));
        events.extend(last);
        assert_eq!(events.len(), 2);
        assert!(events[0].message.starts_with("PHP Fatal error:"));
        assert!(events[1].message.contains("next"));
        assert_eq!(second.next_offset, size);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ParsedEvent {
    event_type: String,
    severity: String,
    timestamp: String,
    message: String,
    referer_host: String,
    raw_sample: String,
    frames: Vec<Value>,
}

fn utf8_log_prefix(bytes: &[u8], limit: usize) -> &[u8] {
    let prefix = &bytes[..limit];
    if limit < bytes.len() {
        if let Err(error) = std::str::from_utf8(prefix) {
            if error.error_len().is_none() {
                return &prefix[..error.valid_up_to()];
            }
        }
    }
    prefix
}

fn visit_log_events(
    chunk: &LogChunk,
    project_dir: &str,
    mut current: Option<ParsedEvent>,
    mut visit: impl FnMut(ParsedEvent),
) -> Option<ParsedEvent> {
    for raw in chunk.bytes.split_inclusive(|byte| *byte == b'\n') {
        let limit = raw.len().min(MAX_LOG_LINE_BYTES);
        let text = String::from_utf8_lossy(utf8_log_prefix(raw, limit));
        let line = text.trim_end_matches(['\n', '\r']);
        let body = fcgid_payload(line).unwrap_or(line);
        let trimmed = body.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let continuation = trimmed.starts_with('#')
            || trimmed.starts_with("Stack trace:")
            || trimmed.starts_with("thrown in ")
            || trimmed.starts_with("Next ")
            || body.starts_with("  ")
            || body.starts_with('\t');
        if continuation {
            if let Some(event) = current.as_mut() {
                append_raw_sample(&mut event.raw_sample, line);
                push_frame_from_line(&mut event.frames, body, project_dir);
                continue;
            }
        }
        if let Some((event_type, severity, timestamp, message, referer_host)) = classify_header(line, trimmed) {
            if let Some(previous) = current.take() {
                visit(previous);
            }
            let mut frames = Vec::new();
            push_frame_from_line(&mut frames, &message, project_dir);
            let mut raw_sample = String::new();
            append_raw_sample(&mut raw_sample, line);
            current = Some(ParsedEvent {
                event_type, severity, timestamp, message, referer_host,
                raw_sample,
                frames,
            });
        }
    }
    current
}

fn append_raw_sample(sample: &mut String, line: &str) {
    const LIMIT: usize = 2000;
    if sample.len() < LIMIT {
        let bytes = line.floor_char_boundary(line.len().min(LIMIT - sample.len() - 1));
        sample.push_str(&line[..bytes]);
        sample.push('\n');
    }
}

fn fcgid_payload(line: &str) -> Option<&str> {
    if !line.contains("mod_fcgid:") {
        return None;
    }
    static FCGID_RE: OnceLock<Regex> = OnceLock::new();
    let regex = FCGID_RE.get_or_init(|| {
        Regex::new(r"mod_fcgid:\s+stderr:\s*(.+?)(?:,\s*referer:\s*https?://([^/:\s]+).*)?$").unwrap()
    });
    regex.captures(line)?.get(1).map(|capture| capture.as_str())
}

fn classify_header(line: &str, body: &str) -> Option<(String, String, String, String, String)> {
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
    Some((etype.into(), sev.into(), timestamp, body.to_owned(), referer_host))
}

fn push_frame_from_line(frames: &mut Vec<Value>, line: &str, project_dir: &str) {
    let actionable = |frame: &Value| frame["inProject"].as_bool() == Some(true) && frame["isVendor"].as_bool() != Some(true);
    if frames.len() >= MAX_TRACE_FRAMES && frames.iter().any(actionable) {
        return;
    }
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
        let call = cap[3].trim();
        let call = &call[..call.floor_char_boundary(call.len().min(512))];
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
    if frames.len() > MAX_TRACE_FRAMES {
        let newest = frames.pop().unwrap();
        if actionable(&newest) {
            frames[MAX_TRACE_FRAMES - 1] = newest;
        }
    }
}

struct LogSiteMatch {
    directory: String,
    directory_prefix: String,
    host: String,
    name_segment: String,
}

impl LogSiteMatch {
    fn new(site: &SiteRecord) -> Self {
        let directory = normalize_slash(&site.directory).trim_end_matches('/').to_owned();
        let directory_prefix = format!("{}/", directory);
        let name_segment = if site.name.is_empty() { String::new() } else {
            format!("/{}/", site.name.to_ascii_lowercase())
        };
        Self { directory, directory_prefix, host: site.host.to_ascii_lowercase(), name_segment }
    }

    fn matches(&self, host: &str, message: &str, frames: &[String]) -> bool {
        (!self.host.is_empty() && (self.host == host || message.contains(&self.host)))
            || (!self.directory.is_empty() && (message.contains(&self.directory)
                || frames.iter().any(|frame| frame.starts_with(&self.directory_prefix))))
            || (!self.name_segment.is_empty() && message.contains(&self.name_segment))
    }
}

enum LogAttribution {
    Project,
    OtherSite,
    Unknown,
}

fn log_attribution(event: &ParsedEvent, project: &LogSiteMatch, other_sites: &[LogSiteMatch]) -> LogAttribution {
    let message = normalize_slash(&event.message);
    let frames: Vec<_> = event.frames.iter().filter_map(|frame| frame["file"].as_str())
        .map(normalize_slash).collect();
    if project.matches(&event.referer_host, &message, &frames) {
        return LogAttribution::Project;
    }
    for site in other_sites {
        if site.matches(&event.referer_host, &message, &frames) {
            return LogAttribution::OtherSite;
        }
    }
    LogAttribution::Unknown
}

#[derive(Default)]
struct LogGroups {
    entries: Vec<Value>,
    index: HashMap<String, usize>,
    bytes: usize,
    dropped: usize,
}

fn finalize_event(
    event: ParsedEvent,
    source_label: &str,
    bucket: &mut LogGroups,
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
    let msg_prefix: String = event.message.chars().take(120).collect();
    let key = format!("{}|{}|{}|{}", event.event_type, target_file, target_line, msg_prefix);
    if let Some(&pos) = bucket.index.get(&key) {
        let entry = &mut bucket.entries[pos];
        let count = entry["count"].as_u64().unwrap_or(1) + 1;
        entry["count"] = json!(count);
        if !event.timestamp.is_empty() {
            entry["lastSeen"] = json!(event.timestamp);
        }
        return;
    }
    if bucket.entries.len() >= MAX_GROUPS {
        bucket.dropped += 1;
        return;
    }

    let blade_info = resolve_blade_mapping(&target_file, target_line);
    let raw_sample = event.raw_sample.trim_end_matches('\n');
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
        "rawSample": raw_sample
    });
    let bytes = group.to_string().len() + 32;
    if bucket.bytes + bytes > MAX_GROUP_BYTES {
        bucket.dropped += 1;
        return;
    }
    bucket.index.insert(key, bucket.entries.len());
    bucket.entries.push(group);
    bucket.bytes += bytes;
}

pub fn analyze_project_logs(
    paths: &WorkspacePaths,
    site: &SiteRecord,
    all_sites: &[SiteRecord],
    cursors: Option<&HashMap<String, LogCursor>>,
    mode: &str,
) -> Result<Value> {
    let files = discover_project_log_files(paths, site);
    let project_match = LogSiteMatch::new(site);
    let other_sites: Vec<_> = all_sites.iter().filter(|record| record.name != site.name)
        .map(LogSiteMatch::new).collect();
    let mut next_cursors = HashMap::new();
    let mut project_groups = LogGroups::default();
    let mut unattr_groups = LogGroups::default();
    let mut ignored_other_sites = 0usize;
    let mut rotated_files = Vec::new();
    let mut skipped_files = Vec::new();

    for item in files {
        let key = item.file_path.display().to_string();
        let Ok(metadata) = fs::metadata(&item.file_path) else { continue; };
        let size = metadata.len();
        let created_at_millis = creation_time(&metadata);
        let (hh, hl) = head_hash_n(&item.file_path, HEAD_HASH_BYTES);
        let prev = cursors.and_then(|c| c.get(&key));
        let (start, discard_prefix, pending) = if mode == "since" {
            if let Some(p) = prev {
                let prior_head = if p.head_len == hl {
                    hh.clone()
                } else {
                    head_hash_n(&item.file_path, p.head_len.min(HEAD_HASH_BYTES)).0
                };
                let replaced = p.created_at_millis.zip(created_at_millis).is_some_and(|(old, new)| old != new);
                if replaced || size < p.offset || (!p.head_hash.is_empty() && p.head_hash != prior_head) {
                    rotated_files.push(item.label.clone());
                    (0u64, false, None)
                } else {
                    (p.offset, p.partial, p.pending.clone())
                }
            } else {
                let start = size.saturating_sub(DEFAULT_TAIL_BYTES);
                (start, is_partial_at(&item.file_path, start), None)
            }
        } else {
            let start = size.saturating_sub(DEFAULT_TAIL_BYTES);
            (start, is_partial_at(&item.file_path, start), None)
        };
        let chunk = match read_log_chunk(&item.file_path, start, size, discard_prefix, mode == "since") {
            Ok(chunk) => chunk,
            Err(snekbox_core::SnekBoxError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if chunk.clipped {
            skipped_files.push(item.label.clone());
        }

        let mut finalize = |ev| {
            let attribution = if item.is_site_dedicated { LogAttribution::Project } else {
                log_attribution(&ev, &project_match, &other_sites)
            };
            match attribution {
                LogAttribution::Project => finalize_event(ev, &item.label, &mut project_groups),
                LogAttribution::OtherSite => ignored_other_sites += 1,
                LogAttribution::Unknown => finalize_event(ev, &item.label, &mut unattr_groups),
            }
        };
        let mut pending = visit_log_events(&chunk, &site.directory, pending, &mut finalize);
        if mode != "since" || chunk.next_offset >= size {
            if let Some(event) = pending.take() {
                finalize(event);
            }
        }

        next_cursors.insert(
            key.clone(),
            LogCursor {
                file_path: key,
                label: item.label,
                is_site_dedicated: item.is_site_dedicated,
                offset: chunk.next_offset,
                size,
                head_hash: hh,
                head_len: hl,
                partial: chunk.partial,
                created_at_millis,
                pending,
            },
        );
    }

    Ok(json!({
        "siteName": site.name,
        "projectGroups": project_groups.entries,
        "unattributedGroups": unattr_groups.entries,
        "omittedEvents": project_groups.dropped + unattr_groups.dropped,
        "ignoredOtherSites": ignored_other_sites,
        "rotatedFiles": rotated_files,
        "skippedFiles": skipped_files,
        "nextCursors": next_cursors,
        "cursors": next_cursors
    }))
}
