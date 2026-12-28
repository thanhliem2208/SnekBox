use mystack_config::Settings;
use mystack_core::{MyStackError, Result};
use mystack_storage::inside_dir;
use std::path::{Path, PathBuf};
use std::process::Command;

fn resolve_editor_bin(settings: &Settings) -> String {
    match settings.default_editor.as_str() {
        "custom" if !settings.custom_editor_path.trim().is_empty() => {
            settings.custom_editor_path.trim().to_string()
        }
        "cursor" => "cursor".into(),
        "windsurf" => "windsurf".into(),
        "phpstorm" => "phpstorm64.exe".into(),
        "antigravity" => "antigravity".into(),
        _ => "code".into(),
    }
}

pub fn open_in_editor(directory: &Path, settings: &Settings) -> Result<bool> {
    if !directory.exists() {
        return Err(MyStackError::NotFound("Không tìm thấy thư mục dự án.".into()));
    }
    let bin = resolve_editor_bin(settings);
    Command::new(&bin)
        .arg(directory)
        .spawn()
        .map_err(|e| MyStackError::Service(format!("Không mở được editor '{}': {}", bin, e)))?;
    Ok(true)
}

pub fn open_file_at_line(
    project_dir: &Path,
    file_path: &str,
    line: u32,
    column: u32,
    settings: &Settings,
) -> Result<bool> {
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
    let bin = resolve_editor_bin(settings);
    let safe_line = line.max(1);
    let args: Vec<String> = match settings.default_editor.as_str() {
        "phpstorm" => vec![
            "--line".into(),
            safe_line.to_string(),
            target.display().to_string(),
        ],
        _ => {
            let loc = if column > 0 {
                format!("{}:{}:{}", target.display(), safe_line, column)
            } else {
                format!("{}:{}", target.display(), safe_line)
            };
            vec!["--goto".into(), loc]
        }
    };
    Command::new(&bin)
        .args(&args)
        .spawn()
        .map_err(|e| MyStackError::Service(format!("Không mở được editor '{}': {}", bin, e)))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
