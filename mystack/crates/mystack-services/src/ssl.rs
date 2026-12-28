use mystack_core::{render_template, valid_host, valid_site_name, MyStackError, Result, SiteRecord};
use mystack_storage::WorkspacePaths;
use rand::RngCore;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone)]
pub struct SiteCertificate {
    pub directory: PathBuf,
    pub key: PathBuf,
    pub cert: PathBuf,
    pub ca_directory: PathBuf,
    pub ca_key: PathBuf,
    pub ca_cert: PathBuf,
    pub host: String,
}

fn run_openssl(exe: &Path, args: &[&str], cwd: &Path) -> Result<()> {
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(cwd);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(MyStackError::Service(if stderr.is_empty() {
            "Lệnh OpenSSL thất bại.".into()
        } else {
            stderr
        }));
    }
    Ok(())
}

fn ssl_config(paths: &WorkspacePaths, host: &str) -> Result<String> {
    let file = paths.templates.join("ssl").join("openssl.cnf.tpl");
    let raw = fs::read_to_string(&file).map_err(|_| {
        MyStackError::NotFound("Không tìm thấy template ssl/openssl.cnf.tpl.".into())
    })?;
    Ok(render_template(&raw, &json!({ "host": host })))
}

pub fn find_openssl(paths: &WorkspacePaths) -> Result<PathBuf> {
    let candidates = [
        paths.bin.join("apache").join("apache24").join("bin").join("openssl.exe"),
        paths.bin.join("apache").join("bin").join("openssl.exe"),
    ];
    candidates
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| {
            MyStackError::NotFound(
                "Thiếu OpenSSL. Cài Apache Lounge có bin/openssl.exe trước khi bật HTTPS.".into(),
            )
        })
}

pub fn certificate_paths(paths: &WorkspacePaths, site_name: &str, host: &str) -> Result<SiteCertificate> {
    if !valid_site_name(site_name) || !valid_host(host) {
        return Err(MyStackError::Validation(
            "Tên site hoặc hostname SSL không hợp lệ.".into(),
        ));
    }
    let directory = paths.ssl.join("sites").join(site_name).join(host);
    let ca_directory = paths.ssl.join("ca");
    Ok(SiteCertificate {
        key: directory.join("site.key"),
        cert: directory.join("site.crt"),
        ca_key: ca_directory.join("ca.key"),
        ca_cert: ca_directory.join("ca.crt"),
        directory,
        ca_directory,
        host: host.to_string(),
    })
}

pub fn existing_certificates(
    paths: &WorkspacePaths,
    sites: &[SiteRecord],
) -> HashMap<String, SiteCertificate> {
    let mut map = HashMap::new();
    for site in sites.iter().filter(|s| s.https) {
        if let Ok(info) = certificate_paths(paths, &site.name, &site.host) {
            if info.cert.exists() && info.key.exists() {
                map.insert(site.name.clone(), info);
            }
        }
    }
    map
}

pub fn ensure_ca(paths: &WorkspacePaths, openssl: &Path) -> Result<SiteCertificate> {
    let target = certificate_paths(paths, "ca", "localhost")?;
    if target.ca_cert.exists() && target.ca_key.exists() {
        return Ok(target);
    }
    if target.ca_directory.exists() {
        return Err(MyStackError::Conflict(
            "CA bị thiếu file khóa hoặc chứng chỉ. Sao lưu thư mục ssl rồi tạo lại.".into(),
        ));
    }
    fs::create_dir_all(target.ca_directory.parent().unwrap_or(&paths.ssl))?;
    let staging = target
        .ca_directory
        .parent()
        .unwrap_or(&paths.ssl)
        .join(format!(".ca-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    let res = (|| -> Result<()> {
        fs::write(staging.join("openssl.cnf"), ssl_config(paths, "localhost")?)?;
        run_openssl(
            openssl,
            &[
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                "ca.key",
                "-out",
                "ca.crt",
                "-sha256",
                "-days",
                "3650",
                "-config",
                "openssl.cnf",
                "-section",
                "ca_req",
            ],
            &staging,
        )?;
        fs::rename(&staging, &target.ca_directory)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    res?;
    Ok(target)
}

pub fn prepare_site_certificate(
    paths: &WorkspacePaths,
    site: &SiteRecord,
) -> Result<SiteCertificate> {
    let target = certificate_paths(paths, &site.name, &site.host)?;
    let openssl = find_openssl(paths)?;
    let ca = ensure_ca(paths, &openssl)?;
    if target.cert.exists() && target.key.exists() {
        return Ok(target);
    }
    fs::create_dir_all(&target.directory)?;
    let staging = target
        .directory
        .join(format!(".issue-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    let res = (|| -> Result<()> {
        fs::write(staging.join("openssl.cnf"), ssl_config(paths, &site.host)?)?;
        run_openssl(
            &openssl,
            &[
                "req",
                "-new",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                "site.key",
                "-out",
                "site.csr",
                "-config",
                "openssl.cnf",
                "-section",
                "site_req",
            ],
            &staging,
        )?;
        let mut serial_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut serial_bytes);
        let serial = format!(
            "0x{}",
            serial_bytes
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect::<String>()
        );
        let ca_cert_str = ca.ca_cert.display().to_string();
        let ca_key_str = ca.ca_key.display().to_string();
        run_openssl(
            &openssl,
            &[
                "x509",
                "-req",
                "-in",
                "site.csr",
                "-CA",
                &ca_cert_str,
                "-CAkey",
                &ca_key_str,
                "-set_serial",
                &serial,
                "-out",
                "site.crt",
                "-days",
                "365",
                "-sha256",
                "-extfile",
                "openssl.cnf",
                "-extensions",
                "server_cert",
            ],
            &staging,
        )?;
        fs::rename(staging.join("site.key"), &target.key)?;
        fs::rename(staging.join("site.crt"), &target.cert)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&staging);
    res?;
    Ok(target)
}

pub fn prepare_certificates(
    paths: &WorkspacePaths,
    sites: &[SiteRecord],
) -> Result<HashMap<String, SiteCertificate>> {
    let mut map = HashMap::new();
    for site in sites.iter().filter(|s| s.https) {
        map.insert(site.name.clone(), prepare_site_certificate(paths, site)?);
    }
    Ok(map)
}

pub fn trust_ca(paths: &WorkspacePaths) -> Result<PathBuf> {
    let openssl = find_openssl(paths)?;
    let ca = ensure_ca(paths, &openssl)?;
    #[cfg(not(target_os = "windows"))]
    {
        return Err(MyStackError::Service(
            "Nhập CA tự động chỉ hỗ trợ Windows.".into(),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let output = Command::new("certutil.exe")
            .args(["-addstore", "-user", "Root", &ca.ca_cert.display().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(MyStackError::Service(if stderr.is_empty() {
                "Không nhập được chứng chỉ CA vào kho người dùng.".into()
            } else {
                stderr
            }));
        }
        Ok(ca.ca_cert)
    }
}
