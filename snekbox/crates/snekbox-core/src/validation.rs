use crate::{SnekBoxError, Result};
use regex::Regex;
use std::borrow::Cow;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub fn strip_windows_path_prefix(value: &str) -> Cow<'_, str> {
    let Some(path) = value.strip_prefix(r"\\?\").or_else(|| value.strip_prefix("//?/")) else {
        return Cow::Borrowed(value);
    };
    if let Some(share) = path.strip_prefix(r"UNC\").or_else(|| path.strip_prefix("UNC/")) {
        return Cow::Owned(format!("//{share}"));
    }
    if matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic()) {
        return Cow::Borrowed(path);
    }
    Cow::Borrowed(value)
}

pub fn valid_service_id(id: &str) -> Result<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]{1,80}$").unwrap());
    if !re.is_match(id) {
        return Err(SnekBoxError::Validation(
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
    static PEM_KEY: OnceLock<Regex> = OnceLock::new();
    static URL_CREDS: OnceLock<Regex> = OnceLock::new();
    static AUTH_BEARER: OnceLock<Regex> = OnceLock::new();
    static CLI_PASS: OnceLock<Regex> = OnceLock::new();
    static ACCESS_DENIED: OnceLock<Regex> = OnceLock::new();
    static KV_SECRET: OnceLock<Regex> = OnceLock::new();
    static FTP_PASS: OnceLock<Regex> = OnceLock::new();
    static TOKEN_PREFIX: OnceLock<Regex> = OnceLock::new();
    static VIP_KEY: OnceLock<Regex> = OnceLock::new();

    let pem_re = PEM_KEY.get_or_init(|| {
        Regex::new(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----").unwrap()
    });
    let url_re = URL_CREDS.get_or_init(|| {
        Regex::new(r"(?i)(https?|ftp|ftps|sftp|mysql|mariadb)://[^:/@\s]+:[^@\s]+@").unwrap()
    });
    let auth_re = AUTH_BEARER.get_or_init(|| {
        Regex::new(r"(?i)(Authorization\s*:\s*Bearer\s+)\S+").unwrap()
    });
    let cli_re = CLI_PASS.get_or_init(|| {
        Regex::new(r#"(?i)(--password(?:=|\s+))(?:"[^"]*"|'[^']*'|[^\s]+)"#).unwrap()
    });
    let denied_re = ACCESS_DENIED.get_or_init(|| {
        Regex::new(r"(?i)(Access denied for user\s+)'[^']*'").unwrap()
    });
    let kv_re = KV_SECRET.get_or_init(|| {
        Regex::new(r#"(?i)(['"]?\b(?:password|passwd|pwd|secret|token|api[_-]?key|vipkey|db_password|db_pass|remote_db_pass|mysql_pwd|ftp_pass|db_user|db_username)\b['"]?\s*(?:=>|[:=])\s*)(?:"[^"]*"|'[^']*'|[^\s,;]+)"#).unwrap()
    });
    let pass_re = FTP_PASS.get_or_init(|| Regex::new(r"(?im)\bPASS\s+\S+").unwrap());
    let tok_re = TOKEN_PREFIX.get_or_init(|| {
        Regex::new(r"\b(?:AIza[0-9A-Za-z_\-]{20,}|sk-[0-9A-Za-z_\-]{20,}|ghp_[0-9A-Za-z]{20,})\b").unwrap()
    });
    let vip_re = VIP_KEY.get_or_init(|| {
        Regex::new(r"\bSNEKBOX-[A-Z0-9]{2,16}-[A-F0-9]{12}\b").unwrap()
    });

    let s0 = pem_re.replace_all(input, "[REDACTED_PRIVATE_KEY]");
    let s1 = url_re.replace_all(&s0, "${1}://[REDACTED]@");
    let s2 = auth_re.replace_all(&s1, "${1}[REDACTED]");
    let s3 = cli_re.replace_all(&s2, "${1}[REDACTED]");
    let s4 = denied_re.replace_all(&s3, "${1}'[REDACTED]'");
    let s5 = kv_re.replace_all(&s4, "${1}[REDACTED]");
    let s6 = pass_re.replace_all(&s5, "PASS [REDACTED]");
    let s7 = tok_re.replace_all(&s6, "[REDACTED_TOKEN]");
    vip_re.replace_all(&s7, "[REDACTED_VIP_KEY]").into_owned()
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
        let raw = "mysql://root:s3cr3t@127.0.0.1/db password=hello PASS topsecret SNEKBOX-DEMO-0123456789AB";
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
