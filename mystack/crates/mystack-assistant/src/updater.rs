use mystack_core::{MyStackError, Result};
use serde_json::{json, Value};
use std::time::Duration;

pub fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches(['v', 'V'])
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

pub async fn check_update(current_version: &str) -> Result<Value> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| MyStackError::Other(e.to_string()))?;
    let res = client
        .get("https://auracode.io.vn/version.json")
        .send()
        .await
        .map_err(|e| MyStackError::Other(format!("Không kiểm tra được cập nhật: {}", e)))?;
    if !res.status().is_success() {
        return Err(MyStackError::Other(format!("HTTP {}", res.status().as_u16())));
    }
    let data: Value = res.json().await.map_err(|e| MyStackError::Other(e.to_string()))?;
    let latest = data
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or(current_version);
    let has_update = compare_semver(latest, current_version) == std::cmp::Ordering::Greater;
    Ok(json!({
        "currentVersion": current_version,
        "latestVersion": latest,
        "hasUpdate": has_update,
        "downloadUrl": data.get("downloadUrl").and_then(|v| v.as_str()).unwrap_or("https://auracode.io.vn/"),
        "notes": data.get("notes").and_then(|v| v.as_str()).unwrap_or("")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions() {
        assert_eq!(compare_semver("2.1.0", "2.0.5"), std::cmp::Ordering::Greater);
        assert_eq!(compare_semver("v2.0.0", "2.0.0"), std::cmp::Ordering::Equal);
    }
}
