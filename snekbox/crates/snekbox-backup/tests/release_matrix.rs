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

#[test]
#[ignore = "requires an isolated MySQL or MariaDB instance"]
fn restore_full_and_database_only_on_live_database() {
    use snekbox_backup::{preview_restore_backup, restore_backup_checked};
    use snekbox_database::{DatabaseClient, DatabaseConnectionOptions};

    let port = std::env::var("SNEKBOX_TEST_DB_PORT").unwrap().parse().unwrap();
    let client = DatabaseClient::new(DatabaseConnectionOptions {
        client_exe: std::env::var("SNEKBOX_TEST_DB_CLIENT").unwrap().into(),
        dump_exe: std::env::var("SNEKBOX_TEST_DB_DUMP").unwrap().into(),
        host: "127.0.0.1".into(),
        port,
        user: "root".into(),
        password: String::new(),
    }).unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let ws = WorkspacePaths::init_v2_workspace(temporary.path().join("ws"), temporary.path().join("bundle")).unwrap();
    let settings = Settings { mysql_port: port, ..Settings::default() };
    let services = HashMap::new();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let source = format!("sb_{token}");
    let full = format!("full-{token}");
    let db_only = format!("data-{token}");
    let directory = ws.www.join("shop");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("index.php"), "source").unwrap();
    fs::write(directory.join(".env"), format!("DB_DATABASE={source}\n")).unwrap();
    let site = SiteRecord {
        name: "shop".into(), directory: directory.display().to_string(),
        db_name: source.clone(), ..Default::default()
    };
    client.create(&source).unwrap();
    let run = || {
        client.execute_query(&source, "CREATE TABLE sample (id INT PRIMARY KEY)", true, 10).unwrap();
        client.execute_query(&source, "INSERT INTO sample VALUES (42)", true, 10).unwrap();
        for (kind, name) in [("full", &full), ("database", &db_only)] {
            let entry = create_backup(&ws, &site, Some(&client), kind, "", 10, None, |_| {}).unwrap();
            let plan = preview_restore_backup(&ws, &settings, &entry.id, "new", name, Some(&client)).unwrap();
            let result = restore_backup_checked(&ws, &settings, &services, &entry.id, "new", name, Some(&client), Some(&plan)).unwrap();
            assert_eq!(result["status"], "success", "{result}");
            let target = result["database"].as_str().unwrap();
            assert_eq!(client.execute_query(target, "SELECT id FROM sample", false, 10).unwrap().rows, vec![vec!["42".to_string()]]);
            let restored = ws.www.join(name);
            if kind == "full" {
                assert_eq!(fs::read_to_string(restored.join("index.php")).unwrap(), "source");
                assert!(fs::read_to_string(restored.join(".env")).unwrap().contains(&format!("DB_DATABASE={target}")));
                assert_eq!(result["steps"]["site"], "done");
            } else {
                assert!(!restored.exists());
                assert_eq!(result["steps"]["site"], "skipped");
            }
        }
    };
    let result = std::panic::catch_unwind(run);
    for db in [source, format!("{}_restored", full.replace('-', "_")), format!("{}_restored", db_only.replace('-', "_"))] {
        if client.exists(&db).unwrap_or(false) {
            client.drop(&db, &db).unwrap();
        }
    }
    result.unwrap();
}
