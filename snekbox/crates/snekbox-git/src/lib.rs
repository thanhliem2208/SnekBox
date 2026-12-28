use snekbox_core::{SnekBoxError, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileStatus {
    pub status: String,
    pub staged: bool,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusResult {
    pub is_repo: bool,
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitFileStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBranchInfo {
    pub name: String,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLogEntry {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub subject: String,
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.args(["-c", "core.quotepath=false"])
        .args(args)
        .current_dir(dir);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .map_err(|e| SnekBoxError::Service(format!("Không chạy được git: {}", e)))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SnekBoxError::Service(if stderr.is_empty() {
            format!("Git thoát với mã {:?}", output.status.code())
        } else {
            stderr
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn is_git_available() -> (bool, String) {
    let mut cmd = Command::new("git");
    cmd.arg("--version");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => {
            (true, String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        _ => (false, String::new()),
    }
}

pub fn parse_porcelain_status(out: &str) -> GitStatusResult {
    static AHEAD_RE: OnceLock<Regex> = OnceLock::new();
    static BEHIND_RE: OnceLock<Regex> = OnceLock::new();
    let ahead_re = AHEAD_RE.get_or_init(|| Regex::new(r"ahead (\d+)").unwrap());
    let behind_re = BEHIND_RE.get_or_init(|| Regex::new(r"behind (\d+)").unwrap());

    let mut branch = String::new();
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut files = Vec::new();

    for line in out.lines().filter(|l| !l.is_empty()) {
        if let Some(header) = line.strip_prefix("## ") {
            branch = header
                .split(['.', ' '])
                .next()
                .unwrap_or(header)
                .to_string();
            if let Some(c) = ahead_re.captures(header) {
                ahead = c[1].parse().unwrap_or(0);
            }
            if let Some(c) = behind_re.captures(header) {
                behind = c[1].parse().unwrap_or(0);
            }
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let xy = &line[..2];
        let x = xy.chars().next().unwrap_or(' ');
        let path_part = line[3..].trim().to_string();
        let st_trim = xy.trim();
        files.push(GitFileStatus {
            status: if st_trim.is_empty() {
                "M".to_string()
            } else {
                st_trim.to_string()
            },
            staged: x != ' ' && x != '?',
            path: path_part,
        });
    }

    GitStatusResult {
        is_repo: true,
        branch,
        ahead,
        behind,
        files,
    }
}

pub fn get_status(dir: &Path) -> Result<GitStatusResult> {
    if !dir.exists() {
        return Err(SnekBoxError::NotFound(
            "Không tìm thấy thư mục dự án.".into(),
        ));
    }
    if !dir.join(".git").exists() {
        return Ok(GitStatusResult {
            is_repo: false,
            branch: String::new(),
            ahead: 0,
            behind: 0,
            files: Vec::new(),
        });
    }
    let out = run_git(dir, &["status", "--porcelain=v1", "-b"])?;
    Ok(parse_porcelain_status(&out))
}

pub fn get_diff(dir: &Path, file_path: &str) -> Result<String> {
    let mut args = vec!["diff"];
    if !file_path.is_empty() {
        args.push("--");
        args.push(file_path);
    }
    let diff = run_git(dir, &args)?;
    if !diff.trim().is_empty() || file_path.is_empty() {
        return Ok(diff);
    }
    let full = dir.join(file_path);
    if full.is_file() {
        if let Ok(meta) = fs::metadata(&full) {
            if meta.len() < 200_000 {
                let raw = fs::read_to_string(&full).unwrap_or_default();
                let preview: Vec<String> = raw.lines().take(200).map(|l| format!("+{}", l)).collect();
                return Ok(preview.join("\n"));
            }
        }
    }
    Ok(String::new())
}

pub fn get_branches(dir: &Path) -> Result<Vec<GitBranchInfo>> {
    let out = run_git(dir, &["branch", "-a", "--format=%(refname:short)|%(HEAD)"])?;
    Ok(out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut parts = line.split('|');
            GitBranchInfo {
                name: parts.next().unwrap_or("").to_string(),
                current: parts.next() == Some("*"),
            }
        })
        .collect())
}

pub fn checkout_branch(dir: &Path, branch: &str, create_new: bool) -> Result<GitStatusResult> {
    let clean = branch.trim();
    if clean.is_empty()
        || clean
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
    {
        return Err(SnekBoxError::Validation("Tên branch không hợp lệ.".into()));
    }
    if create_new {
        run_git(dir, &["checkout", "-b", clean])?;
    } else {
        run_git(dir, &["checkout", clean])?;
    }
    get_status(dir)
}

pub fn commit_changes(dir: &Path, message: &str, files: &[String]) -> Result<Value> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(SnekBoxError::Validation(
            "Vui lòng nhập nội dung commit.".into(),
        ));
    }
    if files.is_empty() {
        run_git(dir, &["add", "-A"])?;
    } else {
        let mut add_args = vec!["add", "--"];
        for f in files {
            add_args.push(f.as_str());
        }
        run_git(dir, &add_args)?;
    }
    let out = run_git(dir, &["commit", "-m", msg])?;
    let status = get_status(dir)?;
    Ok(json!({ "output": out.trim(), "status": status }))
}

pub fn pull(dir: &Path) -> Result<Value> {
    let out = run_git(dir, &["pull"])?;
    Ok(json!({ "output": out.trim(), "status": get_status(dir)? }))
}

pub fn push(dir: &Path) -> Result<Value> {
    let out = run_git(dir, &["push"])?;
    Ok(json!({ "output": out.trim(), "status": get_status(dir)? }))
}

pub fn get_log(dir: &Path, limit: usize) -> Result<Vec<GitLogEntry>> {
    if !dir.join(".git").exists() {
        return Ok(Vec::new());
    }
    let n = limit.clamp(1, 200);
    let n_flag = format!("-n{}", n);
    let out = run_git(
        dir,
        &["log", &n_flag, "--pretty=format:%h|%an|%ad|%s", "--date=short"],
    )?;
    Ok(out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let parts: Vec<&str> = line.split('|').collect();
            GitLogEntry {
                hash: parts.first().copied().unwrap_or("").to_string(),
                author: parts.get(1).copied().unwrap_or("").to_string(),
                date: parts.get(2).copied().unwrap_or("").to_string(),
                subject: if parts.len() > 3 {
                    parts[3..].join("|")
                } else {
                    String::new()
                },
            }
        })
        .collect())
}

pub fn clone_repo(url: &str, dest_dir: &Path) -> Result<Value> {
    let clean = url.trim();
    let lower = clean.to_ascii_lowercase();
    if !lower.starts_with("http://")
        && !lower.starts_with("https://")
        && !lower.starts_with("git@")
        && !lower.starts_with("ssh://")
    {
        return Err(SnekBoxError::Validation("URL repository không hợp lệ.".into()));
    }
    if dest_dir.exists() {
        return Err(SnekBoxError::Conflict("Thư mục đích đã tồn tại.".into()));
    }
    if let Some(parent) = dest_dir.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut cmd = Command::new("git");
    cmd.args(["clone", "--depth", "1", clean, &dest_dir.display().to_string()]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(SnekBoxError::Service(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(json!({ "destDir": dest_dir.display().to_string() }))
}

pub fn gitignore_preset(preset: &str) -> &'static str {
    match preset {
        "nasani" => "vendor/\nnode_modules/\n.env\n.env.bak\ncaches/*\n!caches/.htaccess\n!caches/.gitkeep\ncompiled/*\n!compiled/.gitkeep\nthumbs/*\n!thumbs/.htaccess\n!thumbs/.gitkeep\n*.log\n.DS_Store\nThumbs.db\n",
        "laravel" => "/vendor\n/node_modules\n/.env\n/public/hot\n/public/storage\n/storage/*.key\n/storage/logs/*.log\n/bootstrap/cache/*.php\n.DS_Store\nThumbs.db\n",
        "wordpress" => "wp-config.php\nwp-content/uploads/\nwp-content/cache/\nwp-content/upgrade/\n*.log\n.DS_Store\nThumbs.db\n",
        _ => "vendor/\nnode_modules/\n.env\n*.log\n.DS_Store\nThumbs.db\n",
    }
}

pub fn create_gitignore(dir: &Path, preset: &str) -> Result<Value> {
    if !dir.exists() {
        return Err(SnekBoxError::NotFound(
            "Không tìm thấy thư mục dự án.".into(),
        ));
    }
    let content = gitignore_preset(preset);
    let target = dir.join(".gitignore");
    fs::write(&target, content)?;
    Ok(json!({
        "path": target.display().to_string(),
        "preset": preset,
        "bytes": content.len()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_porcelain_and_writes_gitignore() {
        let sample = "## main...origin/main [ahead 2, behind 1]\n M index.php\n?? new.txt\n";
        let st = parse_porcelain_status(sample);
        assert_eq!(st.branch, "main");
        assert_eq!(st.ahead, 2);
        assert_eq!(st.behind, 1);
        assert_eq!(st.files.len(), 2);

        let tmp = tempfile::tempdir().unwrap();
        let res = create_gitignore(tmp.path(), "nasani").unwrap();
        assert!(res.get("bytes").unwrap().as_u64().unwrap() > 0);
        assert!(tmp.path().join(".gitignore").exists());
    }
}
