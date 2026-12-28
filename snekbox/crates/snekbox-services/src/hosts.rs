use base64::{engine::general_purpose::STANDARD, Engine as _};
use snekbox_core::{SnekBoxError, Result};
use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn hosts_command_script(hosts_path: &Path, payload_path: &Path) -> String {
    let escaped_hosts = hosts_path.display().to_string().replace('\'', "''");
    let escaped_payload = payload_path.display().to_string().replace('\'', "''");
    format!(
        "$ErrorActionPreference = 'Stop'\ntry {{\n  $target = '{escaped_hosts}'\n  $current = [IO.File]::ReadAllText($target)\n  $bytes = [IO.File]::ReadAllBytes($target)\n  $newline = if ($current.Contains(\"`r`n\")) {{ \"`r`n\" }} else {{ \"`n\" }}\n  $incoming = [IO.File]::ReadAllText('{escaped_payload}').Replace(\"`n\", $newline)\n  $pattern = '(?m)^# >>> SnekBox\\r?\\n[\\s\\S]*?^# <<< SnekBox(?=\\r?$)'\n  $remaining = [regex]::Replace($current, $pattern, '')\n  if ($remaining -match '(?m)^# (?:>>>|<<<) SnekBox\\r?$') {{ exit 2 }}\n  $seen = @{{ value = $false }}\n  $next = [regex]::Replace($current, $pattern, [System.Text.RegularExpressions.MatchEvaluator]{{ param($match) if ($seen.value) {{ return '' }}; $seen.value = $true; return $incoming }})\n  if (-not $seen.value) {{ $next = $current; if ($next.Length -gt 0 -and -not $next.EndsWith(\"`n\")) {{ $next += $newline }}; $next += $incoming + $newline }}\n  if ([IO.File]::ReadAllText($target) -cne $current) {{ exit 3 }}\n  $bom = $bytes.Length -ge 3 -and $bytes[0] -eq 239 -and $bytes[1] -eq 187 -and $bytes[2] -eq 191\n  [IO.File]::WriteAllText($target, $next, (New-Object Text.UTF8Encoding($bom)))\n  exit 0\n}} catch {{ exit 1 }}\n"
    )
}

pub fn sync_hosts(hosts_path: &Path, block: &str) -> Result<()> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hosts_path, block);
        return Err(SnekBoxError::Service(
            "Đồng bộ hosts hiện chỉ hỗ trợ Windows.".into(),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let tmp_dir = std::env::temp_dir().join(format!("snekbox-hosts-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp_dir)?;
        let payload = tmp_dir.join("hosts.txt");
        fs::write(&payload, block.as_bytes())?;
        let script = hosts_command_script(hosts_path, &payload);
        let utf16: Vec<u8> = script
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        let encoded = STANDARD.encode(utf16);
        let wrapper = format!(
            "$ErrorActionPreference = 'Stop'; $result = Start-Process powershell.exe -WindowStyle Hidden -Verb RunAs -Wait -PassThru -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand','{}'); exit $result.ExitCode",
            encoded
        );
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &wrapper])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = fs::remove_dir_all(&tmp_dir);
        let output = output?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(SnekBoxError::Service(if stderr.is_empty() {
                "Không thể cập nhật file hosts. Có thể bạn đã từ chối quyền quản trị (UAC).".into()
            } else {
                stderr
            }));
        }
        Ok(())
    }
}
