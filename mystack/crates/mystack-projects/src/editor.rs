use mystack_config::Settings;
use mystack_core::{MyStackError, Result};
use mystack_storage::inside_dir;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

struct ResolvedEditor {
    key: String,
    family: String,
    executable: String,
    supports_goto_line: bool,
}

fn infer_family(exe: &str) -> (String, bool) {
    let low = Path::new(exe)
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| exe.to_ascii_lowercase());
    if low.contains("phpstorm") || low.contains("idea") {
        ("phpstorm".into(), true)
    } else if low.contains("subl") {
        ("sublime".into(), true)
    } else if low.contains("notepad++") {
        ("notepadpp".into(), true)
    } else if low.contains("cursor") {
        ("cursor".into(), true)
    } else if low.contains("windsurf") {
        ("windsurf".into(), true)
    } else if low.contains("antigravity") {
        ("antigravity".into(), true)
    } else if low.contains("code") {
        ("vscode".into(), true)
    } else {
        ("unknown".into(), false)
    }
}

fn find_first_existing(candidates: Vec<PathBuf>) -> Option<String> {
    for p in candidates {
        if p.exists() && p.is_file() {
            return Some(p.display().to_string());
        }
    }
    None
}

fn find_jetbrains_phpstorm() -> Option<String> {
    let mut bases = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Ok(val) = std::env::var(env_key) {
            bases.push(PathBuf::from(val).join("JetBrains"));
        }
    }
    for base in bases {
        if let Ok(entries) = fs::read_dir(&base) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .map(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("phpstorm"))
                            .unwrap_or(false)
                })
                .collect();
            dirs.sort();
            dirs.reverse();
            for dir in dirs {
                let exe = dir.join("bin").join("phpstorm64.exe");
                if exe.exists() {
                    return Some(exe.display().to_string());
                }
            }
        }
    }
    None
}

