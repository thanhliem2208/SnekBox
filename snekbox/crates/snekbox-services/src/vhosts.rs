use crate::ssl::{existing_certificates, SiteCertificate};
use snekbox_config::Settings;
use snekbox_core::validation::strip_windows_path_prefix;
use snekbox_core::{valid_host, HostStatusEntry, SnekBoxError, Result, ServiceManifest, SiteRecord};
use snekbox_storage::{apply_https, load_sites, write_text_atomic, WorkspacePaths};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::OnceLock;

const REVISION_HEADER: &str = "Header always set X-SnekBox-Config ";

#[cfg(windows)]
pub(crate) fn vhosts_revision(content: &str) -> Option<&str> {
    content.lines().find_map(|line| line.strip_prefix(REVISION_HEADER))?.split_whitespace().next()
}

pub fn config_path(value: &str) -> Result<String> {
    if value
        .chars()
        .any(|c| (c as u32) < 0x20 || matches!(c, '"' | '<' | '>'))
    {
        return Err(SnekBoxError::Validation(
            "Đường dẫn cấu hình Apache không hợp lệ.".into(),
        ));
    }
    Ok(strip_windows_path_prefix(value).replace('\\', "/"))
}

fn validate_site_for_vhost(site: &SiteRecord) -> Result<()> {
    if site.name.is_empty() || site.host.is_empty() || site.docroot.is_empty() {
        return Err(SnekBoxError::Validation(
            "site requires name, host, and docroot".into(),
        ));
    }
    static PHP_RE: OnceLock<Regex> = OnceLock::new();
    let php_re = PHP_RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]+$").unwrap());
    if !valid_host(&site.host) || (!site.php.is_empty() && !php_re.is_match(&site.php)) {
        return Err(SnekBoxError::Validation(
            "Domain hoặc PHP runtime không hợp lệ.".into(),
        ));
    }
    Ok(())
}

fn fcgid_dir_directives(php_path: &str) -> String {
    if php_path.is_empty() {
        return String::new();
    }
    format!(
        "\n        <FilesMatch \"\\.php$\">\n            SetHandler fcgid-script\n        </FilesMatch>\n        FcgidWrapper \"\\\"{}/php-cgi.exe\\\" -c \\\"{}/php.ini\\\"\" .php",
        php_path, php_path
    )
}

pub fn render_vhost(
    site: &SiteRecord,
    apache_port: u16,
    runtime_root: &Path,
    extra_dirs: &str,
) -> Result<String> {
    validate_site_for_vhost(site)?;
    if apache_port == 0 {
        return Err(SnekBoxError::Validation("Cổng Apache không hợp lệ.".into()));
    }
    let php_path = if !site.php_dir.is_empty() {
        config_path(&site.php_dir)?
    } else if !site.php.is_empty() {
        format!("{}/php/{}", config_path(&runtime_root.display().to_string())?, site.php)
    } else {
        String::new()
    };
    let dir_php = fcgid_dir_directives(&php_path);
    let vhost_php = if !php_path.is_empty() {
        format!(
            "\n    FcgidInitialEnv PHPRC \"{}\"\n    FcgidInitialEnv PHP_FCGI_MAX_REQUESTS 1000",
            php_path
        )
    } else {
        String::new()
    };
    let docroot = config_path(&site.docroot)?;
    let host_pattern = if site.name == "localhost" {
        "(localhost|127[.]0[.]0[.]1)".to_string()
    } else {
        site.host.replace('.', "[.]")
    };
    Ok(format!(
        "<VirtualHost 127.0.0.1:{}>\n    ServerName {}\n    RewriteEngine On\n    RewriteCond %{{HTTP_HOST}} !^{host_pattern}[.]?(:[0-9]+)?$ [NC]\n    RewriteRule ^ - [E=nokeepalive:1,R=404,L]\n    DocumentRoot \"{}\"\n    <Directory \"{}\">\n        Options Indexes FollowSymLinks ExecCGI\n        AllowOverride All\n        Require all granted{}\n    </Directory>{}{}\n</VirtualHost>",
        apache_port, site.host, docroot, docroot, dir_php, extra_dirs, vhost_php
    ))
}

