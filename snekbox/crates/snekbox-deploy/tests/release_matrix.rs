use serde_json::json;
use snekbox_deploy::{
    build_baseline_key, build_remote_check_db_php, classify_conflict, is_legacy_encrypted_secret,
    load_profiles, load_profiles_raw, resolve_import_method, sanitize_sql_for_remote_import,
    transform_env_content, upsert_profile, ConflictCase,
};
use std::fs;

#[test]
fn dep01_conflict_matrix_env_transform_and_sql_sanitizer() {
    assert_eq!(
        classify_conflict(Some("a"), "b", Some("c")),
        ConflictCase::BothModifiedConflict
    );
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
    assert_eq!(
        resolve_import_method(&json!({ "host": "127.0.0.1" }), true),
        "php_bridge"
    );
    assert_eq!(
        resolve_import_method(&json!({ "host": "db.remote.com" }), true),
        "direct_mysql"
    );
    let bridge = build_remote_check_db_php("tok123", &json!({ "host": "localhost", "name": "db" }));
    assert!(bridge.contains("tok123"));
    let clean_sql = sanitize_sql_for_remote_import("CREATE DEFINER=`r`@`l` VIEW v AS SELECT 1;");
    assert!(!clean_sql.contains("DEFINER="));
}

#[cfg(windows)]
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
    snekbox_deploy::remove_profile(&file, "p1").unwrap();
    assert!(raw[0].password.is_empty());
    assert!(raw[0].remote_db_pass.is_empty());
    assert!(raw[0].requires_password_reentry);
    assert!(raw[0].requires_db_password_reentry);

    let env = transform_env_content(
        "DB_DATABASE=old\nDB_PASSWORD=keep\n",
        &json!({ "name": "new_db", "password": "enc:ZGJwYXNz" }),
        &json!({}),
    );
    assert!(env.contains("DB_DATABASE=new_db"));
    assert!(env.contains("DB_PASSWORD=keep"));
    assert!(!env.contains("enc:ZGJwYXNz"));
}

type RemoteFiles = std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>>;

async fn serve_ftp(stream: tokio::net::TcpStream, files: RemoteFiles) -> std::io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    stream.set_nodelay(true)?;
    let mut reader = BufReader::new(stream);
    reader.get_mut().write_all(b"220 Test FTP\r\n").await?;
    let mut listener: Option<TcpListener> = None;
    let mut rename_from = String::new();
    let mut line = String::new();
    while reader.read_line(&mut line).await? != 0 {
        let (command, path) = line
            .trim_end()
            .split_once(' ')
            .unwrap_or((line.trim_end(), ""));
        let reply = match command {
            "USER" => "331 Password required".into(),
            "PASS" => "230 Logged in".into(),
            "TYPE" => "200 Binary".into(),
            "MKD" => "257 Created".into(),
            "PASV" => {
                let passive = TcpListener::bind("127.0.0.1:0").await?;
                let port = passive.local_addr()?.port();
                listener = Some(passive);
                format!("227 Passive mode (127,0,0,1,{},{})", port / 256, port % 256)
            }
            "RETR" => {
                let (mut data, _) = listener.take().unwrap().accept().await?;
                let bytes = files.lock().unwrap().get(path).cloned();
                if path.ends_with("unreadable.php") {
                    "550 Permission denied".into()
                } else if let Some(bytes) = bytes {
                    reader.get_mut().write_all(b"150 Opening data\r\n").await?;
                    data.write_all(&bytes).await?;
                    drop(data);
                    "226 Done".into()
                } else {
                    "550 No such file or directory".into()
                }
            }
            "STOR" => {
                let (mut data, _) = listener.take().unwrap().accept().await?;
                reader.get_mut().write_all(b"150 Opening data\r\n").await?;
                let mut bytes = Vec::new();
                data.read_to_end(&mut bytes).await?;
                files.lock().unwrap().insert(path.to_string(), bytes);
                "226 Done".into()
            }
            "RNFR" => {
                rename_from = path.to_string();
                "350 Rename pending".into()
            }
            "RNTO" => {
                let mut files = files.lock().unwrap();
                let bytes = files.remove(&rename_from).unwrap();
                files.insert(path.to_string(), bytes);
                if path.ends_with("lost-reply.php") {
                    return Ok(());
                }
                "250 Renamed".into()
            }
            "DELE" => {
                files.lock().unwrap().remove(path);
                "250 Removed".into()
            }
            "QUIT" => return Ok(()),
            _ => "500 Unsupported".into(),
        };
        reader
            .get_mut()
            .write_all(format!("{reply}\r\n").as_bytes())
            .await?;
        line.clear();
    }
    Ok(())
}

