use snekbox_core::{sanitize_secret_text, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const DEFAULT_LIMIT: usize = 200;
const DEFAULT_MAX_BYTES: u64 = 2 * 1024 * 1024;
const DEFAULT_TAIL_WINDOW: u64 = 256 * 1024;
const LOG_ANCHOR_BYTES: u64 = 128;
const LONG_LOG_PREVIEW_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceLogCursor {
    path: PathBuf,
    offset: u64,
    anchor: String,
    created_at_millis: Option<u64>,
    partial: bool,
    #[serde(default)]
    observed_size: u64,
    #[serde(default)]
    modified_at: Option<String>,
}

#[derive(Serialize)]
pub struct ServiceLogDelta {
    lines: Vec<String>,
    cursor: Option<ServiceLogCursor>,
    skipped: bool,
    reset: bool,
}

impl ServiceLogDelta {
    pub fn content_bytes(&self) -> u64 {
        self.lines.iter().map(|line| line.len() as u64).sum()
    }
}

pub struct ServiceLogger {
    file: PathBuf,
    limit: usize,
    max_bytes: u64,
    current_bytes: u64,
    lines: VecDeque<String>,
}

fn read_tail_text(file: &Path, tail_window: u64) -> (String, u64) {
    let Ok(meta) = fs::metadata(file) else {
        return (String::new(), 0);
    };
    let size = meta.len();
    let Ok(mut f) = File::open(file) else {
        return (String::new(), size);
    };
    let start = size.saturating_sub(tail_window);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return (String::new(), size);
    }
    let mut buf = Vec::new();
    if f.take(size - start).read_to_end(&mut buf).is_err() {
        return (String::new(), size);
    }
    (String::from_utf8_lossy(&buf).into_owned(), size)
}

impl ServiceLogger {
    pub fn open(dir: &Path, id: &str) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let file = dir.join(format!("{}.log", id));
        let (text, current_bytes) = if file.exists() {
            read_tail_text(&file, DEFAULT_TAIL_WINDOW)
        } else {
            (String::new(), 0)
        };
        let mut lines: VecDeque<String> = text
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .collect();
        while lines.len() > DEFAULT_LIMIT {
            lines.pop_front();
        }
        Ok(Self {
            file,
            limit: DEFAULT_LIMIT,
            max_bytes: DEFAULT_MAX_BYTES,
            current_bytes,
            lines,
        })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn write(&mut self, line: &str) -> String {
        let cleaned = sanitize_secret_text(line)
            .replace(['\r', '\n'], " ");
        if cleaned.trim().is_empty() {
            return String::new();
        }
        self.lines.push_back(cleaned.clone());
        while self.lines.len() > self.limit {
            self.lines.pop_front();
        }
        let row = format!("{}\n", cleaned);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = f.write_all(row.as_bytes());
        }
        self.current_bytes += row.len() as u64;
        if self.current_bytes > self.max_bytes {
            let compact = self
                .lines
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            if fs::write(&self.file, compact.as_bytes()).is_ok() {
                self.current_bytes = compact.len() as u64;
            }
        }
        cleaned
    }

    pub fn tail(&self, count: usize) -> Vec<String> {
        let take = count.min(self.lines.len());
        self.lines
            .iter()
            .skip(self.lines.len() - take)
            .cloned()
            .collect()
    }

    pub fn clear(&mut self) -> Result<()> {
        self.lines.clear();
        self.current_bytes = 0;
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&self.file, "")?;
        Ok(())
    }
}

pub fn read_log_tail(file: &Path, count: usize) -> Vec<String> {
    if !file.exists() {
        return Vec::new();
    }
    let (text, _) = read_tail_text(file, DEFAULT_TAIL_WINDOW);
    let mut lines = text.lines().rev().filter(|l| !l.is_empty()).take(count)
        .map(sanitize_secret_text).collect::<Vec<_>>();
    lines.reverse();
    lines
}

