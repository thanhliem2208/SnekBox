use snekbox_core::{SnekBoxError, Result};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fs::{self, File};
use std::io::Write;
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
        ".{}.{}.tmp",
        file.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string()),
        std::process::id()
    );
    let tmp = file.with_file_name(tmp_name);
    let mut handle = File::create(&tmp)?;
    handle.write_all(content.as_bytes())?;
    handle.sync_all()?;
    drop(handle);
    if let Err(err) = fs::rename(&tmp, file) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

pub fn write_json_atomic<T: Serialize>(file: &Path, value: &T, keep_backup: bool) -> Result<()> {
    let serialized = format!("{}\n", serde_json::to_string_pretty(value)?);
    write_text_atomic(file, &serialized, keep_backup)
}
