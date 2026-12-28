use snekbox_storage::{
    cleanup_apply, export_v2_rollback_to_v1, inspect_v1_workspace, plan_v1_to_v2,
    run_v1_to_v2_migration, validate_non_overlapping_roots, AppDatabase, JobQueue, JobSpec,
    LayoutMode, WorkspacePaths,
};
use serde_json::json;
use std::fs;

#[test]
fn fs01_unicode_and_spaces_root_works() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("SnekBox Dự Án Mới");
    let bundled = tmp.path().join("bundled");
    let ws = WorkspacePaths::init_v2_workspace(root.clone(), bundled).unwrap();
    assert_eq!(ws.layout, LayoutMode::V2);
    assert!(ws.root.join("snekbox.json").exists());
    assert!(ws.config.join("sites").exists());
}

#[test]
fn mig01_mig03_full_migration_and_rollback_preserve_source_and_data() {
    let tmp = tempfile::tempdir().unwrap();
    let v1 = tmp.path().join("v1");
    let v2 = tmp.path().join("v2");
    let back = tmp.path().join("rollback_v1");

    fs::create_dir_all(v1.join("data/mariadb/data")).unwrap();
    fs::create_dir_all(v1.join("www/shop")).unwrap();
    fs::write(v1.join("www/shop/index.php"), "<?php echo 'ok';").unwrap();
    fs::write(v1.join("data/mariadb/.initialized"), "").unwrap();
    fs::write(v1.join("data/mariadb/data/ibdata1"), b"db").unwrap();
    fs::write(
        v1.join("data/settings.json"),
        serde_json::to_string_pretty(&json!({ "apachePort": 8080, "customKey": "keep" })).unwrap(),
    )
    .unwrap();
    fs::write(
        v1.join("data/sites.json"),
        serde_json::to_string_pretty(&json!({ "shop": { "php": "php83", "https": true } })).unwrap(),
    )
    .unwrap();
    fs::write(
        v1.join("data/activity.json"),
        r#"[{"id":"act1","at":"2026-01-01T00:00:00Z","category":"sys","action":"boot","target":"app","status":"ok","detail":""}]"#,
    )
    .unwrap();

    let report = run_v1_to_v2_migration(&v1, &v2).unwrap();
    assert!(report.ok);
    assert_eq!(report.sites_split, 1);
    assert!(v2.join("snekbox.json").exists());
    assert!(v2.join("config/sites/shop.json").exists());
    assert!(v2.join("data/mariadb/default/instance.json").exists());
    assert!(v1.join("data/sites.json").exists());

    let mut db = AppDatabase::open(&v2.join("data/app/snekbox.db")).unwrap();
    let second = db.import_v1_json_data(&v1.join("data")).unwrap();
    assert_eq!(second.activity_imported, 0);

    let rb = export_v2_rollback_to_v1(&v2, &back).unwrap();
    assert!(rb.settings_exported);
    assert_eq!(rb.sites_merged, 1);
    assert!(rb.sqlite_exported);
    assert!(back.join("data/sites.json").exists());
    assert!(back.join("data/activity.json").exists());
}

#[test]
fn mig02_blocks_missing_db_marker_and_non_empty_target() {
    let tmp = tempfile::tempdir().unwrap();
    let v1 = tmp.path().join("v1");
    let v2 = tmp.path().join("v2");
    fs::create_dir_all(v1.join("data/mysql/data")).unwrap();
    fs::write(v1.join("data/settings.json"), "{}").unwrap();
    fs::write(v1.join("data/mysql/data/ibdata1"), b"123").unwrap();
    let inv = inspect_v1_workspace(&v1).unwrap();
    assert_eq!(inv.blocked_count, 1);
    let plan = plan_v1_to_v2(&v1, &v2).unwrap();
    assert!(!plan.can_proceed);
    assert!(run_v1_to_v2_migration(&v1, &v2).is_err());
}

#[test]
fn job01_deduplicates_and_blocks_non_cancellable_job() {
    let tmp = tempfile::tempdir().unwrap();
    let jq = JobQueue::open(tmp.path().join("jobs.json"));
    let (ctx1, dedup1) = jq.begin(JobSpec {
        job_type: "backup".into(),
        project: "shop".into(),
        label: "Backup shop".into(),
        dedupe_key: "bk:shop".into(),
        cancellable: false,
    });
    assert!(!dedup1);
    let (ctx2, dedup2) = jq.begin(JobSpec {
        job_type: "backup".into(),
        project: "shop".into(),
        label: "Backup shop".into(),
        dedupe_key: "bk:shop".into(),
        cancellable: false,
    });
    assert!(dedup2);
    assert_eq!(ctx1.job_id, ctx2.job_id);
    assert!(jq.cancel(&ctx1.job_id).is_err());
    jq.finish_ok(&ctx1.job_id, "bk:shop");
}

