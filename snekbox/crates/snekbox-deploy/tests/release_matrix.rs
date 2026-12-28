use snekbox_deploy::{
    build_baseline_key, build_remote_check_db_php, classify_conflict, is_legacy_encrypted_secret,
    load_profiles, load_profiles_raw, resolve_import_method, sanitize_sql_for_remote_import,
    transform_env_content, upsert_profile, ConflictCase,
};
use serde_json::json;
use std::fs;

#[test]
fn dep01_conflict_matrix_env_transform_and_sql_sanitizer() {
    assert_eq!(classify_conflict(Some("a"), "b", Some("c")), ConflictCase::BothModifiedConflict);
    assert_ne!(
        build_baseline_key("D:/www/a", "h", 21, "/public_html", "demo"),
        build_baseline_key("D:/www/a", "h", 21, "/public_html", "prod")
    );
    let env = "ENVIRONMENT=dev\nDB_HOST=127.0.0.1\nDB_DATABASE=local\nAPP_URL=http://a.test\n";
    let transformed = transform_env_content(
        env,
        &json!({ "host": "db.host", "name": "prod_db", "user": "u", "password": "p" }),
        &json!({ "environment": "production", "demoUrl": "https://a.com" }),
    );
    assert!(transformed.contains("ENVIRONMENT=production"));
    assert!(transformed.contains("DB_DATABASE=prod_db"));
    assert!(transformed.contains("APP_URL=\"https://a.com\""));
    assert_eq!(resolve_import_method(&json!({ "host": "127.0.0.1" }), true), "php_bridge");
    assert_eq!(resolve_import_method(&json!({ "host": "db.remote.com" }), true), "direct_mysql");
    let bridge = build_remote_check_db_php("tok123", &json!({ "host": "localhost", "name": "db" }));
    assert!(bridge.contains("tok123"));
    let clean_sql = sanitize_sql_for_remote_import("CREATE DEFINER=`r`@`l` VIEW v AS SELECT 1;");
    assert!(!clean_sql.contains("DEFINER="));
}

#[test]
fn dep02_legacy_enc_password_requires_reentry_and_never_leaks() {
    assert!(is_legacy_encrypted_secret("enc:YWJj"));
    assert!(!is_legacy_encrypted_secret("plain"));

    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("deploy-profiles.json");
    fs::write(
        &file,
        serde_json::to_string_pretty(&json!([{
            "id": "p1",
            "name": "Demo",
            "protocol": "ftp",
            "host": "demo.test",
            "port": 21,
            "user": "u",
            "password": "enc:c2VjcmV0",
            "remotePath": "/public_html",
            "remoteDbPass": "enc:ZGJwYXNz"
        }]))
        .unwrap(),
    )
    .unwrap();

    let safe = load_profiles(&file);
    assert_eq!(safe.len(), 1);
    assert_eq!(safe[0].password, "");
    assert_eq!(safe[0].remote_db_pass, "");
    assert!(safe[0].requires_password_reentry);
    assert!(safe[0].requires_db_password_reentry);

    let _ = upsert_profile(
        &file,
        &json!({
            "id": "p1",
            "name": "Demo v2",
            "protocol": "ftp",
            "host": "demo.test",
            "port": 21,
            "user": "u",
            "password": "",
            "remotePath": "/public_html",
            "remoteDbPass": ""
        }),
    )
    .unwrap();
    let raw = load_profiles_raw(&file);
    assert_eq!(raw[0].password, "enc:c2VjcmV0");
    assert_eq!(raw[0].remote_db_pass, "enc:ZGJwYXNz");

    let env = transform_env_content(
        "DB_DATABASE=old\nDB_PASSWORD=keep\n",
        &json!({ "name": "new_db", "password": "enc:ZGJwYXNz" }),
        &json!({}),
    );
    assert!(env.contains("DB_DATABASE=new_db"));
    assert!(env.contains("DB_PASSWORD=keep"));
    assert!(!env.contains("enc:ZGJwYXNz"));
}
