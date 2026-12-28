use snekbox_backup::{
    create_backup, list_backups, load_backup_schedule, restore_backup, strip_database_directives,
    test_restore_backup, update_backup_schedule, verify_backup, BackupScheduler,
};
use snekbox_config::Settings;
use snekbox_core::SiteRecord;
use snekbox_storage::WorkspacePaths;
use serde_json::json;
use std::collections::HashMap;
use std::fs;

#[test]
fn fs03_tampered_backup_fails_verification() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("b")).unwrap();
    let site_dir = ws.www.join("blog");
    fs::create_dir_all(&site_dir).unwrap();
    fs::write(site_dir.join("index.php"), "<?php echo 'blog';").unwrap();
    let site = SiteRecord {
        name: "blog".into(),
        host: "blog.test".into(),
        directory: site_dir.display().to_string(),
        docroot: site_dir.display().to_string(),
        ..SiteRecord::default()
    };
    let entry = create_backup(&ws, &site, None, "source", "ok", 5, None, |_| {}).unwrap();
    assert_eq!(verify_backup(&ws, &entry.id).unwrap()["ok"], true);
    let report = test_restore_backup(&ws, &entry.id, None, false, |_| {}).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["sha256Ok"], true);
    assert_eq!(report["cleanedUp"], true);
    let zip_path = ws.backup_projects_dir().join(&entry.file);
    fs::write(&zip_path, b"corrupted").unwrap();
    assert_eq!(verify_backup(&ws, &entry.id).unwrap()["ok"], false);
    let bad_report = test_restore_backup(&ws, &entry.id, None, false, |_| {}).unwrap();
    assert_eq!(bad_report["ok"], false);
    assert_eq!(bad_report["sha256Ok"], false);
    assert_eq!(list_backups(&ws).len(), 1);
}

#[test]
fn db02_strips_dangerous_db_directives() {
    assert!(strip_database_directives("CREATE DATABASE testdb;").is_none());
    assert!(strip_database_directives("DROP DATABASE testdb;").is_none());
    assert!(strip_database_directives("USE `testdb`;").is_none());
    assert!(strip_database_directives("INSERT INTO t VALUES (1);").is_some());
}

#[test]
fn bk03_v2_schedule_upsert_and_new_restore_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("b")).unwrap();
    let sched_file = ws.backup_schedule_file();
    let updated = update_backup_schedule(
        &sched_file,
        &json!({
            "project": "shop",
            "enabled": true,
            "type": "source",
            "intervalHours": 12,
            "retention": 7
        }),
    )
    .unwrap();
    assert_eq!(updated.version, 2);
    assert_eq!(updated.items.len(), 1);
    assert_eq!(updated.items[0].project, "shop");
    assert_eq!(load_backup_schedule(&sched_file).items.len(), 1);
    let mut scheduler = BackupScheduler::new();
    assert!(scheduler.due_items(&updated).is_empty());

    let site_dir = ws.www.join("shop");
    fs::create_dir_all(&site_dir).unwrap();
    fs::write(site_dir.join("index.php"), "<?php echo 'shop';").unwrap();
    let site = SiteRecord {
        name: "shop".into(),
        host: "shop.test".into(),
        directory: site_dir.display().to_string(),
        docroot: site_dir.display().to_string(),
        ..SiteRecord::default()
    };
    let entry = create_backup(&ws, &site, None, "source", "ok", 5, None, |_| {}).unwrap();
    let settings = Settings::default();
    let services = HashMap::new();
    let restored = restore_backup(
        &ws,
        &settings,
        &services,
        &entry.id,
        "new",
        "shop-copy",
        true,
        None,
    )
    .unwrap();
    assert_eq!(restored["project"], "shop-copy");
    assert!(ws.www.join("shop-copy").join("index.php").exists());
}
