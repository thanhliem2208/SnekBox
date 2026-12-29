use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    target: DeployTarget,
    project_dir: PathBuf,
    #[serde(default)]
    backup_source: Option<String>,
    files: Vec<String>,
    #[serde(default)]
    planned_files: Vec<SessionFile>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionFile {
    rel_path: String,
    sha256: String,
    previous_sha: Option<String>,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize)]
struct JournalEntry {
    #[serde(flatten)]
    file: SessionFile,
    state: String,
}

fn valid_deploy_id(id: &str) -> bool {
    id.starts_with("dep_")
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn valid_relative_path(path: &str) -> bool {
    !path
        .chars()
        .any(|c| c.is_control() || matches!(c, ':' | '\\'))
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn load_session(id: &str, target: &DeployTarget, backups_dir: &Path) -> Result<(PathBuf, Session)> {
    if !valid_deploy_id(id) {
        return Err(SnekBoxError::Validation(
            "Mã phiên deploy không hợp lệ.".into(),
        ));
    }
    let dir = backups_dir.join(id);
    let path = dir.join("session.json");
    if !path.is_file() {
        return Err(SnekBoxError::Validation(
            "Phiên cũ chỉ có bản sao lưu cục bộ. Cần nhật ký xác minh để xử lý trên host.".into(),
        ));
    }
    let session: Session = serde_json::from_slice(&fs::read(&path)?)?;
    if &session.target != target || session.target.environment != "demo" {
        return Err(SnekBoxError::Conflict(
            "Hãy chọn đúng đích Demo đã lưu trong phiên này.".into(),
        ));
    }
    if !session.project_dir.is_absolute()
        || session
            .backup_source
            .as_deref()
            .is_some_and(|id| !valid_deploy_id(id))
        || session.files.iter().any(|path| !valid_relative_path(path))
        || (!session.planned_files.is_empty()
            && session
                .planned_files
                .iter()
                .map(|file| &file.rel_path)
                .ne(session.files.iter()))
    {
        return Err(SnekBoxError::Validation(
            "Dữ liệu của phiên deploy không hợp lệ.".into(),
        ));
    }
    Ok((dir, session))
}

fn read_journal(dir: &Path, index: usize, path: &str) -> Result<Option<(JournalEntry, Value)>> {
    let entry = match fs::read(dir.join("journal").join(format!("{index}.json"))) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let raw: Value = serde_json::from_slice(&entry)?;
    let journal: JournalEntry = serde_json::from_value(raw.clone())?;
    if journal.file.rel_path != path
        || !matches!(
            journal.state.as_str(),
            "prepared" | "committing" | "verified"
        )
    {
        return Err(SnekBoxError::Validation(
            "Nhật ký tệp deploy không hợp lệ.".into(),
        ));
    }
    Ok(Some((journal, raw)))
}

async fn verified_local_file(
    root: &Path,
    rel_path: &str,
    expected: &str,
) -> Option<LocalDeployFile> {
    let root = root.to_path_buf();
    let rel_path = rel_path.to_owned();
    let expected = expected.to_owned();
    tokio::task::spawn_blocking(move || {
        let canonical_root = root.canonicalize().ok()?;
        let path = canonical_root.join(&rel_path);
        let metadata = fs::symlink_metadata(&path).ok()?;
        if !metadata.is_file()
            || !path.canonicalize().ok()?.starts_with(&canonical_root)
            || sha256_file(&path).ok()? != expected
        {
            return None;
        }
        Some(LocalDeployFile {
            abs_path: path.to_string_lossy().into_owned(),
            rel_path,
            sha256: expected,
            size: metadata.len(),
        })
    })
    .await
    .ok()
    .flatten()
}

struct RemoteProbe<'a> {
    config: &'a Value,
    connection: Option<RemoteClient>,
    cancel: CancellationToken,
}

impl<'a> RemoteProbe<'a> {
    fn new(config: &'a Value) -> Self {
        Self {
            config,
            connection: None,
            cancel: CancellationToken::new(),
        }
    }

    async fn read(&mut self, path: &str) -> Result<Option<(String, u64)>> {
        if self.connection.is_none() {
            self.connection = Some(connect_ftp(self.config).await?.0);
        }
        let answer =
            download_remote_snapshot(self.connection.as_mut().unwrap(), path, &self.cancel).await;
        if answer.is_err() {
            self.connection = None;
        }
        Ok(answer?.map(|(_, hash, size)| (hash, size)))
    }

    async fn finish(mut self) {
        if let Some(mut connection) = self.connection.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), connection.quit()).await;
        }
    }
}

fn review_plan(
    id: &str,
    session: &Session,
    files: Vec<PlannedFile>,
    backup_source: Option<String>,
) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let preview_id = format!("prev_{}", Uuid::new_v4().simple());
    keep_plan(
        preview_id.clone(),
        DeployPlan {
            issued_at: Instant::now(),
            target: session.target.clone(),
            project_dir: session.project_dir.clone(),
            files,
            backup_source,
            parent_deploy_id: Some(id.to_string()),
        },
    );
    Some(preview_id)
}

