use crate::atomic::write_json_atomic;
use chrono::Utc;
use mystack_core::{sanitize_secret_text, JobProgress, JobRecord, MyStackError, Result};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct JobSpec {
    pub job_type: String,
    pub project: String,
    pub label: String,
    pub dedupe_key: String,
    pub cancellable: bool,
}

#[derive(Clone)]
pub struct JobContext {
    pub job_id: String,
    pub token: CancellationToken,
    queue: Arc<JobQueueInner>,
}

impl JobContext {
    pub fn set_progress(&self, percent: u32, stage: &str, message: &str) {
        self.queue.update_progress(&self.job_id, percent, stage, message);
    }

    pub fn log(&self, line: &str) {
        self.queue.append_log(&self.job_id, line);
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }
}

struct JobQueueInner {
    file: PathBuf,
    jobs: Mutex<Vec<JobRecord>>,
    tokens: Mutex<HashMap<String, CancellationToken>>,
    dedupe: Mutex<HashMap<String, String>>,
    on_update: Mutex<Option<Arc<dyn Fn(Vec<JobRecord>) + Send + Sync>>>,
}

impl JobQueueInner {
    fn persist_and_notify(&self) {
        let snapshot = {
            let guard = self.jobs.lock().unwrap();
            let _ = write_json_atomic(&self.file, &*guard, false);
            guard.iter().take(50).cloned().collect::<Vec<_>>()
        };
        let cb = self.on_update.lock().unwrap().clone();
        if let Some(callback) = cb {
            callback(snapshot);
        }
    }

    fn update_progress(&self, id: &str, percent: u32, stage: &str, message: &str) {
        {
            let mut guard = self.jobs.lock().unwrap();
            if let Some(job) = guard.iter_mut().find(|j| j.id == id) {
                job.progress = JobProgress {
                    percent: percent.min(100),
                    stage: stage.to_string(),
                    message: sanitize_secret_text(message),
                };
            }
        }
        self.persist_and_notify();
    }

    fn append_log(&self, id: &str, line: &str) {
        let stamp = Utc::now().format("%H:%M:%S");
        let cleaned = format!("[{}] {}", stamp, sanitize_secret_text(line));
        let mut guard = self.jobs.lock().unwrap();
        if let Some(job) = guard.iter_mut().find(|j| j.id == id) {
            job.logs.push(cleaned);
            if job.logs.len() > 300 {
                let drop_count = job.logs.len() - 300;
                job.logs.drain(0..drop_count);
            }
        }
    }
}

#[derive(Clone)]
pub struct JobQueue {
    inner: Arc<JobQueueInner>,
}

impl JobQueue {
    pub fn open(file: PathBuf) -> Self {
        let initial = mark_interrupted_on_startup(&file).unwrap_or_default();
        Self {
            inner: Arc::new(JobQueueInner {
                file,
                jobs: Mutex::new(initial),
                tokens: Mutex::new(HashMap::new()),
                dedupe: Mutex::new(HashMap::new()),
                on_update: Mutex::new(None),
            }),
        }
    }

    pub fn set_update_callback<F>(&self, cb: F)
    where
        F: Fn(Vec<JobRecord>) + Send + Sync + 'static,
    {
        *self.inner.on_update.lock().unwrap() = Some(Arc::new(cb));
    }

    pub fn begin(&self, spec: JobSpec) -> (JobContext, bool) {
        if !spec.dedupe_key.is_empty() {
            let dedupe = self.inner.dedupe.lock().unwrap();
            if let Some(existing_id) = dedupe.get(&spec.dedupe_key) {
                let tokens = self.inner.tokens.lock().unwrap();
                if let Some(tok) = tokens.get(existing_id) {
                    return (
                        JobContext {
                            job_id: existing_id.clone(),
                            token: tok.clone(),
                            queue: self.inner.clone(),
                        },
                        true,
                    );
                }
            }
        }

        let job_id = format!(
            "job_{}_{}",
            Utc::now().timestamp_millis(),
            &Uuid::new_v4().simple().to_string()[..6]
        );
        let token = CancellationToken::new();
        let now_iso = Utc::now().to_rfc3339();
        let record = JobRecord {
            id: job_id.clone(),
            job_type: spec.job_type,
            label: sanitize_secret_text(&spec.label),
            project: spec.project,
            status: "running".to_string(),
            cancellable: spec.cancellable,
            requires_confirm_to_retry: false,
            progress: JobProgress::default(),
            created_at: Some(now_iso.clone()),
            dedupe_key: spec.dedupe_key.clone(),
            result_summary: None,
            started_at: Some(now_iso),
            finished_at: None,
            error: None,
            logs: Vec::new(),
        };

        {
            let mut jobs = self.inner.jobs.lock().unwrap();
            jobs.insert(0, record);
            jobs.truncate(150);
        }
        self.inner
            .tokens
            .lock()
            .unwrap()
            .insert(job_id.clone(), token.clone());
        if !spec.dedupe_key.is_empty() {
            self.inner
                .dedupe
                .lock()
                .unwrap()
                .insert(spec.dedupe_key, job_id.clone());
        }
        self.inner.persist_and_notify();

        (
            JobContext {
                job_id,
                token,
                queue: self.inner.clone(),
            },
            false,
        )
    }