pub fn render_ssl_vhost(
    site: &SiteRecord,
    settings: &Settings,
    runtime_root: &Path,
    ssl: &SiteCertificate,
) -> Result<String> {
    if settings.apache_ssl_port == 0 || settings.apache_ssl_port == settings.apache_port {
        return Err(SnekBoxError::Validation("Cấu hình SSL không hợp lệ.".into()));
    }
    let base = render_vhost(site, settings.apache_ssl_port, runtime_root, "")?;
    let cert = config_path(&ssl.cert.display().to_string())?;
    let key = config_path(&ssl.key.display().to_string())?;
    let injection = format!(
        "    SSLEngine on\n    SSLCertificateFile \"{}\"\n    SSLCertificateKeyFile \"{}\"\n</VirtualHost>",
        cert, key
    );
    Ok(base.replace("</VirtualHost>", &injection))
}

fn render_localhost_overrides(
    localhost: &SiteRecord,
    all_sites: &[SiteRecord],
    runtime_root: &Path,
) -> String {
    let directory_prefix = |value: &str| {
        let dir = strip_windows_path_prefix(value).replace('\\', "/");
        format!("{}/", dir.trim_end_matches('/').to_ascii_lowercase())
    };
    let root_prefix = directory_prefix(&localhost.docroot);
    let canonical_prefix = fs::canonicalize(&localhost.docroot).ok()
        .map(|path| directory_prefix(&path.to_string_lossy()));
    let mut entries: Vec<(&SiteRecord, String, String)> = all_sites
        .iter()
        .filter(|s| s.name != "localhost" && !s.php.is_empty())
        .map(|s| {
            let raw_dir = if !s.directory.is_empty() {
                s.directory.as_str()
            } else {
                s.docroot.as_str()
            };
            let dir = strip_windows_path_prefix(raw_dir).replace('\\', "/");
            let lower = dir.trim_end_matches('/').to_ascii_lowercase();
            (s, dir, lower)
        })
        .filter(|(_, _, lower)| {
            lower.starts_with(&root_prefix)
                || canonical_prefix.as_ref().is_some_and(|prefix| lower.starts_with(prefix))
        })
        .collect();
    entries.sort_by_key(|(_, _, l)| l.len());
    let mut out = String::new();
    for (item, dir, _) in entries {
        let php_path = if !item.php_dir.is_empty() {
            strip_windows_path_prefix(&item.php_dir).replace('\\', "/")
        } else {
            format!(
                "{}/php/{}",
                strip_windows_path_prefix(&runtime_root.to_string_lossy()).replace('\\', "/"),
                item.php
            )
        };
        out.push_str(&format!(
            "\n    <Directory \"{}\">{}\n    </Directory>",
            dir,
            fcgid_dir_directives(&php_path)
        ));
    }
    out
}

pub fn render_vhosts(
    sites: &[SiteRecord],
    settings: &Settings,
    runtime_root: &Path,
    certificates: &HashMap<String, SiteCertificate>,
) -> Result<String> {
    let ssl_enabled: Vec<&SiteRecord> = sites.iter().filter(|s| s.https).collect();
    for site in &ssl_enabled {
        if !certificates.contains_key(&site.name) {
            return Err(SnekBoxError::Validation(format!(
                "Chưa có chứng chỉ HTTPS cho {}. Lưu site hoặc khởi động Apache để tạo chứng chỉ.",
                site.host
            )));
        }
    }
    let mut prefix = String::new();
    if !ssl_enabled.is_empty() {
        let bin_norm = config_path(&runtime_root.display().to_string())?;
        prefix = format!(
            "LoadModule socache_shmcb_module \"{}/apache/apache24/modules/mod_socache_shmcb.so\"\nLoadModule ssl_module \"{}/apache/apache24/modules/mod_ssl.so\"\nListen 127.0.0.1:{}\nSSLProtocol -all +TLSv1.2 +TLSv1.3\n",
            bin_norm, bin_norm, settings.apache_ssl_port
        );
    }
    let mut blocks = Vec::new();
    for site in sites {
        let extra = if site.name == "localhost" {
            render_localhost_overrides(site, sites, runtime_root)
        } else {
            String::new()
        };
        let http = render_vhost(site, settings.apache_port, runtime_root, &extra)?;
        if !site.https {
            blocks.push(http);
        } else {
            let http_block = if settings.https_all_sites {
                http.replace(
                    "</VirtualHost>",
                    &format!(
                        "    Redirect temp / https://{}:{}/\n</VirtualHost>",
                        site.host, settings.apache_ssl_port
                    ),
                )
            } else {
                http
            };
            blocks.push(http_block);
            let cert = &certificates[&site.name];
            blocks.push(render_ssl_vhost(site, settings, runtime_root, cert)?);
        }
    }
    let content = format!("{}{}", prefix, blocks.join("\n\n"));
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    let revision = format!("{:016x}", hasher.finish());
    Ok(format!(
        "<IfModule headers_module>\n{REVISION_HEADER}{revision} \"expr=req('X-SnekBox-Check') == '{revision}'\"\n</IfModule>\n{content}"
    ))
}

