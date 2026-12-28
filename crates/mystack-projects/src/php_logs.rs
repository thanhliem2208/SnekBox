use mystack_core::{Result, SiteRecord};
use mystack_storage::WorkspacePaths;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const HEAD_HASH_BYTES: usize = 256;
const DEFAULT_TAIL_BYTES: u64 = 256 * 1024;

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

fn head_hash(file_path: &Path) -> (String, usize) {
    let Ok(mut f) = File::open(file_path) else {
        return (String::new(), 0);
    };
    let mut buf = vec![0u8; HEAD_HASH_BYTES];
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
    for name in ["php-error.log", "apache-error.log", "apache.log"] {
        out.push(DiscoveredLog {
            file_path: paths.logs.join(name),
            label: name.to_string(),
            is_site_dedicated: false,
        });
    }
    let site_dir = Path::new(&site.directory);
    if site_dir.exists() {
        let candidates = [
            "storage/logs/laravel.log",
            "wp-content/debug.log",
            "logs/error.log",
            "logs/php_error.log",
            "caches/error.log",
        ];
        for rel in candidates {
            let full = site_dir.join(rel);
            if full.exists() {
                out.push(DiscoveredLog {
                    file_path: full,
                    label: rel.to_string(),
                    is_site_dedicated: true,
                });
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
            head_hash(&item.file_path)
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

pub fn analyze_project_logs(
    paths: &WorkspacePaths,
    site: &SiteRecord,
    cursors: Option<&HashMap<String, LogCursor>>,
    mode: &str,
) -> Result<Value> {
    let files = discover_project_log_files(paths, site);
    let mut next_cursors = HashMap::new();
    let mut entries = Vec::new();
    static LOC_RE: OnceLock<Regex> = OnceLock::new();
    let loc_re = LOC_RE.get_or_init(|| Regex::new(r"([A-Za-z]:\\[^\s:()]+\.php|/[^\s:()]+\.php)(?::|\s+on\s+line\s+)(\d+)").unwrap());
    let mut groups: HashMap<String, usize> = HashMap::new();

    for item in files {
        let key = item.file_path.display().to_string();
        if !item.file_path.exists() {
            continue;
        }
        let size = fs::metadata(&item.file_path).map(|m| m.len()).unwrap_or(0);
        let (hh, hl) = head_hash(&item.file_path);
        let prev = cursors.and_then(|c| c.get(&key));
        let (start, rotated) = if mode == "since" {
            if let Some(p) = prev {
                if size < p.offset || (!p.head_hash.is_empty() && p.head_hash != hh) {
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
        let chunk = read_range_utf8(&item.file_path, start, size);
        for line in chunk.lines().filter(|l| !l.trim().is_empty()) {
            let is_err = line.contains("Fatal error")
                || line.contains("Parse error")
                || line.contains("Exception")
                || line.contains("ERROR")
                || line.contains("Warning");
            if !is_err && !item.is_site_dedicated {
                continue;
            }
            let lower_line = line.to_ascii_lowercase();
            let site_dir_lower = site.directory.to_ascii_lowercase();
            if !item.is_site_dedicated && !lower_line.contains(&site_dir_lower) && !lower_line.contains(&site.name) {
                continue;
            }
            let (file_loc, line_num) = loc_re
                .captures(line)
                .map(|c| (c[1].to_string(), c[2].parse::<u32>().unwrap_or(0)))
                .unwrap_or_default();
            let sig = format!("{}:{}", item.label, line.chars().take(120).collect::<String>());
            *groups.entry(sig).or_insert(0) += 1;
            entries.push(json!({
                "source": item.label,
                "message": line.chars().take(500).collect::<String>(),
                "filePath": file_loc,
                "line": line_num,
                "rotated": rotated
            }));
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

    let total = entries.len();
    entries.truncate(150);
    Ok(json!({
        "siteName": site.name,
        "total": total,
        "groupCount": groups.len(),
        "entries": entries,
        "cursors": next_cursors
    }))
}