fn read_log_anchor(file: &mut File, offset: u64) -> io::Result<String> {
    let size = offset.min(LOG_ANCHOR_BYTES);
    file.seek(SeekFrom::Start(offset - size))?;
    let mut anchor = [0; LOG_ANCHOR_BYTES as usize];
    file.read_exact(&mut anchor[..size as usize])?;
    Ok(hex::encode(Sha256::digest(&anchor[..size as usize])))
}

pub fn read_service_log_delta(
    path: &Path,
    previous: Option<&ServiceLogCursor>,
    count: usize,
) -> Result<ServiceLogDelta> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ServiceLogDelta { lines: Vec::new(), cursor: None, skipped: false, reset: previous.is_some() });
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    let size = metadata.len();
    let created_at_millis = metadata.created().ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|time| u64::try_from(time.as_millis()).ok());
    let modified_at = metadata.modified().ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|time| time.as_nanos().to_string());
    let candidate = previous.filter(|cursor| cursor.path.as_path() == path
        && cursor.created_at_millis == created_at_millis && cursor.offset <= size);
    let valid = match candidate {
        Some(cursor) if read_log_anchor(&mut file, cursor.offset)? == cursor.anchor => Some(cursor),
        _ => None,
    };
    if let Some(cursor) = valid {
        if cursor.offset == size || (modified_at.is_some() && cursor.modified_at == modified_at && cursor.observed_size == size) {
            return Ok(ServiceLogDelta { lines: Vec::new(), cursor: Some(cursor.clone()), skipped: false, reset: false });
        }
    }
    let available = valid.map_or(0, |cursor| cursor.offset);
    let start = available.max(size.saturating_sub(DEFAULT_TAIL_WINDOW));
    let starts_mid_line = if start > available {
        file.seek(SeekFrom::Start(start - 1))?;
        let mut previous_byte = [0];
        file.read_exact(&mut previous_byte)?;
        previous_byte[0] != b'\n'
    } else {
        false
    };
    let discard_prefix = starts_mid_line || (start == available && valid.is_some_and(|cursor| cursor.partial));
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    (&mut file).take(size - start).read_to_end(&mut bytes)?;
    let first_newline = bytes.iter().position(|byte| *byte == b'\n');
    let end = bytes.iter().rposition(|byte| *byte == b'\n').map_or(0, |i| i + 1);
    let begin = if discard_prefix { first_newline.map_or(end, |i| i + 1) } else { 0 };
    let can_preview_prefix = valid.is_some_and(|cursor| !cursor.partial) || (valid.is_none() && start == 0);
    let clipped = if can_preview_prefix && size - available >= DEFAULT_TAIL_WINDOW {
        if start == available {
            first_newline.is_none().then(|| preview_long_log_line(&bytes))
        } else {
            read_oversized_prefix(&mut file, available)?
        }
    } else {
        None
    };
    let mut records = bytes[begin..end]
        .rsplit(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty());
    let mut lines = records.by_ref().take(count)
        .map(|line| {
            let mut visible = sanitize_secret_text(&String::from_utf8_lossy(line));
            if visible.len() > LONG_LOG_PREVIEW_BYTES {
                visible.truncate(visible.floor_char_boundary(LONG_LOG_PREVIEW_BYTES));
                visible.push_str(" […]");
            }
            visible
        })
        .collect::<Vec<_>>();
    let truncated = clipped.is_some();
    if lines.len() < count {
        lines.extend(clipped);
    }
    lines.reverse();
    let skipped = truncated || (valid.is_some() && (start > available || records.next().is_some()));
    let discarding = first_newline.is_none() && (discard_prefix || truncated);
    let offset = start + if discarding { bytes.len() as u64 } else { end as u64 };
    Ok(ServiceLogDelta {
        lines,
        cursor: Some(ServiceLogCursor {
            path: path.to_path_buf(),
            offset,
            anchor: read_log_anchor(&mut file, offset)?,
            created_at_millis,
            partial: discarding,
            observed_size: size,
            modified_at,
        }),
        skipped,
        reset: valid.is_none() && previous.is_some(),
    })
}

