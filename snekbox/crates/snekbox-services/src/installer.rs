use futures_util::StreamExt;
use snekbox_core::{
    render_template, valid_service_id, SnekBoxError, Result, ServiceManifest,
};
use snekbox_storage::WorkspacePaths;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;
use zip::ZipArchive;

pub fn safe_id(id: &str) -> Result<String> {
    valid_service_id(id)
}

fn find_archive_root(dir: &Path) -> PathBuf {
    let Ok(entries) = fs::read_dir(dir) else {
        return dir.to_path_buf();
    };
    let mut files = 0usize;
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type() {
            if ft.is_file() {
                files += 1;
            } else if ft.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    if files == 0 && folders.len() == 1 {
        folders.remove(0)
    } else {
        dir.to_path_buf()
    }
}

pub fn extract_zip_safe(archive_path: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|_| SnekBoxError::Validation("Không giải nén được ZIP. Chọn file ZIP hợp lệ.".into()))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| SnekBoxError::Validation(format!("Lỗi đọc mục ZIP: {}", e)))?;
        let Some(rel_path) = entry.enclosed_name() else {
            return Err(SnekBoxError::Security(
                "Phát hiện đường dẫn thoát khỏi thư mục đích trong file ZIP (Zip Slip).".into(),
            ));
        };
        let out_path = dest.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
        }
    }
    Ok(())
}

pub fn install_zip(
    archive: &Path,
    destination: &Path,
    zip_root: Option<&str>,
    check_files: &[String],
) -> Result<PathBuf> {
    if !archive.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy file archive.".into()));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| SnekBoxError::Validation("Đường dẫn cài đặt không hợp lệ.".into()))?;
    fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".snekbox-install-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&staging)?;

    let res = (|| -> Result<PathBuf> {
        extract_zip_safe(archive, &staging)?;
        let source = match zip_root {
            Some(r) if !r.trim().is_empty() => staging.join(r.trim()),
            _ => find_archive_root(&staging),
        };
        let canon_staging = fs::canonicalize(&staging)?;
        let canon_source = fs::canonicalize(&source)
            .map_err(|_| SnekBoxError::Validation("Thư mục gốc trong ZIP không tồn tại.".into()))?;
        if canon_source != canon_staging && !canon_source.starts_with(&canon_staging) {
            return Err(SnekBoxError::Security("Invalid archive root.".into()));
        }
        if !check_files.is_empty()
            && !check_files.iter().any(|f| source.join(f).exists())
        {
            return Err(SnekBoxError::Validation(
                "ZIP không chứa binary đúng loại. Chọn gói Windows x64 tương ứng.".into(),
            ));
        }
        if destination.exists() {
            let non_empty = fs::read_dir(destination)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false);
            if non_empty {
                return Err(SnekBoxError::Conflict(
                    "Thư mục cài đã có dữ liệu. Di chuyển bản cũ trước khi cài lại.".into(),
                ));
            }
            let _ = fs::remove_dir(destination);
        }
        if canon_source == canon_staging {
            fs::create_dir_all(destination)?;
            for entry in fs::read_dir(&source)? {
                let entry = entry?;
                fs::rename(entry.path(), destination.join(entry.file_name()))?;
            }
        } else {
            fs::rename(&source, destination)?;
        }
        Ok(destination.to_path_buf())
    })();

    let _ = fs::remove_dir_all(&staging);
    res
}