pub fn hosts_block(sites: &[SiteRecord], address: &str) -> Result<String> {
    if !matches!(address, "127.0.0.1" | "::1") {
        return Err(SnekBoxError::Validation("Địa chỉ hosts không hợp lệ.".into()));
    }
    let mut seen = HashSet::new();
    let mut lines = vec!["# >>> SnekBox".to_string()];
    for site in sites {
        if !valid_host(&site.host) {
            return Err(SnekBoxError::Validation("Hosts không hợp lệ.".into()));
        }
        if seen.insert(site.host.clone()) {
            lines.push(format!("{} {}", address, site.host));
        }
    }
    lines.push("# <<< SnekBox".to_string());
    Ok(lines.join("\n"))
}

pub fn update_hosts(content: &str, sites: &[SiteRecord], address: &str) -> Result<String> {
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let block = hosts_block(sites, address)?.replace('\n', newline);
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    static MARKER: OnceLock<Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        Regex::new(r"(?ms)^# >>> SnekBox\r?\n.*?^# <<< SnekBox(?:\r?$)").unwrap()
    });
    let marker = MARKER.get_or_init(|| Regex::new(r"(?m)^# (?:>>>|<<<) SnekBox\r?$").unwrap());
    let remaining = pattern.replace_all(content, "");
    if marker.is_match(&remaining) {
        return Err(SnekBoxError::Conflict(
            "Block SnekBox trong hosts không đầy đủ. Hãy sửa dấu phân cách trước khi đồng bộ.".into(),
        ));
    }
    if pattern.is_match(content) {
        let mut seen = false;
        let updated = pattern.replace_all(content, |_caps: &regex::Captures| {
            if seen {
                String::new()
            } else {
                seen = true;
                block.clone()
            }
        });
        Ok(updated.into_owned())
    } else {
        let mut out = content.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str(&block);
        out.push_str(newline);
        Ok(out)
    }
}

pub fn hosts_status(content: &str, sites: &[SiteRecord]) -> Vec<HostStatusEntry> {
    let mut records: HashMap<String, HashSet<String>> = HashMap::new();
    for line in content.lines() {
        let body = line.split('#').next().unwrap_or("").trim().to_ascii_lowercase();
        let mut parts = body.split_whitespace();
        let Some(addr) = parts.next() else { continue };
        for host in parts {
            records
                .entry(host.to_string())
                .or_default()
                .insert(addr.to_string());
        }
    }
    sites
        .iter()
        .map(|s| {
            let status = match records.get(&s.host.to_ascii_lowercase()) {
                None => "missing",
                Some(addrs)
                    if addrs
                        .iter()
                        .all(|a| a == "127.0.0.1" || a == "::1") =>
                {
                    "ready"
                }
                Some(_) => "conflict",
            };
            HostStatusEntry {
                host: s.host.clone(),
                status: status.to_string(),
            }
        })
        .collect()
}

