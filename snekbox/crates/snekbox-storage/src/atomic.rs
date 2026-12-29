use snekbox_core::{SnekBoxError, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

pub fn read_json_strict<T: DeserializeOwned>(file: &Path) -> Result<T> {
    let raw = fs::read_to_string(file)?;
    serde_json::from_str(&raw).map_err(|e| {
        SnekBoxError::Validation(format!(
            "Tệp JSON bị lỗi cú pháp ({}): {}",
            file.display(),
            e
        ))
    })
}

pub fn write_text_atomic(file: &Path, content: &str, keep_backup: bool) -> Result<()> {
    write_atomic(file, keep_backup, |handle| Ok(handle.write_all(content.as_bytes())?))
}

fn write_atomic(file: &Path, keep_backup: bool, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    if keep_backup && file.exists() {
        let bak_name = format!(
            "{}.bak",
            file.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_string())
        );
        let _ = fs::copy(file, file.with_file_name(bak_name));
    }
    let tmp_name = format!(
        ".{}.{}.{}.tmp",
        file.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string()),
        std::process::id(),
        uuid::Uuid::new_v4().simple(),
    );
    let tmp = file.with_file_name(tmp_name);
    let result: Result<()> = (|| {
        let mut handle = File::create(&tmp)?;
        write(&mut handle)?;
        handle.sync_all()?;
        drop(handle);
        fs::rename(&tmp, file)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn write_json_atomic<T: Serialize>(file: &Path, value: &T, keep_backup: bool) -> Result<()> {
    write_atomic(file, keep_backup, |handle| {
        let mut out = BufWriter::new(handle);
        serde_json::to_writer_pretty(&mut out, value)?;
        out.write_all(b"\n")?;
        out.flush()?;
        Ok(())
    })
}