#[test]
fn fs02_blocks_overlapping_roots_traversal_and_protects_outside_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    assert!(validate_non_overlapping_roots(&[
        ("data", root.join("data")),
        ("backups", root.join("data/backups")),
    ])
    .is_err());
    assert!(validate_non_overlapping_roots(&[
        ("tmp", root.join("same")),
        ("www", root.join("same")),
    ])
    .is_err());

    let trav = tmp.path().join("trav_ws");
    fs::create_dir_all(&trav).unwrap();
    fs::write(
        trav.join("snekbox.json"),
        serde_json::to_string_pretty(&json!({
            "layoutVersion": 2,
            "workspaceId": "ws-trav",
            "portable": true,
            "paths": {
                "core": "core",
                "bin": "bin",
                "config": "config",
                "data": "data",
                "www": "../outside",
                "backups": "backups",
                "storage": "storage",
                "user": "user"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(WorkspacePaths::open(trav, tmp.path().join("bundled")).is_err());

    let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("safe_ws"), tmp.path().join("b"))
        .unwrap();
    let protected = ws.www.join("protected.txt");
    fs::write(&protected, b"do-not-delete").unwrap();
    let plan_id = "crafted-plan";
    let crafted = json!({
        "planId": plan_id,
        "createdAt": "2026-01-01T00:00:00Z",
        "totalBytes": 13,
        "items": [{
            "id": "i1",
            "region": "tmp",
            "path": protected.display().to_string(),
            "bytes": 13,
            "ageHours": 99,
            "reason": "test"
        }]
    });
    fs::write(
        ws.tmp.join(format!("cleanup-plan-{}.json", plan_id)),
        serde_json::to_string(&crafted).unwrap(),
    )
    .unwrap();
    let res = cleanup_apply(&ws, plan_id).unwrap();
    assert_eq!(res.removed_count, 0);
    assert_eq!(res.skipped.len(), 1);
    assert_eq!(fs::read(&protected).unwrap(), b"do-not-delete");
}

#[test]
fn rel02_upgrade_core_preserves_seven_regions_and_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("portable");
    let bundled = tmp.path().join("bundled");
    let ws = WorkspacePaths::init_v2_workspace(root.clone(), bundled.clone()).unwrap();
    let marker_before: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("snekbox.json")).unwrap()).unwrap();

    fs::create_dir_all(ws.core.join("services")).unwrap();
    fs::write(ws.core.join("services/apache.json"), r#"{"id":"apache","ver":1}"#).unwrap();
    fs::create_dir_all(ws.bin.join("php")).unwrap();
    fs::write(ws.bin.join("php/keep.txt"), b"bin").unwrap();
    fs::write(ws.config.join("sites/shop.json"), b"{\"name\":\"shop\"}").unwrap();
    fs::create_dir_all(ws.data.join("mariadb/default")).unwrap();
    fs::write(ws.data.join("mariadb/default/ibdata1"), b"dbdata").unwrap();
    fs::create_dir_all(ws.www.join("shop")).unwrap();
    fs::write(ws.www.join("shop/index.php"), b"<?php echo 'shop';").unwrap();
    fs::write(ws.backups.join("projects/b1.zip"), b"zip").unwrap();
    fs::write(ws.storage.join("logs/services/apache.log"), b"log").unwrap();
    fs::write(ws.user.join("templates/custom.tpl"), b"tpl").unwrap();

    fs::remove_dir_all(&ws.core).unwrap();
    fs::create_dir_all(ws.core.join("services")).unwrap();
    fs::write(ws.core.join("services/apache.json"), r#"{"id":"apache","ver":2}"#).unwrap();

    let ws_after = WorkspacePaths::init_v2_workspace(root.clone(), bundled).unwrap();
    let marker_after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("snekbox.json")).unwrap()).unwrap();
    assert_eq!(marker_before["workspaceId"], marker_after["workspaceId"]);
    assert_eq!(fs::read(ws_after.bin.join("php/keep.txt")).unwrap(), b"bin");
    assert_eq!(fs::read(ws_after.config.join("sites/shop.json")).unwrap(), b"{\"name\":\"shop\"}");
    assert_eq!(fs::read(ws_after.data.join("mariadb/default/ibdata1")).unwrap(), b"dbdata");
    assert_eq!(fs::read(ws_after.www.join("shop/index.php")).unwrap(), b"<?php echo 'shop';");
    assert_eq!(fs::read(ws_after.backups.join("projects/b1.zip")).unwrap(), b"zip");
    assert_eq!(fs::read(ws_after.storage.join("logs/services/apache.log")).unwrap(), b"log");
    assert_eq!(fs::read(ws_after.user.join("templates/custom.tpl")).unwrap(), b"tpl");
}