fn resolve_editor(settings: &Settings) -> ResolvedEditor {
    let key = settings.default_editor.trim().to_ascii_lowercase();
    if key == "custom" && !settings.custom_editor_path.trim().is_empty() {
        let exe = settings.custom_editor_path.trim().to_string();
        let (family, supports_goto_line) = infer_family(&exe);
        return ResolvedEditor {
            key,
            family,
            executable: exe,
            supports_goto_line,
        };
    }

    let local_programs = std::env::var("LOCALAPPDATA")
        .map(|s| PathBuf::from(s).join("Programs"))
        .ok();
    let pf = std::env::var("ProgramFiles").map(PathBuf::from).ok();
    let pf86 = std::env::var("ProgramFiles(x86)").map(PathBuf::from).ok();

    let mut cands = Vec::new();
    match key.as_str() {
        "cursor" => {
            if let Some(ref lp) = local_programs {
                cands.push(lp.join("cursor").join("resources").join("app").join("bin").join("cursor.cmd"));
                cands.push(lp.join("cursor").join("Cursor.exe"));
            }
            if let Some(ref p) = pf {
                cands.push(p.join("Cursor").join("resources").join("app").join("bin").join("cursor.cmd"));
                cands.push(p.join("Cursor").join("Cursor.exe"));
            }
            let exe = find_first_existing(cands).unwrap_or_else(|| "cursor".into());
            ResolvedEditor {
                key: "cursor".into(),
                family: "cursor".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
        "windsurf" => {
            if let Some(ref lp) = local_programs {
                cands.push(lp.join("Windsurf").join("bin").join("windsurf.cmd"));
                cands.push(lp.join("Windsurf").join("Windsurf.exe"));
            }
            if let Some(ref p) = pf {
                cands.push(p.join("Windsurf").join("bin").join("windsurf.cmd"));
            }
            let exe = find_first_existing(cands).unwrap_or_else(|| "windsurf".into());
            ResolvedEditor {
                key: "windsurf".into(),
                family: "windsurf".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
        "antigravity" => {
            if let Some(ref lp) = local_programs {
                cands.push(lp.join("Antigravity").join("bin").join("antigravity.cmd"));
                cands.push(lp.join("Antigravity").join("Antigravity.exe"));
            }
            let exe = find_first_existing(cands).unwrap_or_else(|| "antigravity".into());
            ResolvedEditor {
                key: "antigravity".into(),
                family: "antigravity".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
        "phpstorm" => {
            let exe = find_jetbrains_phpstorm().unwrap_or_else(|| "phpstorm64.exe".into());
            ResolvedEditor {
                key: "phpstorm".into(),
                family: "phpstorm".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
        "sublime" => {
            if let Some(ref p) = pf {
                cands.push(p.join("Sublime Text").join("subl.exe"));
                cands.push(p.join("Sublime Text 3").join("subl.exe"));
            }
            if let Some(ref p) = pf86 {
                cands.push(p.join("Sublime Text").join("subl.exe"));
            }
            let exe = find_first_existing(cands).unwrap_or_else(|| "subl".into());
            ResolvedEditor {
                key: "sublime".into(),
                family: "sublime".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
        "notepad++" | "notepadpp" => {
            if let Some(ref p) = pf {
                cands.push(p.join("Notepad++").join("notepad++.exe"));
            }
            if let Some(ref p) = pf86 {
                cands.push(p.join("Notepad++").join("notepad++.exe"));
            }
            let exe = find_first_existing(cands).unwrap_or_else(|| "notepad++".into());
            ResolvedEditor {
                key: "notepadpp".into(),
                family: "notepadpp".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
        _ => {
            if let Some(ref lp) = local_programs {
                cands.push(lp.join("Microsoft VS Code").join("bin").join("code.cmd"));
                cands.push(lp.join("Microsoft VS Code").join("Code.exe"));
            }
            if let Some(ref p) = pf {
                cands.push(p.join("Microsoft VS Code").join("bin").join("code.cmd"));
                cands.push(p.join("Microsoft VS Code").join("Code.exe"));
            }
            let exe = find_first_existing(cands).unwrap_or_else(|| "code".into());
            ResolvedEditor {
                key: "vscode".into(),
                family: "vscode".into(),
                executable: exe,
                supports_goto_line: true,
            }
        }
    }
}

fn spawn_editor(executable: &str, args: &[String]) -> Result<()> {
    let lower = executable.to_ascii_lowercase();
    let is_script = lower.ends_with(".cmd") || lower.ends_with(".bat");
    let mut cmd = if cfg!(windows) && is_script {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(executable).args(args);
        c
    } else {
        let mut c = Command::new(executable);
        c.args(args);
        c
    };
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| MyStackError::Service(format!("Không mở được editor '{}': {}", executable, e)))?;
    Ok(())
}

pub fn open_in_editor(directory: &Path, settings: &Settings) -> Result<bool> {
    if !directory.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let resolved = resolve_editor(settings);
    spawn_editor(&resolved.executable, &[directory.display().to_string()])?;
    Ok(true)
}

pub fn open_file_at_line(
    project_dir: &Path,
    file_path: &str,
    line: u32,
    column: u32,
    settings: &Settings,
) -> Result<Value> {
    if file_path.trim().is_empty() {
        return Err(MyStackError::Validation("Thiếu đường dẫn tệp.".into()));
    }
    let raw = PathBuf::from(file_path.trim());
    let target = if raw.is_absolute() {
        raw
    } else {
        project_dir.join(raw)
    };
    if !target.exists() || !target.is_file() {
        return Err(MyStackError::NotFound("Tệp không còn tồn tại.".into()));
    }
    if !inside_dir(project_dir, &target) {
        return Err(MyStackError::Security(
            "Không thể mở tệp nằm ngoài thư mục dự án.".into(),
        ));
    }
    let resolved = resolve_editor(settings);
    let safe_line = line.max(1);
    let file_str = target.display().to_string();
    let args: Vec<String> = match resolved.family.as_str() {
        "phpstorm" => vec!["--line".into(), safe_line.to_string(), file_str.clone()],
        "sublime" => vec![format!("{}:{}", file_str, safe_line)],
        "notepadpp" => vec![format!("-n{}", safe_line), file_str.clone()],
        "vscode" | "cursor" | "windsurf" | "antigravity" => {
            let loc = if column > 0 {
                format!("{}:{}:{}", file_str, safe_line, column)
            } else {
                format!("{}:{}", file_str, safe_line)
            };
            vec!["--goto".into(), loc]
        }
        _ => vec![file_str.clone()],
    };
    let copy_text = format!("{}:{}", file_str, safe_line);
    spawn_editor(&resolved.executable, &args)?;
    Ok(json!({
        "opened": true,
        "editor": resolved.key,
        "family": resolved.family,
        "executable": resolved.executable,
        "filePath": file_str,
        "line": safe_line,
        "supportsGotoLine": resolved.supports_goto_line,
        "args": args,
        "copyText": copy_text
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_opening_files_outside_project() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();
        let outside = tmp.path().join("secret.txt");
        fs::write(&outside, "x").unwrap();
        let res = open_file_at_line(
            &proj,
            &outside.display().to_string(),
            1,
            0,
            &Settings::default(),
        );
        assert!(res.is_err());
    }
}