pub async fn download_archive<F>(url_str: &str, destination: &Path, mut on_progress: F) -> Result<PathBuf>
where
    F: FnMut(u64, u64) + Send,
{
    let parsed = Url::parse(url_str)
        .map_err(|_| SnekBoxError::Validation("URL tải không hợp lệ.".into()))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SnekBoxError::Security(
            "Dùng đường dẫn tải HTTPS trực tiếp đến ZIP.".into(),
        ));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let partial = destination.with_extension("part");
    let client = reqwest::Client::builder()
        .user_agent(concat!("SnekBox/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| SnekBoxError::Other(e.to_string()))?;

    let response = client
        .get(parsed)
        .send()
        .await
        .map_err(|e| SnekBoxError::Other(format!("Tải thất bại: {}", e)))?;
    if !response.status().is_success() || response.url().scheme() != "https" {
        let _ = fs::remove_file(&partial);
        return Err(SnekBoxError::Other(format!(
            "Tải ZIP thất bại (HTTP {}).",
            response.status().as_u16()
        )));
    }
    let total = response.content_length().unwrap_or(0);
    let mut received = 0u64;
    let mut out = File::create(&partial)?;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let data = match chunk {
            Ok(d) => d,
            Err(e) => {
                let _ = fs::remove_file(&partial);
                return Err(SnekBoxError::Other(format!("Lỗi truyền dữ liệu: {}", e)));
            }
        };
        if let Err(e) = out.write_all(&data) {
            let _ = fs::remove_file(&partial);
            return Err(e.into());
        }
        received += data.len() as u64;
        on_progress(received, total);
    }
    out.sync_all()?;
    drop(out);
    if let Err(e) = fs::rename(&partial, destination) {
        let _ = fs::remove_file(&partial);
        return Err(e.into());
    }
    Ok(destination.to_path_buf())
}

pub async fn apply_post_install(
    service: &ServiceManifest,
    paths: &WorkspacePaths,
    vars: &Value,
) -> Result<()> {
    let Some(ref post) = service.post_install else {
        return Ok(());
    };
    for tpl in &post.templates {
        let source = paths.bundled_root.join("resources").join(&tpl.from);
        let src_fallback = paths.bundled_root.join(&tpl.from);
        let actual_src = if source.exists() { source } else { src_fallback };
        if !actual_src.exists() {
            return Err(SnekBoxError::NotFound(format!(
                "Template does not exist: {}",
                tpl.from
            )));
        }
        let dest = paths.root.join(render_template(&tpl.to, vars));
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if !dest.exists() {
            let content = fs::read_to_string(&actual_src)?;
            fs::write(&dest, render_template(&content, vars))?;
        }
    }
    for dl in &post.downloads {
        let url = render_template(&dl.url, vars);
        let dest = paths.root.join(render_template(&dl.to, vars));
        download_archive(&url, &dest, |_, _| {}).await?;
    }
    Ok(())
}

pub async fn install_phar<F>(source: &str, destination: &Path, on_progress: F) -> Result<()>
where
    F: FnMut(u64, u64) + Send,
{
    if destination.exists() {
        return Err(SnekBoxError::Conflict(
            "Composer đã có dữ liệu. Di chuyển bản cũ trước khi cài lại.".into(),
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| SnekBoxError::Validation("Đường dẫn Composer không hợp lệ.".into()))?;
    fs::create_dir_all(parent)?;
    let staging_dir = parent.join(format!(".phar-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&staging_dir)?;
    let staging = staging_dir.join("composer.phar");

    let res = async {
        let lower = source.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            download_archive(source, &staging, on_progress).await?;
        } else {
            fs::copy(source, &staging)?;
        }
        let mut header = [0u8; 512];
        let mut f = File::open(&staging)?;
        let n = f.read(&mut header)?;
        drop(f);
        let text = String::from_utf8_lossy(&header[..n]);
        if !text.contains("<?php") {
            return Err(SnekBoxError::Validation(
                "File không phải Composer PHAR hợp lệ.".into(),
            ));
        }
        fs::rename(&staging, destination)?;
        Ok(())
    }
    .await;

    let _ = fs::remove_dir_all(&staging_dir);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn rejects_zip_slip_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("evil.zip");
        let file = File::create(&zip_path).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file("../evil.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"pwn").unwrap();
        writer.finish().unwrap();

        let dest = tmp.path().join("out");
        let res = extract_zip_safe(&zip_path, &dest);
        assert!(res.is_err());
    }
}