    pub fn finish_ok(&self, job_id: &str, dedupe_key: &str) {
        self.cleanup_token(job_id, dedupe_key);
        {
            let mut jobs = self.inner.jobs.lock().unwrap();
            if let Some(job) = jobs.iter_mut().find(|j| j.id == job_id) {
                job.status = "completed".to_string();
                job.progress.percent = 100;
                job.finished_at = Some(Utc::now().to_rfc3339());
            }
        }
        self.inner.persist_and_notify();
    }

    pub fn finish_err(&self, job_id: &str, dedupe_key: &str, error: &str, cancelled: bool) {
        self.cleanup_token(job_id, dedupe_key);
        let safe_err = sanitize_secret_text(error);
        {
            let mut jobs = self.inner.jobs.lock().unwrap();
            if let Some(job) = jobs.iter_mut().find(|j| j.id == job_id) {
                job.status = if cancelled { "cancelled" } else { "failed" }.to_string();
                job.finished_at = Some(Utc::now().to_rfc3339());
                job.error = Some(safe_err.clone());
                job.requires_confirm_to_retry = job.job_type == "deploy" && !cancelled;
                job.logs.push(safe_err);
            }
        }
        self.inner.persist_and_notify();
    }

    fn cleanup_token(&self, job_id: &str, dedupe_key: &str) {
        self.inner.tokens.lock().unwrap().remove(job_id);
        if !dedupe_key.is_empty() {
            let mut dedupe = self.inner.dedupe.lock().unwrap();
            if dedupe.get(dedupe_key).map(|s| s.as_str()) == Some(job_id) {
                dedupe.remove(dedupe_key);
            }
        }
    }

    pub fn has_running(&self) -> bool {
        self.inner
            .jobs
            .lock()
            .unwrap()
            .iter()
            .any(|j| j.status == "running" || j.status == "queued")
    }

    pub fn list(&self, limit: usize) -> Vec<JobRecord> {
        self.inner
            .jobs
            .lock()
            .unwrap()
            .iter()
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn get_logs(&self, id: &str) -> Vec<String> {
        self.inner
            .jobs
            .lock()
            .unwrap()
            .iter()
            .find(|j| j.id == id)
            .map(|j| j.logs.clone())
            .unwrap_or_default()
    }

    pub fn cancel(&self, id: &str) -> Result<bool> {
        let cancellable = {
            let jobs = self.inner.jobs.lock().unwrap();
            let Some(job) = jobs.iter().find(|j| j.id == id) else {
                return Err(MyStackError::NotFound("Không tìm thấy tác vụ.".into()));
            };
            if job.status != "running" && job.status != "queued" {
                return Ok(false);
            }
            job.cancellable
        };
        if !cancellable {
            return Err(MyStackError::Conflict(
                "Tác vụ này không thể hủy khi đang ghi dữ liệu.".into(),
            ));
        }
        if let Some(tok) = self.inner.tokens.lock().unwrap().get(id).cloned() {
            tok.cancel();
            return Ok(true);
        }
        Ok(false)
    }

    pub fn clear_finished(&self) -> Result<Vec<JobRecord>> {
        let snapshot = {
            let mut jobs = self.inner.jobs.lock().unwrap();
            jobs.retain(|j| j.status == "running" || j.status == "queued");
            let _ = write_json_atomic(&self.inner.file, &*jobs, false);
            jobs.clone()
        };
        self.inner.persist_and_notify();
        Ok(snapshot)
    }
}

pub fn list_jobs(file: &Path, limit: usize) -> Vec<JobRecord> {
    if !file.exists() {
        return Vec::new();
    }
    let items: Vec<JobRecord> = fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    items.into_iter().take(limit).collect()
}

pub fn get_job_logs(file: &Path, id: &str) -> Vec<String> {
    list_jobs(file, 200)
        .into_iter()
        .find(|j| j.id == id)
        .map(|j| j.logs)
        .unwrap_or_default()
}

pub fn mark_interrupted_on_startup(file: &Path) -> Result<Vec<JobRecord>> {
    if !file.exists() {
        return Ok(Vec::new());
    }
    let mut items: Vec<JobRecord> = fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut changed = false;
    for job in &mut items {
        if job.status == "running" || job.status == "queued" {
            job.status = "interrupted".to_string();
            job.requires_confirm_to_retry = true;
            job.error = Some("Ứng dụng đã đóng khi tác vụ chưa hoàn tất.".into());
            changed = true;
        }
    }
    if changed {
        write_json_atomic(file, &items, false)?;
    }
    Ok(items)
}

pub fn clear_finished_jobs(file: &Path) -> Result<Vec<JobRecord>> {
    let remaining: Vec<JobRecord> = list_jobs(file, 200)
        .into_iter()
        .filter(|j| j.status == "running" || j.status == "queued")
        .collect();
    write_json_atomic(file, &remaining, false)?;
    Ok(remaining)
}