#[tokio::test]
async fn deploy_uses_reviewed_files_and_reports_ambiguous_commit() {
    use snekbox_deploy::{
        deploy_project, inspect_remote_changes, prepare_rollback, reconcile_deploy,
    };
    use tokio::net::TcpListener;
    use tokio_util::sync::CancellationToken;

    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = json!({
        "protocol": "ftp", "host": "127.0.0.1", "port": server.local_addr().unwrap().port(),
        "user": "test", "password": "test", "remotePath": "/demo", "environment": "demo"
    });
    let remote = RemoteFiles::default();
    remote
        .lock()
        .unwrap()
        .insert("/demo/overwrite.php".into(), b"original".to_vec());
    let server_files = remote.clone();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = server.accept().await {
            tokio::spawn(serve_ftp(stream, server_files.clone()));
        }
    });

    let workspace = tempfile::tempdir().unwrap();
    let project = workspace.path().join("project");
    let backups = workspace.path().join("backups");
    let baselines = workspace.path().join("baselines");
    fs::create_dir(&project).unwrap();
    let options = json!({ "quickMode": "full" });
    for path in [
        "skip.php",
        "changed.php",
        "overwrite.php",
        "unreadable.php",
        ".env",
    ] {
        fs::write(project.join(path), b"approved").unwrap();
    }
    fs::write(project.join("drift.php"), b"local candidate").unwrap();
    remote
        .lock()
        .unwrap()
        .insert("/demo/drift.php".into(), b"reviewed remote".to_vec());
    fs::create_dir(project.join("filler")).unwrap();
    for i in 0..201 {
        let path = format!("filler/{i:03}.php");
        fs::write(project.join(&path), b"unchanged").unwrap();
        remote
            .lock()
            .unwrap()
            .insert(format!("/demo/{path}"), b"unchanged".to_vec());
    }
    let preview = inspect_remote_changes(&project, &config, &options, "", &baselines)
        .await
        .unwrap();
    assert_eq!(preview["target"]["host"], "127.0.0.1");
    assert_eq!(
        preview["summary"],
        json!({"upload": 2, "requiresDecision": 2, "sameAsRemote": 201, "blocked": 1})
    );
    remote.lock().unwrap().insert(
        "/demo/drift.php".into(),
        b"remote changed after review".to_vec(),
    );
    fs::write(project.join("changed.php"), b"changed after review").unwrap();
    fs::write(project.join("unreviewed.php"), b"new after review").unwrap();
    let decisions = json!({
        "previewId": preview["previewId"], "overwriteFiles": ["overwrite.php", "drift.php"], "skipFiles": ["skip.php"]
    });
    let cancel = CancellationToken::new();
    let report = deploy_project(
        &project,
        &config,
        decisions.clone(),
        &backups,
        &baselines,
        &cancel,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(report["status"], "partial");
    assert_eq!(report["uploadedList"], json!(["overwrite.php"]));
    assert_eq!(
        remote.lock().unwrap()["/demo/drift.php"].as_slice(),
        b"remote changed after review"
    );
    assert!(report["failedFiles"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["relPath"] == "drift.php" && file["stage"] == "backup"));
    assert_eq!(remote.lock().unwrap().len(), 203);
    assert_eq!(
        remote.lock().unwrap()["/demo/overwrite.php"].as_slice(),
        b"approved"
    );
    assert_eq!(
        fs::read(
            backups
                .join(report["deployId"].as_str().unwrap())
                .join("original/overwrite.php")
        )
        .unwrap(),
        b"original"
    );
    assert!(deploy_project(
        &project,
        &config,
        decisions,
        &backups,
        &baselines,
        &cancel,
        |_| {}
    )
    .await
    .is_err());

    let original_deploy_id = report["deployId"].as_str().unwrap().to_string();
    fs::write(project.join("lost-reply.php"), b"committed").unwrap();
    fs::write(project.join("z-pending.php"), b"pending").unwrap();
    let options = json!({ "quickMode": "full", "excludePatterns": ["skip.php", "changed.php", "unreviewed.php", "unreadable.php", "filler/", "drift.php"] });
    let preview = inspect_remote_changes(&project, &config, &options, "", &baselines)
        .await
        .unwrap();
    let decisions =
        json!({ "previewId": preview["previewId"], "overwriteFiles": [], "skipFiles": [] });
    let report = deploy_project(
        &project,
        &config,
        decisions,
        &backups,
        &baselines,
        &cancel,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(report["status"], "needs_review");
    assert_eq!(
        remote.lock().unwrap()["/demo/lost-reply.php"].as_slice(),
        b"committed"
    );
    let history = snekbox_deploy::load_deploy_history_with_pending(
        &workspace.path().join("history.json"),
        &backups,
        false,
    );
    assert_eq!(history.len(), 2);
    assert!(history
        .iter()
        .any(|row| row["deployId"] == report["deployId"] && row["status"] == "needs_review"));

    let interrupted_id = report["deployId"].as_str().unwrap();
    let reconciliation = reconcile_deploy(interrupted_id, &config, &backups, &baselines)
        .await
        .unwrap();
    assert_eq!(
        reconciliation["retryFiles"],
        json!([{"relPath": "z-pending.php", "size": 7}])
    );
    assert!(reconciliation["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["relPath"] == "lost-reply.php" && item["status"] == "applied"));
    let decisions =
        json!({"previewId": reconciliation["previewId"], "overwriteFiles": [], "skipFiles": []});
    let retried = deploy_project(
        &project,
        &config,
        decisions,
        &backups,
        &baselines,
        &cancel,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(retried["uploadedList"], json!(["z-pending.php"]));
    assert_eq!(retried["parentDeployId"], interrupted_id);
    let review_no_backup =
        prepare_rollback(retried["deployId"].as_str().unwrap(), &config, &backups)
            .await
            .unwrap();
    assert!(review_no_backup["previewId"].is_null());
    assert_eq!(
        review_no_backup["retainedFiles"][0]["relPath"],
        "z-pending.php"
    );

    let mut wrong_target = config.clone();
    wrong_target["remotePath"] = json!("/wrong");
    assert!(
        prepare_rollback(&original_deploy_id, &wrong_target, &backups)
            .await
            .is_err()
    );
    let original = backups
        .join(&original_deploy_id)
        .join("original/overwrite.php");
    fs::write(&original, b"corrupt").unwrap();
    let damaged = prepare_rollback(&original_deploy_id, &config, &backups)
        .await
        .unwrap();
    assert!(damaged["previewId"].is_null());
    fs::write(&original, b"original").unwrap();
    let ready = prepare_rollback(&original_deploy_id, &config, &backups)
        .await
        .unwrap();
    assert_eq!(
        ready["filesToRestore"],
        json!([{"relPath": "overwrite.php", "size": 8}])
    );

    remote
        .lock()
        .unwrap()
        .insert("/demo/overwrite.php".into(), b"host drift".to_vec());
    let decisions = json!({"previewId": ready["previewId"], "overwriteFiles": [], "skipFiles": []});
    let withheld = deploy_project(
        &project,
        &config,
        decisions,
        &backups,
        &baselines,
        &cancel,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(withheld["status"], "failed");
    assert_eq!(
        remote.lock().unwrap()["/demo/overwrite.php"].as_slice(),
        b"host drift"
    );
    assert!(prepare_rollback(&original_deploy_id, &config, &backups)
        .await
        .unwrap()["previewId"]
        .is_null());

    remote
        .lock()
        .unwrap()
        .insert("/demo/overwrite.php".into(), b"approved".to_vec());
    let ready = prepare_rollback(&original_deploy_id, &config, &backups)
        .await
        .unwrap();
    let decisions = json!({"previewId": ready["previewId"], "overwriteFiles": [], "skipFiles": []});
    let rollback = deploy_project(
        &project,
        &config,
        decisions,
        &backups,
        &baselines,
        &cancel,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(rollback["status"], "success");
    assert_eq!(rollback["operation"], "rollback");
    assert_eq!(rollback["restoredCount"], 1);
    assert_eq!(
        remote.lock().unwrap()["/demo/overwrite.php"].as_slice(),
        b"original"
    );
    assert_eq!(
        remote.lock().unwrap()["/demo/z-pending.php"].as_slice(),
        b"pending"
    );
    assert!(prepare_rollback(&original_deploy_id, &config, &backups)
        .await
        .unwrap()["previewId"]
        .is_null());
    server.abort();
}