pub fn write_vhosts(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &HashMap<String, ServiceManifest>,
    certificates: Option<&HashMap<String, SiteCertificate>>,
) -> Result<(Vec<SiteRecord>, String)> {
    let default_rt = services
        .get(&settings.php_runtime)
        .filter(|m| m.is_php())
        .ok_or_else(|| SnekBoxError::Validation("PHP mặc định chưa được đăng ký.".into()))?;

    let sites = apply_https(load_sites(paths, settings)?, settings);
    let mut active_sites = Vec::new();
    for mut site in sites.iter().filter(|s| s.enabled).cloned() {
        let rt = services
            .get(&site.php)
            .filter(|m| m.is_php())
            .ok_or_else(|| {
                SnekBoxError::Validation(format!("PHP chưa được đăng ký cho site {}", site.name))
            })?;
        let php_dir = rt
            .install_dir
            .as_ref()
            .map(|d| paths.root.join(d))
            .unwrap_or_else(|| paths.bin.join("php").join(&site.php));
        site.php_dir = config_path(&php_dir.display().to_string())?;
        active_sites.push(site);
    }

    let default_php_dir = default_rt
        .install_dir
        .as_ref()
        .map(|d| paths.root.join(d))
        .unwrap_or_else(|| paths.bin.join("php").join(&settings.php_runtime));

    let fallback_certs;
    let cert_map = match certificates {
        Some(c) => c,
        None => {
            fallback_certs = existing_certificates(paths, &active_sites);
            &fallback_certs
        }
    };

    let renderable: Vec<SiteRecord> = active_sites
        .into_iter()
        .map(|mut s| {
            if s.https && !cert_map.contains_key(&s.name) {
                s.https = false;
            }
            s
        })
        .collect();

    let mut all = Vec::with_capacity(renderable.len() + 1);
    all.push(SiteRecord {
        name: "localhost".into(),
        host: "localhost".into(),
        docroot: paths.www.display().to_string(),
        php: settings.php_runtime.clone(),
        php_dir: config_path(&default_php_dir.display().to_string())?,
        enabled: true,
        ..SiteRecord::default()
    });
    all.extend(renderable);

    let content = format!("{}\n", render_vhosts(&all, settings, &paths.bin, cert_map)?);
    let file = paths.service_runtime_dir("apache").join("vhosts.conf");
    let previous = fs::read_to_string(&file).unwrap_or_default();
    if previous != content {
        write_text_atomic(&file, &content, false)?;
    }
    Ok((sites, content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_http_vhost_and_updates_hosts_safely() {
        let site = SiteRecord {
            name: "shop".into(),
            host: "shop.test".into(),
            docroot: "D:/SnekBox/www/shop/public".into(),
            php: "php83".into(),
            php_dir: "D:/SnekBox/bin/php/php83".into(),
            ..SiteRecord::default()
        };
        let conf = render_vhost(&site, 80, Path::new("D:/SnekBox/bin"), "").unwrap();
        assert!(conf.contains("ServerName shop.test"));
        assert!(conf.contains("RewriteCond %{HTTP_HOST} !^shop[.]test[.]?(:[0-9]+)?$ [NC]"));
        assert!(conf.contains("RewriteRule ^ - [E=nokeepalive:1,R=404,L]"));
        assert!(conf.contains("php83/php-cgi.exe"));

        let existing = "127.0.0.1 custom.local\n";
        let updated = update_hosts(existing, &[site.clone()], "127.0.0.1").unwrap();
        assert!(updated.contains("custom.local"));
        assert!(updated.contains("127.0.0.1 shop.test"));
        let status = hosts_status(&updated, &[site]);
        assert_eq!(status[0].status, "ready");
    }

    #[test]
    fn renders_windows_site_paths_for_both_domains_and_localhost() {
        let localhost = SiteRecord {
            name: "localhost".into(),
            host: "localhost".into(),
            docroot: "D:/SnekBox/www".into(),
            php: "php84".into(),
            ..SiteRecord::default()
        };
        let site = SiteRecord {
            name: "shop".into(),
            host: "shop.test".into(),
            directory: r"\\?\D:\SnekBox\www\shop".into(),
            docroot: r"\\?\D:\SnekBox\www\shop\public".into(),
            php: "php85".into(),
            php_dir: "//?/D:/SnekBox/bin/php/php85".into(),
            ..SiteRecord::default()
        };
        let config = render_vhosts(&[localhost, site], &Settings::default(), Path::new("D:/SnekBox/bin"), &HashMap::new()).unwrap();
        assert!(config.contains("DocumentRoot \"D:/SnekBox/www/shop/public\""));
        assert!(config.contains("<Directory \"D:/SnekBox/www/shop\">"));
        assert_eq!(config.matches("D:/SnekBox/bin/php/php85/php-cgi.exe").count(), 2);
        assert!(!config.contains("//?/"));
    }
}
