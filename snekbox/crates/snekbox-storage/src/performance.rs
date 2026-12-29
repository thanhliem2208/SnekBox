use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub ipc_calls: BTreeMap<String, u64>,
    pub log_bytes: u64,
    pub site_scans: u64,
    pub directory_scans: u64,
    pub job_progress_calls: u64,
    pub job_events: u64,
    pub job_writes: u64,
    pub job_cpu_100ns: Option<u64>,
    pub view_count: u64,
    pub view_samples: VecDeque<ViewSample>,
    pub startup_view_ms: Option<f64>,
    pub startup_ready_at_ms: Option<i64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewSample {
    sequence: u64,
    milliseconds: f64,
}

static METRICS: OnceLock<Mutex<Snapshot>> = OnceLock::new();

pub fn enable() {
    METRICS.get_or_init(|| Mutex::new(Snapshot {
        job_cpu_100ns: thread_cpu_time().map(|_| 0),
        ..Snapshot::default()
    }));
}

pub fn enabled() -> bool {
    METRICS.get().is_some()
}

pub fn snapshot() -> Option<Snapshot> {
    METRICS.get().map(|metrics| metrics.lock().unwrap().clone())
}

pub fn record(update: impl FnOnce(&mut Snapshot)) {
    if let Some(metrics) = METRICS.get() {
        update(&mut metrics.lock().unwrap());
    }
}

pub fn record_view(milliseconds: f64, startup: bool) {
    if !milliseconds.is_finite() || milliseconds < 0.0 {
        return;
    }
    record(|metrics| {
        if startup {
            metrics.startup_view_ms.get_or_insert(milliseconds);
            metrics.startup_ready_at_ms.get_or_insert_with(|| chrono::Utc::now().timestamp_millis());
            return;
        }
        metrics.view_count += 1;
        if metrics.view_samples.len() == 256 {
            metrics.view_samples.pop_front();
        }
        metrics.view_samples.push_back(ViewSample { sequence: metrics.view_count, milliseconds });
    });
}

pub fn record_project_log_payload(data: &serde_json::Value) {
    record(|metrics| {
        for key in ["projectGroups", "unattributedGroups"] {
            if let Some(groups) = data[key].as_array() {
                metrics.log_bytes += groups.iter().map(|group| group.to_string().len() as u64).sum::<u64>();
            }
        }
        for key in ["nextCursors", "cursors"] {
            if let Some(cursors) = data[key].as_object() {
                metrics.log_bytes += cursors.values().filter_map(|cursor| cursor.get("pending"))
                    .map(|pending| pending.to_string().len() as u64).sum::<u64>();
            }
        }
    });
}

pub(crate) struct JobCpuSample(Option<u64>);

impl JobCpuSample {
    pub(crate) fn start() -> Self {
        Self(if enabled() { thread_cpu_time() } else { None })
    }
}

impl Drop for JobCpuSample {
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            let elapsed = thread_cpu_time().map(|end| end.saturating_sub(start));
            record(|metrics| {
                metrics.job_cpu_100ns = metrics.job_cpu_100ns.zip(elapsed)
                    .map(|(total, delta)| total.saturating_add(delta));
            });
        }
    }
}

#[cfg(windows)]
fn thread_cpu_time() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut created, &mut exited, &mut kernel, &mut user) };
    let ticks = |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (ok != 0).then(|| ticks(kernel) + ticks(user))
}

#[cfg(not(windows))]
fn thread_cpu_time() -> Option<u64> {
    None
}
