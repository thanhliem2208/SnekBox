use crate::manager::{replace_value, resolve_command};
use crate::ports::{check_port_free, list_listening_ports};
use chrono::Utc;
use snekbox_config::Settings;
use snekbox_core::{
    HealthCheckItem, HealthReport, PortValue, ServiceManifest, ServiceState,
};
use snekbox_storage::{apply_https, load_sites, WorkspacePaths};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const VC_URL: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";
const REQUIRED_EXTENSIONS: &[&str] = &["curl", "openssl", "mbstring", "pdo_mysql", "fileinfo"];

pub fn check_visual_cpp() -> HealthCheckItem {
    #[cfg(not(target_os = "windows"))]
    {
        return HealthCheckItem {
            id: "visualCpp".into(),
            title: "Visual C++ x64".into(),
            ok: true,
            detail: "Chỉ áp dụng trên Windows.".into(),
            url: None,
            version: None,
            missing: None,
            mismatch: None,
        };
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let out = Command::new("reg.exe")
            .args([
                "query",
                r"HKLM\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64",
                "/v",
                "Installed",
                "/reg:64",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"(?i)Installed\s+REG_DWORD\s+0x1\b").unwrap());
        let ok = out
            .ok()
            .filter(|o| o.status.success())
            .map(|o| re.is_match(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or(false);
        HealthCheckItem {
            id: "visualCpp".into(),
            title: "Visual C++ x64".into(),
            ok,
            detail: if ok {
                "Visual C++ 2015–2022 x64".into()
            } else {
                "Chưa tìm thấy Visual C++ 2015–2022 x64. Tải và cài trước khi chạy Apache/PHP/database.".into()
            },
            url: Some(VC_URL.to_string()),
            version: None,
            missing: None,
            mismatch: None,
        }
    }
}

pub fn check_hosts_writable(hosts_path: &Path) -> HealthCheckItem {
    let ok = OpenOptions::new()
        .read(true)
        .write(true)
        .open(hosts_path)
        .is_ok();
    HealthCheckItem {
        id: "hosts".into(),
        title: "Quyền ghi hosts".into(),
        ok,
        detail: if ok {
            "Có quyền đọc/ghi hosts.".into()
        } else {
            "Không có quyền ghi trực tiếp hosts. Dùng nút Đồng bộ hosts để cấp quyền qua UAC.".into()
        },
        url: None,
        version: None,
        missing: None,
        mismatch: None,
    }
}

pub fn parse_php_info(output: &str, id: &str) -> Result<HealthCheckItem, String> {
    let start = output
        .find('{')
        .ok_or_else(|| "PHP trả về thông tin không hợp lệ.".to_string())?;
    let info: Value = serde_json::from_str(&output[start..])
        .map_err(|_| "PHP trả về thông tin không hợp lệ.".to_string())?;
    let version = info
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "PHP trả về thông tin không hợp lệ.".to_string())?
        .to_string();
    let exts_arr = info
        .get("extensions")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "PHP trả về thông tin không hợp lệ.".to_string())?;
    let modules: HashSet<String> = exts_arr
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
        .collect();
    let missing: Vec<String> = REQUIRED_EXTENSIONS
        .iter()
        .filter(|e| !modules.contains(**e))
        .map(|s| s.to_string())
        .collect();

    static EXP_RE: OnceLock<Regex> = OnceLock::new();
    let exp_re = EXP_RE.get_or_init(|| Regex::new(r"^php(\d)(\d+)$").unwrap());
    let mismatch = exp_re
        .captures(id)
        .map(|caps| !version.starts_with(&format!("{}.{}.", &caps[1], &caps[2])))
        .unwrap_or(false);

    let mut parts = vec![format!("PHP {}", version)];
    if !missing.is_empty() {
        parts.push(format!(
            "Thiếu extension: {}. Bật trong php.ini rồi kiểm tra lại.",
            missing.join(", ")
        ));
    } else {
        parts.push("Đủ extension bắt buộc.".into());
    }
    if mismatch {
        parts.push(format!(
            "Phiên bản không khớp {}; cài đúng ZIP vào thư mục runtime.",
            id
        ));
    }

    Ok(HealthCheckItem {
        id: id.to_string(),
        title: id.to_string(),
        ok: missing.is_empty() && !mismatch,
        detail: parts.join(" · "),
        url: None,
        version: Some(version),
        missing: Some(missing),
        mismatch: Some(mismatch),
    })
}

