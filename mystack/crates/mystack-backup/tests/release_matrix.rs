use mystack_backup::{create_backup, list_backups, strip_database_directives, verify_backup};
use mystack_core::SiteRecord;
use mystack_storage::WorkspacePaths;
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
    let zip_path = ws.backup_projects_dir().join(&entry.file);
    fs::write(&zip_path, b"corrupted").unwrap();
    assert_eq!(verify_backup(&ws, &entry.id).unwrap()["ok"], false);
    assert_eq!(list_backups(&ws).len(), 1);
}

#[test]
fn db02_strips_dangerous_db_directives() {
    assert!(strip_database_directives("CREATE DATABASE testdb;").is_none());
    assert!(strip_database_directives("DROP DATABASE testdb;").is_none());
    assert!(strip_database_directives("USE `testdb`;").is_none());
    assert!(strip_database_directives("INSERT INTO t VALUES (1);").is_some());
}
