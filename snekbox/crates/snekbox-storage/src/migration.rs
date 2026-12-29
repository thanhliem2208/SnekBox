use crate::atomic::{read_json_strict, write_json_atomic};
use crate::paths::{detect_layout, LayoutMode, WorkspacePaths};
use chrono::Utc;
use snekbox_core::{SnekBoxError, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageRegionSummary {
    pub key: String,
    pub label: String,
    pub path: String,
    pub bytes: u64,
    pub reclaimable_bytes: u64,
    pub exists: bool,
    pub locked_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupCandidate {
    pub id: String,
    pub region: String,
    pub path: String,
    pub bytes: u64,
    pub age_hours: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPlan {
    pub plan_id: String,
    pub created_at: String,
    pub total_bytes: u64,
    pub items: Vec<CleanupCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupApplyResult {
    pub plan_id: String,
    pub removed_count: usize,
    pub reclaimed_bytes: u64,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationInventoryItem {
    pub source: String,
    pub target: String,
    pub kind: String,
    pub bytes: u64,
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V1InspectionReport {
    pub source_root: String,
    pub layout: String,
    pub inspected_at: String,
    pub total_bytes: u64,
    pub total_items: usize,
    pub blocked_count: usize,
    pub items: Vec<MigrationInventoryItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationPlanReport {
    pub plan_id: String,
    pub source_root: String,
    pub target_root: String,
    pub created_at: String,
    pub can_proceed: bool,
    pub blockers: Vec<String>,
    pub estimated_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationStepRecord {
    pub step_id: String,
    pub source: String,
    pub target: String,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub symlinks_skipped: usize,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationRunReport {
    pub migration_id: String,
    pub source_root: String,
    pub target_root: String,
    pub completed_at: String,
    pub ok: bool,
    pub total_files_copied: usize,
    pub total_bytes_copied: u64,
    pub sites_split: usize,
    pub sqlite_imported: crate::sqlite::MigrationSummary,
    pub steps: Vec<MigrationStepRecord>,
    pub journal_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackExportReport {
    pub v2_root: String,
    pub out_v1_dir: String,
    pub exported_at: String,
    pub settings_exported: bool,
    pub sites_merged: usize,
    pub sqlite_exported: bool,
    pub notes: Vec<String>,
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & 0x0400) != 0 {
            return true;
        }
    }
    false
}

fn copy_tree_safe(src: &Path, dst: &Path) -> Result<(usize, u64, usize)> {
    fs::create_dir_all(dst)?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut skipped_links = 0usize;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let meta = match fs::symlink_metadata(&from) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if is_reparse_or_symlink(&meta) {
            skipped_links += 1;
            continue;
        }
        let to = dst.join(entry.file_name());
        if meta.is_dir() {
            let (f, b, l) = copy_tree_safe(&from, &to)?;
            files += f;
            bytes = bytes.saturating_add(b);
            skipped_links += l;
        } else if meta.is_file() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            let copied = fs::copy(&from, &to)?;
            files += 1;
            bytes = bytes.saturating_add(copied);
        }
    }
    Ok((files, bytes, skipped_links))
}

fn copy_file_checked(src: &Path, dst: &Path) -> Result<(usize, u64)> {
    if !src.exists() || !src.is_file() {
        return Ok((0, 0));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let copied = fs::copy(src, dst)?;
    Ok((1, copied))
}

fn sha256_file_hex(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let Ok(mut f) = fs::File::open(path) else {
        return String::new();
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return String::new(),
        }
    }
    hex::encode(hasher.finalize())
}

pub fn run_v1_to_v2_migration(source_root: &Path, target_root: &Path) -> Result<MigrationRunReport> {
    let plan = plan_v1_to_v2(source_root, target_root)?;
    if !plan.can_proceed {
        return Err(SnekBoxError::Conflict(format!(
            "Không thể chạy chuyển đổi: {}",
            plan.blockers.join(" | ")
        )));
    }
    fs::create_dir_all(target_root)?;
    let migration_id = format!(
        "mig_{}_{}",
        Utc::now().format("%Y%m%d%H%M%S"),
        &Uuid::new_v4().simple().to_string()[..6]
    );

    let v2_dirs = [
        "core",
        "bin",
        "config/app",
        "config/sites",
        "config/services",
        "config/profiles",
        "data/app/migrations",
        "data/ssl",
        "data/secrets/phpmyadmin",
        "data/secrets/license",
        "www",
        "backups/projects",
        "backups/database",
        "backups/deploy",
        "backups/config",
        "backups/migrations",
        "storage/logs/app",
        "storage/logs/services",
        "storage/logs/v1-archive",
        "storage/tmp/jobs",
        "storage/runtime/locks",
        "storage/sessions",
        "storage/downloads",
        "storage/reports/nasani",
        "storage/reports/diagnostics",
        "storage/reports/migrations",
        "user/templates",
        "user/snippets",
        "user/sql",
        "user/scripts",
        "user/exports",
    ];
    for d in v2_dirs {
        fs::create_dir_all(target_root.join(d))?;
    }

    let mut steps = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;

    let dir_copies: &[(&str, &str, &str)] = &[
        ("copy_bin", "bin", "bin"),
        ("copy_www", "www", "www"),
        ("copy_ssl", "data/ssl", "data/ssl"),
        ("copy_backups", "data/backups", "backups/projects"),
        ("copy_deploy_backups", "data/deploy-backups", "backups/deploy"),
        ("copy_sql_samples", "data/sql_samples", "user/sql"),
        ("copy_nasani_reports", "data/nasani-reports", "storage/reports/nasani"),
        ("copy_logs", "logs", "storage/logs/v1-archive"),
    ];
    for (step_id, src_rel, dst_rel) in dir_copies {
        let src = source_root.join(src_rel);
        if !src.exists() || !src.is_dir() {
            continue;
        }
        let dst = target_root.join(dst_rel);
        let (f, b, l) = copy_tree_safe(&src, &dst)?;
        total_files += f;
        total_bytes = total_bytes.saturating_add(b);
        steps.push(MigrationStepRecord {
            step_id: (*step_id).into(),
            source: src.display().to_string(),
            target: dst.display().to_string(),
            files_copied: f,
            bytes_copied: b,
            symlinks_skipped: l,
            status: "ok".into(),
            detail: if l > 0 {
                Some(format!("Đã bỏ qua {} symlink/junction.", l))
            } else {
                None
            },
        });
    }

    let file_copies: &[(&str, &str, &str)] = &[
        ("copy_settings", "data/settings.json", "config/app/settings.json"),
        ("copy_presets", "data/scaffold-presets.json", "config/app/scaffold-presets.json"),
        ("copy_workspace_prefs", "data/workspace-prefs.json", "config/app/workspace-prefs.json"),
        ("copy_terminal_cmds", "data/terminal-commands.json", "config/app/terminal-commands.json"),
        ("copy_deploy_profiles", "data/deploy-profiles.json", "config/profiles/deploy-profiles.json"),
        ("copy_ai_config", "data/ai-config.json", "config/profiles/ai-config.json"),
        ("copy_pma_secret", "data/phpmyadmin/secret", "data/secrets/phpmyadmin/secret"),
    ];
    for (step_id, src_rel, dst_rel) in file_copies {
        let src = source_root.join(src_rel);
        if !src.exists() {
            continue;
        }
        let dst = target_root.join(dst_rel);
        let (f, b) = copy_file_checked(&src, &dst)?;
        total_files += f;
        total_bytes = total_bytes.saturating_add(b);
        let src_sha = sha256_file_hex(&src);
        let dst_sha = sha256_file_hex(&dst);
        if !src_sha.is_empty() && src_sha != dst_sha {
            return Err(SnekBoxError::Storage(format!(
                "Checksum không khớp khi sao chép {}.",
                src_rel
            )));
        }
        steps.push(MigrationStepRecord {
            step_id: (*step_id).into(),
            source: src.display().to_string(),
            target: dst.display().to_string(),
            files_copied: f,
            bytes_copied: b,
            symlinks_skipped: 0,
            status: "ok".into(),
            detail: None,
        });
    }

    let mut sites_split = 0usize;
    let v1_sites_file = source_root.join("data/sites.json");
    if v1_sites_file.exists() {
        let val: serde_json::Value = read_json_strict(&v1_sites_file)?;
        if let Some(obj) = val.as_object() {
            for (site_id, entry) in obj {
                if !snekbox_core::valid_site_name(site_id) {
                    continue;
                }
                let mut cloned = entry.clone();
                if let Some(map) = cloned.as_object_mut() {
                    map.entry("id".to_string())
                        .or_insert_with(|| serde_json::Value::String(site_id.clone()));
                }
                let out_file = target_root.join("config/sites").join(format!("{}.json", site_id));
                write_json_atomic(&out_file, &cloned, false)?;
                sites_split += 1;
            }
            total_files += sites_split;
            steps.push(MigrationStepRecord {
                step_id: "split_sites".into(),
                source: v1_sites_file.display().to_string(),
                target: target_root.join("config/sites").display().to_string(),
                files_copied: sites_split,
                bytes_copied: 0,
                symlinks_skipped: 0,
                status: "ok".into(),
                detail: Some(format!("Đã tách {} cấu hình site.", sites_split)),
            });
        }
    }

    for engine in ["mysql", "mariadb"] {
        let src_db = source_root.join("data").join(engine).join("data");
        if src_db.exists() && src_db.is_dir() {
            let dst_db = target_root.join("data").join(engine).join("default").join("data");
            let (f, b, l) = copy_tree_safe(&src_db, &dst_db)?;
            let meta = serde_json::json!({
                "engine": engine,
                "instanceId": "default",
                "status": "ready",
                "migratedAt": Utc::now().to_rfc3339(),
                "sourcePath": src_db.display().to_string(),
            });
            write_json_atomic(
                &target_root.join("data").join(engine).join("default").join("instance.json"),
                &meta,
                false,
            )?;
            total_files += f;
            total_bytes = total_bytes.saturating_add(b);
            steps.push(MigrationStepRecord {
                step_id: format!("copy_db_{}", engine),
                source: src_db.display().to_string(),
                target: dst_db.display().to_string(),
                files_copied: f,
                bytes_copied: b,
                symlinks_skipped: l,
                status: "ok".into(),
                detail: None,
            });
        }
    }

    let mut db = crate::sqlite::AppDatabase::open(&target_root.join("data/app/snekbox.db"))?;
    let sqlite_summary = db.import_v1_json_data(&source_root.join("data"))?;
    steps.push(MigrationStepRecord {
        step_id: "import_sqlite".into(),
        source: source_root.join("data").display().to_string(),
        target: target_root.join("data/app/snekbox.db").display().to_string(),
        files_copied: 1,
        bytes_copied: 0,
        symlinks_skipped: 0,
        status: "ok".into(),
        detail: Some(format!(
            "activity={} jobs={} schedules={}",
            sqlite_summary.activity_imported,
            sqlite_summary.jobs_imported,
            sqlite_summary.backup_schedules_imported
        )),
    });

    let journal_path = target_root
        .join("data/app/migrations")
        .join(&migration_id)
        .join("journal.json");
    let report = MigrationRunReport {
        migration_id,
        source_root: source_root.display().to_string(),
        target_root: target_root.display().to_string(),
        completed_at: Utc::now().to_rfc3339(),
        ok: true,
        total_files_copied: total_files,
        total_bytes_copied: total_bytes,
        sites_split,
        sqlite_imported: sqlite_summary,
        steps,
        journal_path: journal_path.display().to_string(),
    };
    write_json_atomic(&journal_path, &report, false)?;
    write_json_atomic(
        &target_root.join("snekbox.json"),
        &crate::paths::WorkspaceMarker::new_v2(),
        false,
    )?;
    Ok(report)
}

pub fn export_v2_rollback_to_v1(v2_root: &Path, out_v1_dir: &Path) -> Result<RollbackExportReport> {
    if !v2_root.join("snekbox.json").exists() && !v2_root.join("mystack.json").exists() {
        return Err(SnekBoxError::NotFound(
            "Thư mục nguồn không phải workspace v2 (thiếu snekbox.json).".into(),
        ));
    }
    let workspace = crate::paths::WorkspacePaths::open(v2_root.to_path_buf(), v2_root.to_path_buf())?;
    if let (Ok(cv), Ok(co)) = (fs::canonicalize(v2_root), fs::canonicalize(out_v1_dir)) {
        if co.starts_with(&cv) || cv.starts_with(&co) {
            return Err(SnekBoxError::Conflict(
                "Thư mục xuất quay lui v1 phải nằm ngoài workspace v2.".into(),
            ));
        }
    }
    let out_data = out_v1_dir.join("data");
    fs::create_dir_all(&out_data)?;
    let mut notes = Vec::new();

    let v2_settings = workspace.settings_file();
    let settings_exported = if v2_settings.exists() {
        let _ = copy_file_checked(&v2_settings, &out_data.join("settings.json"))?;
        true
    } else {
        notes.push("Không tìm thấy config/app/settings.json.".into());
        false
    };

    let mut sites_merged = 0usize;
    let sites_dir = workspace.sites_config_dir();
    if sites_dir.exists() {
        let mut map = serde_json::Map::new();
        for entry in fs::read_dir(&sites_dir)?.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(mut val) = read_json_strict::<serde_json::Value>(&p) {
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let id = val
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&stem)
                    .to_string();
                if let Some(obj) = val.as_object_mut() {
                    if obj.remove("id").is_some() {
                        notes.push(format!("Site '{}' đã gỡ trường 'id' riêng của v2.", id));
                    }
                }
                map.insert(id, val);
                sites_merged += 1;
            }
        }
        write_json_atomic(
            &out_data.join("sites.json"),
            &serde_json::Value::Object(map),
            false,
        )?;
    }

    let db_file = workspace.sqlite_db_file();
    let sqlite_exported = if db_file.exists() {
        let db = crate::sqlite::AppDatabase::open(&db_file)?;
        db.export_to_v1_json(&out_data)?;
        true
    } else {
        notes.push("Không tìm thấy data/app/snekbox.db.".into());
        false
    };

    Ok(RollbackExportReport {
        v2_root: v2_root.display().to_string(),
        out_v1_dir: out_v1_dir.display().to_string(),
        exported_at: Utc::now().to_rfc3339(),
        settings_exported,
        sites_merged,
        sqlite_exported,
        notes,
    })
}

pub fn safe_dir_size(path: &Path, max_entries: usize) -> u64 {
    dir_size_estimate(path, max_entries).0
}

pub fn dir_size_estimate(path: &Path, max_entries: usize) -> (u64, bool) {
    crate::performance::record(|metrics| metrics.directory_scans += 1);
    if !path.exists() {
        return (0, false);
    }
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut incomplete = false;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { incomplete = true; continue };
        for entry in entries {
            let Ok(entry) = entry else { incomplete = true; continue };
            if seen >= max_entries {
                return (total, true);
            }
            seen += 1;
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else { incomplete = true; continue };
            if is_reparse_or_symlink(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    (total, incomplete)
}

pub fn storage_overview(paths: &WorkspacePaths) -> Vec<StorageRegionSummary> {
    let regions = [
        ("core", "Tài nguyên phát hành (core)", &paths.core, Some("Chỉ thay khi nâng cấp ứng dụng")),
        ("bin", "Dịch vụ & Runtime (bin)", &paths.bin, Some("Quản lý trong mục Dịch vụ")),
        ("config", "Cấu hình (config)", &paths.config, Some("Dữ liệu cấu hình người dùng")),
        ("data", "Dữ liệu DB & Bảo mật (data)", &paths.data, Some("Không dọn tự động")),
        ("www", "Mã nguồn website (www)", &paths.www, Some("Mã nguồn dự án")),
        ("backups", "Bản sao lưu (backups)", &paths.backups, Some("Quản lý theo chính sách giữ bản")),
        ("storage", "Nhật ký, tạm & tải về (storage)", &paths.storage, None),
        ("user", "Tài liệu cá nhân (user)", &paths.user, Some("Không thuộc cache")),
    ];

    regions
        .into_iter()
        .map(|(key, label, p, locked)| {
            let bytes = safe_dir_size(p, 25_000);
            let reclaimable = if key == "storage" {
                safe_dir_size(&paths.tmp, 5_000).saturating_add(safe_dir_size(&paths.downloads, 5_000))
            } else {
                0
            };
            StorageRegionSummary {
                key: key.to_string(),
                label: label.to_string(),
                path: p.display().to_string(),
                bytes,
                reclaimable_bytes: reclaimable,
                exists: p.exists(),
                locked_reason: locked.map(|s| s.to_string()),
            }
        })
        .collect()
}

fn cleanup_plan_file(paths: &WorkspacePaths, plan_id: &str) -> PathBuf {
    paths.tmp.join(format!("cleanup-plan-{}.json", plan_id))
}

pub fn cleanup_preview(paths: &WorkspacePaths, min_tmp_hours: u64, min_download_days: u64) -> Result<CleanupPlan> {
    let now = SystemTime::now();
    let tmp_cutoff = Duration::from_secs(min_tmp_hours.saturating_mul(3600));
    let dl_cutoff = Duration::from_secs(min_download_days.saturating_mul(86400));
    let mut items = Vec::new();

    collect_cleanup_candidates(&paths.tmp, "tmp", tmp_cutoff, now, "Tệp tạm cũ quá hạn", &mut items);
    collect_cleanup_candidates(&paths.downloads, "downloads", dl_cutoff, now, "Gói tải có thể tải lại", &mut items);

    let total_bytes: u64 = items.iter().map(|i| i.bytes).sum();
    let plan = CleanupPlan {
        plan_id: Uuid::new_v4().to_string(),
        created_at: Utc::now().to_rfc3339(),
        total_bytes,
        items,
    };
    write_json_atomic(&cleanup_plan_file(paths, &plan.plan_id), &plan, false)?;
    Ok(plan)
}

fn collect_cleanup_candidates(
    dir: &Path,
    region: &str,
    min_age: Duration,
    now: SystemTime,
    reason: &str,
    out: &mut Vec<CleanupCandidate>,
) {
    if !dir.exists() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("cleanup-plan-") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&p) else { continue };
        if is_reparse_or_symlink(&meta) {
            continue;
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .unwrap_or_default();
        if age < min_age {
            continue;
        }
        let bytes = if meta.is_dir() {
            safe_dir_size(&p, 5_000)
        } else {
            meta.len()
        };
        out.push(CleanupCandidate {
            id: Uuid::new_v4().to_string(),
            region: region.to_string(),
            path: p.display().to_string(),
            bytes,
            age_hours: age.as_secs() / 3600,
            reason: reason.to_string(),
        });
    }
}

pub fn cleanup_apply(paths: &WorkspacePaths, plan_id: &str) -> Result<CleanupApplyResult> {
    if plan_id.contains("..") || plan_id.contains('/') || plan_id.contains('\\') {
        return Err(SnekBoxError::Security("ID kế hoạch dọn dẹp không hợp lệ.".into()));
    }
    let plan_path = cleanup_plan_file(paths, plan_id);
    if !plan_path.exists() {
        return Err(SnekBoxError::NotFound("Không tìm thấy kế hoạch dọn dẹp đã duyệt.".into()));
    }
    let plan: CleanupPlan = read_json_strict(&plan_path)?;
    let mut removed_count = 0usize;
    let mut reclaimed_bytes = 0u64;
    let mut skipped = Vec::new();

    for item in plan.items {
        let p = PathBuf::from(&item.path);
        let allowed_base = if item.region == "tmp" {
            &paths.tmp
        } else if item.region == "downloads" {
            &paths.downloads
        } else {
            skipped.push(item.path);
            continue;
        };
        if !crate::sites::inside_dir(allowed_base, &p) {
            skipped.push(item.path);
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&p) else {
            skipped.push(item.path);
            continue;
        };
        if is_reparse_or_symlink(&meta) {
            skipped.push(item.path);
            continue;
        }
        let res = if meta.is_dir() {
            fs::remove_dir_all(&p)
        } else {
            fs::remove_file(&p)
        };
        if res.is_ok() {
            removed_count += 1;
            reclaimed_bytes = reclaimed_bytes.saturating_add(item.bytes);
        } else {
            skipped.push(item.path);
        }
    }
    let _ = fs::remove_file(&plan_path);
    Ok(CleanupApplyResult {
        plan_id: plan_id.to_string(),
        removed_count,
        reclaimed_bytes,
        skipped,
    })
}

pub fn inspect_v1_workspace(source_root: &Path) -> Result<V1InspectionReport> {
    if !source_root.exists() {
        return Err(SnekBoxError::NotFound("Thư mục nguồn không tồn tại.".into()));
    }
    let layout = detect_layout(source_root);
    let mappings: &[(&str, &str, &str)] = &[
        ("bin", "bin", "binary"),
        ("www", "www", "sites"),
        ("data/settings.json", "config/app/settings.json", "config"),
        ("data/sites.json", "config/sites/", "config"),
        ("data/mysql/data", "data/mysql/default/data", "database"),
        ("data/mariadb/data", "data/mariadb/default/data", "database"),
        ("data/ssl", "data/ssl", "secrets"),
        ("data/phpmyadmin/secret", "data/secrets/phpmyadmin/secret", "secrets"),
        ("data/backups", "backups/projects", "backup"),
        ("data/deploy-backups", "backups/deploy", "backup"),
        ("data/activity.json", "data/app/snekbox.db#activity_logs", "sqlite"),
        ("data/jobs.json", "data/app/snekbox.db#jobs", "sqlite"),
        ("data/backup-schedule.json", "data/app/snekbox.db#backup_schedules", "sqlite"),
        ("data/nasani-reports", "storage/reports/nasani", "report"),
        ("data/downloads", "storage/downloads", "cache"),
        ("data/sql_samples", "user/sql", "user"),
        ("logs", "storage/logs", "logs"),
    ];

    let mut items = Vec::new();
    let mut total_bytes = 0u64;
    let mut blocked_count = 0usize;

    for (src_rel, dst_rel, kind) in mappings {
        let src_path = source_root.join(src_rel);
        if !src_path.exists() {
            continue;
        }
        let bytes = if src_path.is_dir() {
            safe_dir_size(&src_path, 15_000)
        } else {
            fs::metadata(&src_path).map(|m| m.len()).unwrap_or(0)
        };
        let mut status = "ready".to_string();
        let mut reason = None;
        if *kind == "database" {
            let engine = if src_rel.contains("mysql") { "mysql" } else { "mariadb" };
            let marker = source_root.join("data").join(engine).join(".initialized");
            if !marker.exists() && bytes > 0 {
                status = "blocked".to_string();
                reason = Some("Có dữ liệu DB nhưng thiếu .initialized — cần kiểm tra trước khi chuyển.".into());
                blocked_count += 1;
            }
        }
        total_bytes = total_bytes.saturating_add(bytes);
        items.push(MigrationInventoryItem {
            source: src_path.display().to_string(),
            target: dst_rel.to_string(),
            kind: kind.to_string(),
            bytes,
            status,
            reason,
        });
    }

    Ok(V1InspectionReport {
        source_root: source_root.display().to_string(),
        layout: layout.as_str().to_string(),
        inspected_at: Utc::now().to_rfc3339(),
        total_bytes,
        total_items: items.len(),
        blocked_count,
        items,
    })
}

pub fn plan_v1_to_v2(source_root: &Path, target_root: &Path) -> Result<MigrationPlanReport> {
    let report = inspect_v1_workspace(source_root)?;
    let mut blockers = Vec::new();
    if detect_layout(source_root) == LayoutMode::HybridConflict {
        blockers.push("Nguồn đang lẫn cả dấu vết v1 và snekbox.json v2.".into());
    }
    if target_root.exists() {
        let non_empty = fs::read_dir(target_root)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);
        if non_empty {
            blockers.push("Thư mục đích phải trống trước khi lập kế hoạch chuyển đổi.".into());
        }
    }
    if let (Ok(cs), Ok(ct)) = (fs::canonicalize(source_root), fs::canonicalize(target_root)) {
        if ct.starts_with(&cs) || cs.starts_with(&ct) {
            blockers.push("Thư mục đích không được nằm bên trong hoặc chứa thư mục nguồn.".into());
        }
    }
    for item in &report.items {
        if item.status == "blocked" {
            if let Some(ref r) = item.reason {
                blockers.push(format!("{}: {}", item.source, r));
            }
        }
    }
    Ok(MigrationPlanReport {
        plan_id: Uuid::new_v4().to_string(),
        source_root: source_root.display().to_string(),
        target_root: target_root.display().to_string(),
        created_at: Utc::now().to_rfc3339(),
        can_proceed: blockers.is_empty(),
        blockers,
        estimated_bytes: report.total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_preview_and_apply_respects_plan_and_bounds() {
        let tmp = tempfile::tempdir().unwrap();
        let bundled = tmp.path().join("bundled");
        let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), bundled).unwrap();
        let old_tmp = ws.tmp.join("stale.tmp");
        let file = fs::File::create(&old_tmp).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(7200))
            .unwrap();
        drop(file);

        let plan = cleanup_preview(&ws, 1, 1).unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(Path::new(&plan.items[0].path), old_tmp);
        let result = cleanup_apply(&ws, &plan.plan_id).unwrap();
        assert_eq!(result.removed_count, 1);
        assert!(!old_tmp.exists());

        let bad = cleanup_apply(&ws, "../escape");
        assert!(bad.is_err());
    }

    #[test]
    fn inspects_v1_and_blocks_missing_db_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("v1");
        let dst = tmp.path().join("v2");
        fs::create_dir_all(src.join("data/mysql/data")).unwrap();
        fs::write(src.join("data/settings.json"), "{}").unwrap();
        fs::write(src.join("data/mysql/data/ibdata1"), b"1234").unwrap();
        let report = inspect_v1_workspace(&src).unwrap();
        assert_eq!(report.blocked_count, 1);
        let plan = plan_v1_to_v2(&src, &dst).unwrap();
        assert!(!plan.can_proceed);
    }
}
