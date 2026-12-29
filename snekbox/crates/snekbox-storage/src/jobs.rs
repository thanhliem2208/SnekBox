use crate::atomic::write_json_atomic;
use crate::performance::{record, JobCpuSample};
use chrono::Utc;
use snekbox_core::{sanitize_secret_text, JobProgress, JobRecord, JobSummary, SnekBoxError, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const HISTORY_LIMIT: usize = 150;
const SUMMARY_LIMIT: usize = 50;
const PROGRESS_EVENT_INTERVAL: Duration = Duration::from_millis(250);
const PROGRESS_SAVE_INTERVAL: Duration = Duration::from_secs(2);
const LOG_LINES_LIMIT: usize = 300;
const LOG_BYTES_LIMIT: usize = 64 * 1024;

fn is_active(job: &JobRecord) -> bool {
    matches!(job.status.as_str(), "running" | "queued")
}

fn limit_message(mut message: String, bytes: usize) -> String {
    if message.len() > bytes {
        let mut boundary = bytes;
        while !message.is_char_boundary(boundary) {
            boundary -= 1;
        }
        message.truncate(boundary);
    }
    message
}

fn push_log(job: &mut JobRecord, line: String) {
    job.logs.push(limit_message(line, 4096));
    let mut bytes = 0;
    let keep = job.logs.iter().rev().take(LOG_LINES_LIMIT).take_while(|line| {
        bytes += line.len();
        bytes <= LOG_BYTES_LIMIT
    }).count();
    job.logs.drain(..job.logs.len() - keep);
}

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

#[derive(Default)]
struct JobQueueState {
    jobs: Vec<JobRecord>,
    tokens: HashMap<String, CancellationToken>,
    dedupe: HashMap<String, String>,
    last_save: Option<Instant>,
    last_event: Option<Instant>,
    progress_dirty: bool,
    event_scheduled: bool,
}

impl JobQueueState {
    fn trim_history(&mut self) {
        let active = self.jobs.iter().filter(|job| is_active(job)).count();
        let mut remaining = HISTORY_LIMIT.saturating_sub(active);
        self.jobs.retain(|job| {
            if is_active(job) {
                return true;
            }
            if remaining == 0 {
                return false;
            }
            remaining -= 1;
            true
        });
    }

    fn summaries(&self, limit: usize) -> Vec<JobSummary> {
        self.jobs.iter().filter(|job| is_active(job))
            .chain(self.jobs.iter().filter(|job| !is_active(job)))
            .take(limit).map(JobSummary::from).collect()
    }
}

type JobUpdateCallback = Arc<dyn Fn(Vec<JobSummary>) + Send + Sync>;

struct JobQueueInner {
    file: PathBuf,
    state: Mutex<JobQueueState>,
    event_lock: Mutex<()>,
    on_update: Mutex<Option<JobUpdateCallback>>,
}

impl JobQueueInner {
    fn persist(&self, state: &mut JobQueueState) -> Result<()> {
        state.last_save = Some(Instant::now());
        write_json_atomic(&self.file, &state.jobs, false)?;
        record(|metrics| metrics.job_writes += 1);
        Ok(())
    }

    fn notify(self: &Arc<Self>, force: bool, from_timer: bool) {
        let _cpu = JobCpuSample::start();
        let Some(callback) = self.on_update.lock().unwrap().clone() else { return };
        let _event = self.event_lock.lock().unwrap();
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            if from_timer {
                state.event_scheduled = false;
            }
            if !force {
                if !state.progress_dirty {
                    return;
                }
                let delay = state.last_event.map_or(Duration::ZERO, |at| {
                    PROGRESS_EVENT_INTERVAL.saturating_sub(at.elapsed())
                });
                if !delay.is_zero() {
                    if !state.event_scheduled {
                        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                            state.event_scheduled = true;
                            let queue = Arc::downgrade(self);
                            runtime.spawn(async move {
                                tokio::time::sleep(delay).await;
                                if let Some(queue) = queue.upgrade() {
                                    queue.notify(false, true);
                                }
                            });
                        }
                    }
                    return;
                }
            }
            state.progress_dirty = false;
            state.last_event = Some(Instant::now());
            state.summaries(SUMMARY_LIMIT)
        };
        callback(snapshot);
        record(|metrics| metrics.job_events += 1);
    }

    fn update_progress(self: &Arc<Self>, id: &str, percent: u32, stage: &str, message: &str) {
        {
            let _cpu = JobCpuSample::start();
            record(|metrics| metrics.job_progress_calls += 1);
            let mut state = self.state.lock().unwrap();
            let Some(job) = state.jobs.iter_mut().find(|job| job.id == id && is_active(job)) else {
                return;
            };
            let percent = percent.min(100);
            let message = limit_message(sanitize_secret_text(message), 4096);
            if job.progress.percent == percent && job.progress.stage == stage && job.progress.message == message {
                return;
            }
            job.progress = JobProgress { percent, stage: stage.to_owned(), message };
            state.progress_dirty = true;
            if state.last_save.is_none_or(|at| at.elapsed() >= PROGRESS_SAVE_INTERVAL) {
                let _ = self.persist(&mut state);
            }
        }
        self.notify(false, false);
    }

    fn append_log(&self, id: &str, line: &str) {
        let _cpu = JobCpuSample::start();
        let stamp = Utc::now().format("%H:%M:%S");
        let cleaned = format!("[{}] {}", stamp, sanitize_secret_text(line));
        let mut state = self.state.lock().unwrap();
        if let Some(job) = state.jobs.iter_mut().find(|job| job.id == id && is_active(job)) {
            push_log(job, cleaned);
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
                state: Mutex::new(JobQueueState { jobs: initial, ..JobQueueState::default() }),
                event_lock: Mutex::new(()),
                on_update: Mutex::new(None),
            }),
        }
    }

    pub fn set_update_callback<F>(&self, cb: F)
    where
        F: Fn(Vec<JobSummary>) + Send + Sync + 'static,
    {
        *self.inner.on_update.lock().unwrap() = Some(Arc::new(cb));
    }

    pub fn begin(&self, spec: JobSpec) -> (JobContext, bool) {
        let cpu = JobCpuSample::start();
        let mut state = self.inner.state.lock().unwrap();
        if !spec.dedupe_key.is_empty() {
            if let Some(existing_id) = state.dedupe.get(&spec.dedupe_key) {
                if let Some(tok) = state.tokens.get(existing_id) {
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
            cancel_requested_at: None,
            error: None,
            logs: Vec::new(),
        };

        state.jobs.insert(0, record);
        state.trim_history();
        state.tokens.insert(job_id.clone(), token.clone());
        if !spec.dedupe_key.is_empty() {
            state.dedupe.insert(spec.dedupe_key, job_id.clone());
        }
        let _ = self.inner.persist(&mut state);
        drop(state);
        drop(cpu);
        self.inner.notify(true, false);

        (
            JobContext {
                job_id,
                token,
                queue: self.inner.clone(),
            },
            false,
        )
    }

    pub fn finish_ok(&self, job_id: &str, _dedupe_key: &str) {
        self.finish(job_id, |job| {
            job.status = "completed".into();
            job.progress.percent = 100;
        });
    }

    pub fn finish_err(&self, job_id: &str, _dedupe_key: &str, error: &str, cancelled: bool) {
        self.finish(job_id, |job| {
            let safe_err = limit_message(sanitize_secret_text(error), 4096);
            job.status = if cancelled { "cancelled" } else { "failed" }.into();
            job.error = Some(safe_err.clone());
            job.requires_confirm_to_retry = job.job_type == "deploy" && !cancelled;
            push_log(job, safe_err);
        });
    }

    fn finish(&self, job_id: &str, update: impl FnOnce(&mut JobRecord)) {
        let cpu = JobCpuSample::start();
        let mut state = self.inner.state.lock().unwrap();
        let Some(job) = state.jobs.iter_mut().find(|job| job.id == job_id && is_active(job)) else {
            return;
        };
        update(job);
        job.finished_at = Some(Utc::now().to_rfc3339());
        let dedupe_key = job.dedupe_key.clone();
        state.tokens.remove(job_id);
        if state.dedupe.get(&dedupe_key).map(String::as_str) == Some(job_id) {
            state.dedupe.remove(&dedupe_key);
        }
        state.trim_history();
        let _ = self.inner.persist(&mut state);
        drop(state);
        drop(cpu);
        self.inner.notify(true, false);
    }

    pub fn has_running(&self) -> bool {
        self.inner.state.lock().unwrap().jobs.iter().any(is_active)
    }

    pub fn list(&self, limit: usize) -> Vec<JobRecord> {
        self.inner
            .state
            .lock()
            .unwrap()
            .jobs
            .iter()
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn summaries(&self, limit: usize) -> Vec<JobSummary> {
        self.inner.state.lock().unwrap().summaries(limit)
    }

    pub fn get_logs(&self, id: &str) -> Vec<String> {
        self.inner
            .state
            .lock()
            .unwrap()
            .jobs
            .iter()
            .find(|j| j.id == id)
            .map(|j| j.logs.clone())
            .unwrap_or_default()
    }

    pub fn cancel(&self, id: &str) -> Result<bool> {
        let cpu = JobCpuSample::start();
        let mut state = self.inner.state.lock().unwrap();
        let token = state.tokens.get(id).cloned();
        let Some(job) = state.jobs.iter_mut().find(|job| job.id == id) else {
            return Err(SnekBoxError::NotFound("Không tìm thấy tác vụ.".into()));
        };
        if !is_active(job) {
            return Ok(false);
        }
        if !job.cancellable {
            return Err(SnekBoxError::Conflict(
                "Tác vụ này không thể hủy khi đang ghi dữ liệu.".into(),
            ));
        }
        let Some(token) = token else { return Ok(false) };
        if job.cancel_requested_at.is_some() {
            return Ok(true);
        }
        job.cancel_requested_at = Some(Utc::now().to_rfc3339());
        token.cancel();
        let _ = self.inner.persist(&mut state);
        drop(state);
        drop(cpu);
        self.inner.notify(true, false);
        Ok(true)
    }

    pub fn clear_finished(&self) -> Result<Vec<JobSummary>> {
        let snapshot = {
            let _cpu = JobCpuSample::start();
            let mut state = self.inner.state.lock().unwrap();
            let active: Vec<_> = state.jobs.iter().filter(|job| is_active(job)).collect();
            write_json_atomic(&self.inner.file, &active, false)?;
            record(|metrics| metrics.job_writes += 1);
            state.last_save = Some(Instant::now());
            state.jobs.retain(is_active);
            state.summaries(SUMMARY_LIMIT)
        };
        self.inner.notify(true, false);
        Ok(snapshot)
    }
}

fn read_jobs(file: &Path) -> Vec<JobRecord> {
    File::open(file).ok()
        .and_then(|file| serde_json::from_reader(BufReader::new(file)).ok())
        .unwrap_or_default()
}

pub fn list_jobs(file: &Path, limit: usize) -> Vec<JobRecord> {
    read_jobs(file).into_iter().take(limit).collect()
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
    let mut items = read_jobs(file);
    let mut changed = false;
    for job in &mut items {
        if is_active(job) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(key: &str) -> JobSpec {
        JobSpec {
            job_type: "backup".into(),
            project: key.into(),
            label: key.into(),
            dedupe_key: key.into(),
            cancellable: true,
        }
    }

    #[test]
    fn progress_stays_current_in_memory_and_checkpoints_are_batched() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("jobs.json");
        let queue = JobQueue::open(file.clone());
        let (job, _) = queue.begin(spec("shop"));
        queue.inner.state.lock().unwrap().last_save = Instant::now().checked_add(Duration::from_secs(60));
        for step in 1..=1000 {
            job.set_progress(step / 20, "source", "Nén tệp");
        }
        assert_eq!(queue.summaries(1)[0].progress.percent, 50);
        assert_eq!(list_jobs(&file, 1)[0].progress.percent, 0);
        queue.inner.state.lock().unwrap().last_save = Instant::now().checked_sub(PROGRESS_SAVE_INTERVAL);
        job.set_progress(75, "verify", "Kiểm tra");
        assert_eq!(list_jobs(&file, 1)[0].progress.percent, 75);

        job.log("Đã nén dữ liệu");
        assert!(queue.cancel(&job.job_id).unwrap());
        assert!(job.is_cancelled());
        assert!(list_jobs(&file, 1)[0].cancel_requested_at.is_some());
        queue.finish_err(&job.job_id, "shop", "Đã hủy", true);
        job.set_progress(99, "late", "");
        assert_eq!(list_jobs(&file, 1)[0].status, "cancelled");
        assert_eq!(queue.summaries(1)[0].progress.percent, 75);
        assert!(queue.get_logs(&job.job_id)[0].contains("Đã nén dữ liệu"));
        assert!(serde_json::to_value(queue.summaries(1)).unwrap()[0].get("logs").is_none());
    }

    #[test]
    fn concurrent_begins_register_only_one_job() {
        let dir = tempfile::tempdir().unwrap();
        let queue = JobQueue::open(dir.path().join("jobs.json"));
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8).map(|_| {
            let queue = queue.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                queue.begin(spec("shop"))
            })
        }).collect();
        assert_eq!(handles.into_iter().map(|handle| handle.join().unwrap()).filter(|(_, duplicate)| !*duplicate).count(), 1);
        assert_eq!(queue.list(10).len(), 1);
    }

    #[tokio::test]
    async fn last_progress_update_is_sent_after_a_burst() {
        let dir = tempfile::tempdir().unwrap();
        let queue = JobQueue::open(dir.path().join("jobs.json"));
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        queue.set_update_callback(move |jobs| { let _ = sender.send(jobs); });
        let (job, _) = queue.begin(spec("shop"));
        assert_eq!(events.recv().await.unwrap()[0].progress.percent, 0);
        job.set_progress(50, "source", "Nén tệp");
        job.set_progress(80, "verify", "Kiểm tra");
        let percent = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let snapshot = events.recv().await.unwrap();
                if snapshot[0].progress.percent == 80 {
                    return snapshot[0].progress.percent;
                }
            }
        }).await.unwrap();
        assert_eq!(percent, 80);
    }
}
