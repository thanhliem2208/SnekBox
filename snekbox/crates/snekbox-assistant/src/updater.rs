use snekbox_core::{Result, SnekBoxError};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

pub const GITHUB_REPO: &str = "thanhliem2208/SnekBox";

pub fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let va = parse(a);
    let vb = parse(b);
    let len = va.len().max(vb.len());
    for i in 0..len {
        let pa = *va.get(i).unwrap_or(&0);
        let pb = *vb.get(i).unwrap_or(&0);
        match pa.cmp(&pb) {
            std::cmp::Ordering::Equal => {}
            ord => return ord,
        }
    }
    std::cmp::Ordering::Equal
}

fn is_update_asset_url(url: &str) -> bool {
    let release_path = format!("/{GITHUB_REPO}/releases/download/");
    reqwest::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("github.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with(&release_path)
    })
}

fn pick_installer_asset(data: &Value) -> Option<(String, String, u64)> {
    let assets = data.get("assets")?.as_array()?;
    let mut fallback: Option<(String, String, u64)> = None;
    for asset in assets {
        let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".exe") {
            continue;
        }
        let url = match asset.get("browser_download_url").and_then(|v| v.as_str()) {
            Some(u) if is_update_asset_url(u) => u.to_string(),
            _ => continue,
        };
        let size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        if lower.contains("setup") || lower.contains("nsis") {
            return Some((url, name.to_string(), size));
        }
        if fallback.is_none() {
            fallback = Some((url, name.to_string(), size));
        }
    }
    fallback
}

pub async fn check_update(current_version: &str) -> Result<Value> {
    let releases_url = format!("https://github.com/{}/releases", GITHUB_REPO);
    let api_url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        GITHUB_REPO
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| SnekBoxError::Other(e.to_string()))?;
    let res = client
        .get(&api_url)
        .header("User-Agent", format!("SnekBox/{}", current_version))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| SnekBoxError::Other(format!("Không kiểm tra được cập nhật: {}", e)))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(json!({
            "currentVersion": current_version,
            "latestVersion": current_version,
            "hasUpdate": false,
            "downloadUrl": releases_url,
            "assetUrl": "",
            "assetName": "",
            "assetSize": 0,
            "notes": ""
        }));
    }
    if !res.status().is_success() {
        return Err(SnekBoxError::Other(format!(
            "HTTP {} khi kiểm tra bản phát hành GitHub.",
            res.status().as_u16()
        )));
    }
    let data: Value = res
        .json()
        .await
        .map_err(|e| SnekBoxError::Other(e.to_string()))?;
    let tag = data
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or(current_version);
    let latest = tag.trim().trim_start_matches(['v', 'V']);
    let has_update = compare_semver(latest, current_version) == std::cmp::Ordering::Greater;
    let html_url = data
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(&releases_url);
    let notes = data.get("body").and_then(|v| v.as_str()).unwrap_or("");
    let (asset_url, asset_name, asset_size) = pick_installer_asset(&data).unwrap_or_default();
    Ok(json!({
        "currentVersion": current_version,
        "latestVersion": latest,
        "hasUpdate": has_update,
        "downloadUrl": html_url,
        "assetUrl": asset_url,
        "assetName": asset_name,
        "assetSize": asset_size,
        "notes": notes
    }))
}

pub async fn download_update_installer(url: &str, file_name: &str) -> Result<PathBuf> {
    if !is_update_asset_url(url) {
        return Err(SnekBoxError::Other(
            "Liên kết tải bản cập nhật không thuộc kho GitHub chính thức.".into(),
        ));
    }
    let raw_name = std::path::Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snekbox-update-setup.exe");
    let safe_name = if raw_name.to_ascii_lowercase().ends_with(".exe") {
        raw_name.to_string()
    } else {
        "snekbox-update-setup.exe".to_string()
    };
    let dir = std::env::temp_dir().join("snekbox-updates");
    std::fs::create_dir_all(&dir)
        .map_err(|e| SnekBoxError::Other(format!("Không tạo được thư mục tạm: {}", e)))?;
    let dest = dir.join(safe_name);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| SnekBoxError::Other(e.to_string()))?;
    let res = client
        .get(url)
        .header("User-Agent", "SnekBox-Updater")
        .send()
        .await
        .map_err(|e| SnekBoxError::Other(format!("Không tải được bộ cài: {}", e)))?;
    if !res.status().is_success() {
        return Err(SnekBoxError::Other(format!(
            "Không tải được bộ cài (HTTP {}).",
            res.status().as_u16()
        )));
    }
    let bytes = res
        .bytes()
        .await
        .map_err(|e| SnekBoxError::Other(format!("Lỗi đọc dữ liệu bộ cài: {}", e)))?;
    if bytes.is_empty() {
        return Err(SnekBoxError::Other("Tệp cài đặt tải về bị rỗng.".into()));
    }
    std::fs::write(&dest, &bytes)
        .map_err(|e| SnekBoxError::Other(format!("Không lưu được bộ cài: {}", e)))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions() {
        assert_eq!(compare_semver("2.1.0", "2.0.5"), std::cmp::Ordering::Greater);
        assert_eq!(compare_semver("v2.0.0", "2.0.0"), std::cmp::Ordering::Equal);
        assert_eq!(compare_semver("v2.0.1-beta.1", "2.0.0"), std::cmp::Ordering::Greater);
    }

    #[test]
    fn picks_setup_exe_asset() {
        let installer_url = "https://github.com/thanhliem2208/SnekBox/releases/download/v2.1.7/SnekBox_2.1.7_x64-setup.exe";
        let payload = json!({
            "assets": [
                { "name": "checksums.txt", "browser_download_url": "https://github.com/thanhliem2208/SnekBox/releases/download/v2.1.7/checksums.txt", "size": 100 },
                { "name": "SnekBox_2.1.7_x64-setup.exe", "browser_download_url": installer_url, "size": 12345 }
            ]
        });
        let picked = pick_installer_asset(&payload).unwrap();
        assert_eq!(picked.0, installer_url);
        assert_eq!(picked.1, "SnekBox_2.1.7_x64-setup.exe");
        assert_eq!(picked.2, 12345);
    }
}
