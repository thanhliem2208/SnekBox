use crate::{MyStackError, Result};
use regex::Regex;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub fn valid_service_id(id: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]{1,80}$").unwrap());
    if !re.is_match(id) {
        return Err(MyStackError::Validation(
            "ID dịch vụ không hợp lệ.".to_string(),
        ));
    }
    Ok(id.to_string())
}

pub fn valid_domain_label(label: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$").unwrap());
    !label.is_empty() && label.len() <= 63 && re.is_match(label)
}

pub fn valid_site_name(name: &str) -> bool {
    valid_domain_label(name)
        && !matches!(name, "__proto__" | "constructor" | "prototype")
}

pub fn valid_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.split('.').all(valid_domain_label)
}

pub fn normalize_site_name(value: &str) -> String {
    let mut folded = String::with_capacity(value.len());
    for ch in value.nfd() {
        let code = ch as u32;
        if (0x0300..=0x036f).contains(&code) {
            continue;
        }
        match ch {
            'đ' | 'Đ' => folded.push('d'),
            _ => {
                for lc in ch.to_lowercase() {
                    if lc.is_ascii_alphanumeric() || lc == '-' {
                        folded.push(lc);
                    } else {
                        folded.push('-');
                    }
                }
            }
        }
    }
    let mut collapsed = String::with_capacity(folded.len());
    let mut prev_dash = false;
    for ch in folded.chars() {
        if ch == '-' {
            if !prev_dash && !collapsed.is_empty() {
                collapsed.push('-');
                prev_dash = true;
            }
        } else {
            collapsed.push(ch);
            prev_dash = false;
        }
    }
    let trimmed = collapsed.trim_matches('-');
    let truncated: String = trimmed.chars().take(63).collect();
    truncated.trim_end_matches('-').to_string()
}

pub fn sanitize_secret_text(input: &str) -> String {
    static URL_CREDS: OnceLock<Regex> = OnceLock::new();
    static KV_SECRET: OnceLock<Regex> = OnceLock::new();
    static FTP_PASS: OnceLock<Regex> = OnceLock::new();
    static VIP_KEY: OnceLock<Regex> = OnceLock::new();

    let url_re = URL_CREDS.get_or_init(|| Regex::new(r"(?i)(https?|ftp|sftp|mysql)://[^:/@\s]+:[^@\s]+@").unwrap());
    let kv_re = KV_SECRET.get_or_init(|| {
        Regex::new(r#"(?i)\b(password|passwd|pwd|secret|token|api[_-]?key|vipkey)\b(\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;]+)"#).unwrap()
    });
    let pass_re = FTP_PASS.get_or_init(|| Regex::new(r"(?im)\bPASS\s+\S+").unwrap());
    let vip_re = VIP_KEY.get_or_init(|| Regex::new(r"\bMYSTACK-[A-Z0-9]{2,16}-[A-F0-9]{12}\b").unwrap());

    let s1 = url_re.replace_all(input, "${1}://[REDACTED]@");
    let s2 = kv_re.replace_all(&s1, "${1}${2}[REDACTED]");
    let s3 = pass_re.replace_all(&s2, "PASS [REDACTED]");
    vip_re.replace_all(&s3, "[REDACTED_VIP_KEY]").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_vietnamese_site_names() {
        assert_eq!(normalize_site_name("Dự án Điện máy!"), "du-an-dien-may");
        assert_eq!(normalize_site_name("Shop_2026 -- Demo"), "shop-2026-demo");
        assert_eq!(normalize_site_name("---"), "");
    }

    #[test]
    fn redacts_secrets_and_vip_keys() {
        let raw = "mysql://root:s3cr3t@127.0.0.1/db password=hello PASS topsecret MYSTACK-DEMO-0123456789AB";
        let redacted = sanitize_secret_text(raw);
        assert!(!redacted.contains("s3cr3t"));
        assert!(!redacted.contains("hello"));
        assert!(!redacted.contains("topsecret"));
        assert!(!redacted.contains("0123456789AB"));
        assert!(redacted.contains("[REDACTED]"));
    }

    #[test]
    fn validates_hosts_and_names() {
        assert!(valid_site_name("my-site-1"));
        assert!(!valid_site_name("-bad"));
        assert!(!valid_site_name("constructor"));
        assert!(valid_host("shop.test"));
        assert!(!valid_host("bad..test"));
    }
}