pub fn run_health(
    paths: &WorkspacePaths,
    settings: &Settings,
    services: &[ServiceManifest],
    service_states: &HashMap<String, ServiceState>,
    hosts_path: &Path,
) -> HealthReport {
    let mut results = vec![check_visual_cpp(), check_hosts_writable(hosts_path)];
    let mut configured = Vec::new();
    match load_sites(paths, settings) {
        Ok(list) => configured = apply_https(list, settings),
        Err(err) => results.push(HealthCheckItem {
            id: "sites".into(),
            title: "Cấu hình site".into(),
            ok: false,
            detail: err.to_string(),
            url: None,
            version: None,
            missing: None,
            mismatch: None,
        }),
    }

    let mut used_php: HashSet<String> = HashSet::new();
    used_php.insert(settings.php_runtime.clone());
    for site in &configured {
        used_php.insert(site.php.clone());
    }

    let listeners = list_listening_ports().unwrap_or_default();
    let vars = json!({
        "apachePort": settings.apache_port,
        "apacheSslPort": settings.apache_ssl_port,
        "mysqlPort": settings.mysql_port,
        "mysqlVersion": settings.mysql_version,
        "root": paths.root.display().to_string(),
        "bin": paths.bin.display().to_string(),
        "data": paths.data.display().to_string(),
        "runtime": paths.runtime.display().to_string(),
        "logs": paths.logs.display().to_string(),
        "www": paths.www.display().to_string(),
    });

    for svc in services {
        let Ok(cmd) = resolve_command(svc, &vars, &paths.root) else {
            continue;
        };
        if svc.is_php() {
            if !cmd.exe.exists() {
                if used_php.contains(&svc.id) {
                    results.push(HealthCheckItem {
                        id: svc.id.clone(),
                        title: svc.display_name().to_string(),
                        ok: false,
                        detail: "Chưa cài PHP được site/cài đặt chọn. Cài trong Dịch vụ.".into(),
                        url: None,
                        version: None,
                        missing: None,
                        mismatch: None,
                    });
                }
                continue;
            }
            let dir = cmd.exe.parent().unwrap_or(&paths.bin);
            let cli = dir.join("php.exe");
            let mut probe = Command::new(&cli);
            probe.args([
                "-c",
                &dir.display().to_string(),
                "-r",
                "echo json_encode([\"version\"=>PHP_VERSION,\"extensions\"=>get_loaded_extensions()]);",
            ]);
            probe.current_dir(dir);
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                probe.creation_flags(CREATE_NO_WINDOW);
            }
            match probe.output() {
                Ok(out) if out.status.success() => {
                    let text = String::from_utf8_lossy(&out.stdout);
                    match parse_php_info(&text, &svc.id) {
                        Ok(mut item) => {
                            item.title = svc.display_name().to_string();
                            results.push(item);
                        }
                        Err(e) => results.push(HealthCheckItem {
                            id: svc.id.clone(),
                            title: svc.display_name().to_string(),
                            ok: false,
                            detail: format!("Không kiểm tra được PHP: {}", e),
                            url: None,
                            version: None,
                            missing: None,
                            mismatch: None,
                        }),
                    }
                }
                Ok(out) => results.push(HealthCheckItem {
                    id: svc.id.clone(),
                    title: svc.display_name().to_string(),
                    ok: false,
                    detail: format!(
                        "Không kiểm tra được PHP. Kiểm tra Visual C++, php.ini và binary: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                    url: None,
                    version: None,
                    missing: None,
                    mismatch: None,
                }),
                Err(e) => results.push(HealthCheckItem {
                    id: svc.id.clone(),
                    title: svc.display_name().to_string(),
                    ok: false,
                    detail: format!("Không chạy được php.exe: {}", e),
                    url: None,
                    version: None,
                    missing: None,
                    mismatch: None,
                }),
            }
        }

        if !svc.is_runnable_service() {
            continue;
        }
        if matches!(svc.id.as_str(), "mysql" | "mariadb") && svc.id != settings.database_server {
            continue;
        }

        let mut ports: Vec<u16> = Vec::new();
        if let Some(ref p) = svc.port {
            if let Some(n) = resolve_port_value(p, &vars) {
                ports.push(n);
            }
        }
        for p in &svc.additional_ports {
            if let Some(n) = resolve_port_value(p, &vars) {
                ports.push(n);
            }
        }
        if svc.id == "apache" && configured.iter().any(|s| s.https) {
            ports.push(settings.apache_ssl_port);
        }

        let running = service_states.get(&svc.id) == Some(&ServiceState::Running);
        for port in ports {
            let pid = listeners.iter().find(|l| l.port == port).map(|l| l.pid);
            let free = check_port_free(port) && pid.is_none();
            results.push(HealthCheckItem {
                id: format!("{}:{}", svc.id, port),
                title: format!("{} · cổng {}", svc.display_name(), port),
                ok: running || free,
                detail: if running {
                    "Dịch vụ đang chạy trong SnekBox.".into()
                } else if free {
                    "Cổng sẵn sàng.".into()
                } else {
                    match pid {
                        Some(p) => format!(
                            "Cổng bị chiếm bởi PID {}. Dừng chương trình đó hoặc đổi cổng.",
                            p
                        ),
                        None => "Cổng bị chiếm. Dừng chương trình đó hoặc đổi cổng.".into(),
                    }
                },
                url: None,
                version: None,
                missing: None,
                mismatch: None,
            });
        }
    }

    for php_id in used_php {
        if !services.iter().any(|s| s.id == php_id && s.is_php()) {
            results.push(HealthCheckItem {
                id: php_id.clone(),
                title: php_id,
                ok: false,
                detail: "Thiếu manifest PHP được cấu hình. Khôi phục manifest hoặc chọn PHP khác.".into(),
                url: None,
                version: None,
                missing: None,
                mismatch: None,
            });
        }
    }

    let _ = fs::metadata(hosts_path);
    HealthReport {
        checked_at: Utc::now().to_rfc3339(),
        results,
    }
}

fn resolve_port_value(port: &PortValue, vars: &Value) -> Option<u16> {
    match port {
        PortValue::Number(n) if *n > 0 => Some(*n),
        PortValue::Template(t) => replace_value(t, vars).trim().parse::<u16>().ok().filter(|n| *n > 0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_php_health_json() {
        let ok_raw = r#"{"version":"8.4.12","extensions":["curl","openssl","mbstring","pdo_mysql","fileinfo"]}"#;
        let ok_item = parse_php_info(ok_raw, "php84").unwrap();
        assert!(ok_item.ok);

        let missing_raw = r#"{"version":"8.3.1","extensions":["curl"]}"#;
        let bad_item = parse_php_info(missing_raw, "php84").unwrap();
        assert!(!bad_item.ok);
        assert_eq!(bad_item.mismatch, Some(true));
    }
}
