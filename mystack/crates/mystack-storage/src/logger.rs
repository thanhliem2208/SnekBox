use mystack_core::{sanitize_secret_text, Result};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const DEFAULT_LIMIT: usize = 200;
const DEFAULT_MAX_BYTES: u64 = 2 * 1024 * 1024;
const DEFAULT_TAIL_WINDOW: u64 = 256 * 1024;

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
    if size <= tail_window {
        return (fs::read_to_string(file).unwrap_or_default(), size);
    }
    let Ok(mut f) = File::open(file) else {
        return (String::new(), size);
    };
    let _ = f.seek(SeekFrom::Start(size - tail_window));
    let mut buf = vec![0u8; tail_window as usize];
    let n = f.read(&mut buf).unwrap_or(0);
    (String::from_utf8_lossy(&buf[..n]).into_owned(), size)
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
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| sanitize_secret_text(l))
        .collect();
    let skip = lines.len().saturating_sub(count);
    lines.into_iter().skip(skip).collect()
}
