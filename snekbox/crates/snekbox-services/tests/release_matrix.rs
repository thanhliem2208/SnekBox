use snekbox_config::Settings;
use snekbox_core::{sanitize_secret_text, ServiceManifest, SiteRecord};
use snekbox_services::{extract_zip_safe, hosts_status, render_vhost, update_hosts, ServiceManager};
use snekbox_storage::WorkspacePaths;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;

#[test]
fn web01_renders_dual_php_and_preserves_existing_hosts() {
    let s1 = SiteRecord {
        name: "legacy".into(),
        host: "legacy.test".into(),
        docroot: "D:/SnekBox/www/legacy".into(),
        php: "php82".into(),
        php_dir: "D:/SnekBox/bin/php/php82".into(),
        ..SiteRecord::default()
    };
    let s2 = SiteRecord {
        name: "modern".into(),
        host: "modern.test".into(),
        docroot: "D:/SnekBox/www/modern/public".into(),
        php: "php84".into(),
        php_dir: "D:/SnekBox/bin/php/php84".into(),
        ..SiteRecord::default()
    };
    let c1 = render_vhost(&s1, 80, Path::new("D:/SnekBox/bin"), "").unwrap();
    let c2 = render_vhost(&s2, 80, Path::new("D:/SnekBox/bin"), "").unwrap();
    assert!(c1.contains("php82/php-cgi.exe"));
    assert!(c2.contains("php84/php-cgi.exe"));

    let existing = "10.0.0.5 internal.corp\n";
    let updated = update_hosts(existing, &[s1.clone(), s2.clone()], "127.0.0.1").unwrap();
    assert!(updated.contains("10.0.0.5 internal.corp"));
    let st = hosts_status(&updated, &[s1, s2]);
    assert!(st.iter().all(|h| h.status == "ready"));
}

#[test]
fn sec01_redacts_urls_passwords_and_vip_keys() {
    let raw = "ftp://admin:pass123@host.test api_key=sk-abcdef PASS secret99 SNEKBOX-TEAM1-AABBCCDDEEFF";
    let clean = sanitize_secret_text(raw);
    assert!(!clean.contains("pass123"));
    assert!(!clean.contains("sk-abcdef"));
    assert!(!clean.contains("secret99"));
    assert!(!clean.contains("AABBCCDDEEFF"));
}

#[test]
fn fs02_blocks_zip_slip_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let zip_path = tmp.path().join("slip.zip");
    let dest = tmp.path().join("extract");
    fs::create_dir_all(&dest).unwrap();

    let file = fs::File::create(&zip_path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    writer.start_file("../escaped.txt", opts).unwrap();
    writer.write_all(b"evil").unwrap();
    writer.finish().unwrap();

    assert!(extract_zip_safe(&zip_path, &dest).is_err());
    assert!(!tmp.path().join("escaped.txt").exists());
}

#[test]
fn db01_blocks_init_over_unmarked_datadir_and_preserves_data() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = WorkspacePaths::init_v2_workspace(tmp.path().join("ws"), tmp.path().join("b"))
        .unwrap();
    let datadir = ws.db_data_dir("mariadb", "default");
    fs::create_dir_all(&datadir).unwrap();
    let ibdata = datadir.join("ibdata1");
    fs::write(&ibdata, b"important-db").unwrap();

    let manifest: ServiceManifest = serde_json::from_value(serde_json::json!({
        "id": "mariadb",
        "name": "MariaDB",
        "type": "service",
        "kind": "mysql-compatible",
        "exe": "bin/mariadb/bin/mysqld.exe",
        "args": [],
        "init": {
            "exe": "bin/mariadb/bin/mysql_install_db.exe",
            "args": []
        },
        "port": 3306
    }))
    .unwrap();
    let mut map = HashMap::new();
    map.insert("mariadb".to_string(), manifest);
    let mut mgr = ServiceManager::new(ws.clone(), map);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let res = rt.block_on(mgr.start("mariadb", &Settings::default()));
    assert!(res.is_err());
    assert_eq!(fs::read(&ibdata).unwrap(), b"important-db");
    assert!(!ws.db_instance_meta("mariadb", "default").exists());
}