pub async fn prepare_rollback(id: &str, ftp_config: &Value, backups_dir: &Path) -> Result<Value> {
    let target = DeployTarget::from_config(ftp_config)?;
    let (dir, session) = load_session(id, &target, backups_dir)?;
    let source = dir.join("original");
    let mut files = Vec::new();
    let mut candidates = Vec::new();
    let mut retained = Vec::new();
    let mut probe = RemoteProbe::new(ftp_config);
    for (index, path) in session.files.iter().enumerate() {
        let Some((journal, _)) = read_journal(&dir, index, path)? else {
            continue;
        };
        let reason = if journal.state != "verified" {
            "Cần đối chiếu kết quả deploy trước."
        } else if let Some(previous) = journal.file.previous_sha.as_deref() {
            match probe.read(&target.remote_path(path)).await {
                Ok(Some((hash, _))) if hash == journal.file.sha256 => {
                    if let Some(local) = verified_local_file(&source, path, previous).await {
                        candidates.push(json!({ "relPath": path, "size": local.size }));
                        files.push(PlannedFile {
                            local,
                            remote_sha: Some(hash),
                            status: DeployFileStatus::SafeUpdate,
                        });
                        continue;
                    }
                    "Bản sao cục bộ thiếu hoặc không khớp nội dung gốc."
                }
                Ok(_) => "Host đã thay đổi sau deploy.",
                Err(_) => "Không đọc được tệp trên host.",
            }
        } else {
            "Giữ tệp mới."
        };
        retained.push(json!({ "relPath": path, "reason": reason }));
    }
    probe.finish().await;
    Ok(json!({
        "deployId": id, "target": target, "projectDir": session.project_dir,
        "previewId": review_plan(id, &session, files, Some(id.to_string())),
        "filesToRestore": candidates, "retainedFiles": retained, "backupDir": dir
    }))
}

pub async fn reconcile_deploy(
    id: &str,
    ftp_config: &Value,
    backups_dir: &Path,
    baselines_dir: &Path,
) -> Result<Value> {
    let target = DeployTarget::from_config(ftp_config)?;
    let (dir, session) = load_session(id, &target, backups_dir)?;
    let source = session.backup_source.as_ref().map_or_else(
        || session.project_dir.clone(),
        |id| backups_dir.join(id).join("original"),
    );
    let mut entries = Vec::new();
    let mut retry = Vec::new();
    let mut retry_items = Vec::new();
    let mut confirmed = HashMap::new();
    let mut journal_updates = Vec::new();
    let mut unknown = 0;
    let mut unresolved = 0;
    let mut uploaded = 0;
    let mut probe = RemoteProbe::new(ftp_config);
    for (index, path) in session.files.iter().enumerate() {
        let journal = read_journal(&dir, index, path)?;
        let planned_file = session
            .planned_files
            .get(index)
            .or_else(|| journal.as_ref().map(|(entry, _)| &entry.file));
        let Some(file) = planned_file else {
            unknown += 1;
            entries.push(json!({ "relPath": path, "status": "unknown", "reason": "Phiên cũ chưa lưu hash dự kiến cho tệp này." }));
            continue;
        };
        let state = journal.as_ref().map(|(entry, _)| entry.state.as_str());
        let observed = probe.read(&target.remote_path(path)).await;
        let (status, reason) = match observed {
            Ok(Some((hash, size))) if hash == file.sha256 => {
                if state == Some("committing") {
                    confirmed.insert(
                        path.clone(),
                        BaselineEntry {
                            sha256: hash,
                            size,
                            deployed_at: Utc::now().to_rfc3339(),
                            deploy_id: id.to_string(),
                            transformed: false,
                            rolled_back: session.backup_source.is_some(),
                        },
                    );
                    if let Some((_, mut raw)) = journal {
                        raw["state"] = json!("verified");
                        journal_updates.push((index, raw));
                    }
                }
                uploaded += 1;
                ("applied", "Nội dung trên host khớp bản đã duyệt.")
            }
            Ok(current)
                if state != Some("verified")
                    && current.as_ref().map(|(hash, _)| hash) == file.previous_sha.as_ref() =>
            {
                unresolved += 1;
                if let Some(local) = verified_local_file(&source, path, &file.sha256).await {
                    if file.size != 0 && local.size != file.size {
                        entries.push(json!({ "relPath": path, "status": "local_changed", "reason": "Kích thước tệp nguồn đã thay đổi." }));
                        continue;
                    }
                    retry_items.push(json!({ "relPath": path, "size": local.size }));
                    retry.push(PlannedFile {
                        local,
                        remote_sha: file.previous_sha.clone(),
                        status: DeployFileStatus::SafeUpdate,
                    });
                    ("retry_available", "Host vẫn ở trạng thái trước phiên.")
                } else {
                    (
                        "local_changed",
                        "Tệp nguồn thiếu hoặc đã thay đổi. Cần xem trước lại.",
                    )
                }
            }
            Ok(_) => {
                unresolved += 1;
                ("host_changed", "Host có nội dung khác. Giữ tệp hiện tại.")
            }
            Err(_) => {
                unknown += 1;
                ("unknown", "Không đọc được tệp trên host.")
            }
        };
        entries.push(json!({ "relPath": path, "status": status, "reason": reason }));
    }
    probe.finish().await;
    update_baseline_entries(
        baselines_dir,
        &target.baseline_key(&session.project_dir),
        &confirmed,
    )?;
    for (index, entry) in journal_updates {
        write_json_atomic(
            &dir.join("journal").join(format!("{index}.json")),
            &entry,
            false,
        )?;
    }
    let status = if unknown > 0 {
        "needs_review"
    } else if unresolved == 0 {
        "success"
    } else if uploaded > 0 {
        "partial"
    } else {
        "failed"
    };
    let mut report = json!({
        "deployId": id, "target": target, "projectDir": session.project_dir,
        "status": status, "items": entries, "uploadedCount": uploaded, "retryFiles": retry_items,
        "checkedAt": Utc::now().to_rfc3339(),
    });
    write_json_atomic(&dir.join("reconciliation.json"), &report, false)?;
    report["previewId"] = json!(review_plan(
        id,
        &session,
        retry,
        session.backup_source.clone()
    ));
    Ok(report)
}