fn read_oversized_prefix(file: &mut File, start: u64) -> io::Result<Option<String>> {
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::new(file.take(DEFAULT_TAIL_WINDOW));
    let mut preview = Vec::new();
    let mut scanned = 0;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.contains(&b'\n') {
            return Ok(None);
        }
        if bytes.is_empty() {
            return Ok((scanned == DEFAULT_TAIL_WINDOW).then(|| preview_long_log_line(&preview)));
        }
        preview.extend_from_slice(&bytes[..bytes.len().min(LONG_LOG_PREVIEW_BYTES - preview.len())]);
        let bytes_read = bytes.len();
        reader.consume(bytes_read);
        scanned += bytes_read as u64;
    }
}

fn preview_long_log_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(LONG_LOG_PREVIEW_BYTES)]);
    let complete = text.rsplit_once(char::is_whitespace).map_or("", |(prefix, _)| prefix);
    let visible = complete.find("-----BEGIN ").map_or(complete, |index| &complete[..index]);
    format!("{} […]", sanitize_secret_text(visible))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_service_line_keeps_its_prefix_and_releases_next_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("service.log");
        fs::write(&path, "original\n").unwrap();
        let first = read_service_log_delta(&path, None, 100).unwrap();
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        write!(file, "error: {}", "x".repeat(DEFAULT_TAIL_WINDOW as usize * 2)).unwrap();
        let long = read_service_log_delta(&path, first.cursor.as_ref(), 100).unwrap();
        assert_eq!(long.lines.len(), 1);
        assert!(long.lines[0].starts_with("error: "));
        assert!(long.lines[0].ends_with(" […]"));
        assert!(long.cursor.as_ref().unwrap().partial);
        write!(file, "finish\nnext\n").unwrap();
        let next = read_service_log_delta(&path, long.cursor.as_ref(), 100).unwrap();
        assert_eq!(next.lines, ["next"]);
        assert!(!next.cursor.unwrap().partial);
    }

    #[test]
    fn service_log_delta_keeps_the_latest_complete_lines_within_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("service.log");
        fs::write(&path, "original\n").unwrap();
        let first = read_service_log_delta(&path, None, 2).unwrap();
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        write!(file, "older\r\n\r\nnewer\nlatest\nunfinished").unwrap();

        let delta = read_service_log_delta(&path, first.cursor.as_ref(), 2).unwrap();
        assert_eq!(delta.lines, ["newer", "latest"]);
        assert!(delta.skipped);
        assert!(!delta.reset);
        let quiet = read_service_log_delta(&path, delta.cursor.as_ref(), 2).unwrap();
        assert!(quiet.lines.is_empty());
        assert!(!quiet.skipped);

        writeln!(file, " and complete").unwrap();
        let next = read_service_log_delta(&path, quiet.cursor.as_ref(), 2).unwrap();
        assert_eq!(next.lines, ["unfinished and complete"]);
        assert!(!next.skipped);
    }

    #[test]
    fn service_log_cursor_keeps_partial_lines_and_detects_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apache.log");
        fs::write(&path, "old\nlatest\nchưa xong").unwrap();
        let first = read_service_log_delta(&path, None, 1).unwrap();
        assert_eq!(first.lines, ["latest"]);
        let quiet = read_service_log_delta(&path, first.cursor.as_ref(), 1).unwrap();
        assert!(quiet.lines.is_empty());

        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, " tiếng Việt").unwrap();
        drop(file);
        let second = read_service_log_delta(&path, quiet.cursor.as_ref(), 1).unwrap();
        assert_eq!(second.lines, ["chưa xong tiếng Việt"]);

        fs::write(&path, "reset\n").unwrap();
        let reset = read_service_log_delta(&path, second.cursor.as_ref(), 1).unwrap();
        assert!(reset.reset);
        assert_eq!(reset.lines, ["reset"]);
        fs::remove_file(&path).unwrap();
        let removed = read_service_log_delta(&path, reset.cursor.as_ref(), 1).unwrap();
        assert!(removed.reset);
        assert!(removed.cursor.is_none());
    }
}
