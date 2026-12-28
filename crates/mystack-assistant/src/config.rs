use mystack_core::{MyStackError, Result};
use mystack_storage::write_json_atomic;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfig {
    pub provider: String,
    pub api_key: String,
    pub model: String,
    pub base_url: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: "local".into(),
            api_key: String::new(),
            model: "gemini-2.5-flash".into(),
            base_url: "https://api.openai.com/v1".into(),
        }
    }
}

pub fn load_ai_config(file: &Path) -> AiConfig {
    if !file.exists() {
        return AiConfig::default();
    }
    fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<AiConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_ai_config(file: &Path, cfg: &AiConfig) -> Result<AiConfig> {
    let mut clean = cfg.clone();
    if !matches!(clean.provider.as_str(), "local" | "openai" | "gemini") {
        clean.provider = "local".into();
    }
    write_json_atomic(file, &clean, false)?;
    Ok(clean)
}

pub fn mask_ai_config(cfg: &AiConfig) -> Value {
    let has_key = !cfg.api_key.trim().is_empty();
    let masked = if has_key && cfg.api_key.len() > 8 {
        format!(
            "{}••••{}",
            &cfg.api_key[..4],
            &cfg.api_key[cfg.api_key.len() - 4..]
        )
    } else if has_key {
        "••••".into()
    } else {
        String::new()
    };
    json!({
        "provider": cfg.provider,
        "hasKey": has_key,
        "maskedKey": masked,
        "model": cfg.model,
        "baseUrl": cfg.base_url
    })
}

pub fn can_use_remote_llm(cfg: &AiConfig) -> bool {
    matches!(cfg.provider.as_str(), "openai" | "gemini") && !cfg.api_key.trim().is_empty()
}

pub async fn test_llm_config(cfg: &AiConfig) -> Result<Value> {
    if !can_use_remote_llm(cfg) {
        return Ok(json!({
            "ok": true,
            "provider": "local",
            "message": "Đang dùng chế độ trợ lý cục bộ (không cần API key)."
        }));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| MyStackError::Other(e.to_string()))?;
    let endpoint = if cfg.provider == "gemini" {
        format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
            cfg.model.trim(),
            cfg.api_key.trim()
        )
    } else {
        format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'))
    };
    let res = if cfg.provider == "gemini" {
        client
            .post(&endpoint)
            .json(&json!({ "contents": [{ "parts": [{ "text": "ping" }] }] }))
            .send()
            .await
    } else {
        client
            .post(&endpoint)
            .bearer_auth(cfg.api_key.trim())
            .json(&json!({
                "model": cfg.model.trim(),
                "messages": [{ "role": "user", "content": "ping" }],
                "max_tokens": 5
            }))
            .send()
            .await
    }
    .map_err(|e| MyStackError::Other(format!("Lỗi kết nối LLM: {}", e)))?;
    let ok = res.status().is_success();
    let code = res.status().as_u16();
    Ok(json!({
        "ok": ok,
        "status": code,
        "provider": cfg.provider,
        "message": if ok { "Kết nối LLM thành công." } else { "API key hoặc model không hợp lệ." }
    }))
}

pub async fn run_remote_agent<F>(
    cfg: &AiConfig,
    prompt: &str,
    context_summary: &str,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<Value>
where
    F: Fn(Value),
{
    on_progress(json!({ "stage": "thinking", "message": "Đang gửi yêu cầu tới trợ lý AI…" }));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|e| MyStackError::Other(e.to_string()))?;
    let system_prompt = format!(
        "Bạn là trợ lý kỹ thuật MyStack 2.0 (tiếng Việt). Ngữ cảnh hệ thống: {}",
        context_summary
    );
    let fut = async {
        if cfg.provider == "gemini" {
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
                cfg.model.trim(),
                cfg.api_key.trim()
            );
            let res = client
                .post(&url)
                .json(&json!({
                    "contents": [{
                        "parts": [{ "text": format!("{}\n\nYêu cầu: {}", system_prompt, prompt) }]
                    }]
                }))
                .send()
                .await
                .map_err(|e| MyStackError::Other(e.to_string()))?;
            let data: Value = res.json().await.map_err(|e| MyStackError::Other(e.to_string()))?;
            let text = data["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .unwrap_or("Không nhận được phản hồi.")
                .to_string();
            Ok::<Value, MyStackError>(json!({ "type": "reply", "message": text, "suggestions": [] }))
        } else {
            let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
            let res = client
                .post(&url)
                .bearer_auth(cfg.api_key.trim())
                .json(&json!({
                    "model": cfg.model.trim(),
                    "messages": [
                        { "role": "system", "content": system_prompt },
                        { "role": "user", "content": prompt }
                    ]
                }))
                .send()
                .await
                .map_err(|e| MyStackError::Other(e.to_string()))?;
            let data: Value = res.json().await.map_err(|e| MyStackError::Other(e.to_string()))?;
            let text = data["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("Không nhận được phản hồi.")
                .to_string();
            Ok(json!({ "type": "reply", "message": text, "suggestions": [] }))
        }
    };

    tokio::select! {
        _ = cancel.cancelled() => Err(MyStackError::Conflict("Đã hủy lượt hỏi AI.".into())),
        res = fut => res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_api_key_properly() {
        let cfg = AiConfig {
            provider: "openai".into(),
            api_key: "sk-1234567890abcdef".into(),
            model: "gpt-4o-mini".into(),
            base_url: "https://api.openai.com/v1".into(),
        };
        let masked = mask_ai_config(&cfg);
        assert_eq!(masked["hasKey"], true);
        assert!(!masked["maskedKey"].as_str().unwrap().contains("1234567890"));
    }
}
