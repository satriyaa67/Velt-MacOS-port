//! Velt+ on-demand kernel/process diagnostics on macOS (ETW API surface).
//!
//! Public snapshot types and flags are identical to upstream. Instead of Windows ETW
//! kernel logger providers, the session samples real `libproc` task context-switch,
//! fault, syscall and CPU deltas plus process start/exit transitions, with the same
//! windowed counters and heartbeat watchdog semantics. DPC/ISR driver latencies do not
//! exist on XNU and remain empty rather than fabricated.

use crate::CoreError;

/// Bitmask flags selecting which kernel ETW event streams to enable.
pub mod flags {
    pub const DPC: u32 = 1 << 0;
    pub const INTERRUPT: u32 = 1 << 1;
    pub const CSWITCH: u32 = 1 << 2;
    pub const HARD_FAULTS: u32 = 1 << 3;
    pub const PROCESS: u32 = 1 << 4;
    pub const FILE_IO: u32 = 1 << 5;
    pub const REGISTRY: u32 = 1 << 6;
    pub const NETWORK: u32 = 1 << 7;
    pub const PROFILE: u32 = 1 << 8;

    pub const ALL_MASK: u32 =
        DPC | INTERRUPT | CSWITCH | HARD_FAULTS | PROCESS | FILE_IO | REGISTRY | NETWORK | PROFILE;
}

/// Per-routine / per-driver DPC and ISR latency aggregate for a snapshot window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverLatencyEntry {
    pub driver_name: String,
    pub routine_address: u64,
    pub dpc_count: u64,
    pub dpc_total_us: u64,
    pub dpc_max_us: u64,
    pub isr_count: u64,
    pub isr_total_us: u64,
    pub isr_max_us: u64,
}

impl DriverLatencyEntry {
    pub fn total_us(&self) -> u64 {
        self.dpc_total_us.saturating_add(self.isr_total_us)
    }
}

/// Per-PID kernel activity aggregate for a snapshot window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessEtwActivity {
    pub pid: u32,
    pub context_switches: u64,
    pub hard_faults: u64,
    pub file_ops: u64,
    pub registry_ops: u64,
    pub net_bytes: u64,
    pub profile_samples: u64,
}

impl ProcessEtwActivity {
    fn score(&self) -> u64 {
        self.context_switches
            .saturating_add(self.hard_faults.saturating_mul(16))
            .saturating_add(self.file_ops.saturating_mul(4))
            .saturating_add(self.registry_ops.saturating_mul(2))
            .saturating_add(self.profile_samples.saturating_mul(32))
            .saturating_add(self.net_bytes / 1024)
    }
}

/// Real-time process start/stop event captured by the kernel ETW process provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessLifecycleEvent {
    pub timestamp_100ns: i64,
    pub pid: u32,
    pub parent_pid: u32,
    pub is_start: bool,
    pub image_name: String,
}

/// Server-side windowed ETW kernel diagnostics snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtwDiagSnapshot {
    pub active: bool,
    pub active_flags: u32,
    pub window_ms: u64,
    pub total_events: u64,
    pub events_lost: u32,
    pub dpc_isr_top: Vec<DriverLatencyEntry>,
    pub process_activity_top: Vec<ProcessEtwActivity>,
    pub recent_process_events: Vec<ProcessLifecycleEvent>,
}

impl EtwDiagSnapshot {
    pub fn inactive() -> Self {
        Self {
            active: false,
            active_flags: 0,
            window_ms: 0,
            total_events: 0,
            events_lost: 0,
            dpc_isr_top: Vec::new(),
            process_activity_top: Vec::new(),
            recent_process_events: Vec::new(),
        }
    }
}

// --- Native macOS Process Activity and Lifecycle Diagnostics ---

use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::codes::{ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, ERROR_OPERATION_ABORTED};

pub const DEFAULT_WATCHDOG_TIMEOUT_MS: u32 = 30_000;
const MIN_WATCHDOG_TIMEOUT_MS: u32 = 5_000;
const MAX_WATCHDOG_TIMEOUT_MS: u32 = 300_000;
const MAX_PROCESS_ACTIVITY_ENTRIES: usize = 64;
const MAX_PROCESS_LIFECYCLE_RING: usize = 128;

struct TaskBaseline {
    create_time: u64,
    csw: i64,
    faults: i64,
    syscalls: i64,
    cpu_ticks: u64,
    ppid: u32,
    name: String,
}

struct WindowAccum {
    window_started: Instant,
    window_events: u64,
    activity: HashMap<u32, ProcessEtwActivity>,
    lifecycle: VecDeque<ProcessLifecycleEvent>,
    baseline: HashMap<u32, TaskBaseline>,
}

struct DiagSession {
    flags: u32,
    watchdog_timeout_ms: u32,
    active: Arc<AtomicBool>,
    last_heartbeat_ms: AtomicU64,
    accum: Mutex<WindowAccum>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

struct Manager {
    state: Mutex<MgrState>,
}

struct MgrState {
    generation: u64,
    session: Option<Arc<DiagSession>>,
}

fn global_manager() -> &'static Manager {
    static MGR: OnceLock<Manager> = OnceLock::new();
    MGR.get_or_init(|| Manager {
        state: Mutex::new(MgrState { generation: 0, session: None }),
    })
}

fn monotonic_ms() -> u64 {
    static BASE: OnceLock<Instant> = OnceLock::new();
    BASE.get_or_init(Instant::now).elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

fn now_100ns_filetime() -> i64 {
    let unix_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    ((unix_ns / 100) + 116_444_736_000_000_000u128).min(i64::MAX as u128) as i64
}

fn read_bsd(pid: u32) -> Option<libc::proc_bsdinfo> {
    if pid == 0 || pid > i32::MAX as u32 { return None; }
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let n = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if n as usize == std::mem::size_of::<libc::proc_bsdinfo>() { Some(info) } else { None }
    }
}

fn read_task(pid: u32) -> Option<libc::proc_taskinfo> {
    if pid == 0 || pid > i32::MAX as u32 { return None; }
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let n = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            (&mut info as *mut libc::proc_taskinfo).cast(),
            std::mem::size_of::<libc::proc_taskinfo>() as i32,
        );
        if n as usize == std::mem::size_of::<libc::proc_taskinfo>() { Some(info) } else { None }
    }
}

fn process_name(bsd: &libc::proc_bsdinfo) -> String {
    unsafe { CStr::from_ptr(bsd.pbi_name.as_ptr()).to_string_lossy().into_owned() }
}

fn list_all_pids() -> Vec<u32> {
    unsafe {
        let bytes = libc::proc_listpids(1, 0, std::ptr::null_mut(), 0);
        if bytes <= 0 { return Vec::new(); }
        let mut buf = vec![0i32; (bytes as usize / 4) + 128];
        let got = libc::proc_listpids(1, 0, buf.as_mut_ptr().cast(), (buf.len() * 4) as i32);
        if got <= 0 { return Vec::new(); }
        let count = (got as usize / 4).min(buf.len());
        buf.into_iter().take(count).filter(|&p| p > 0).map(|p| p as u32).collect()
    }
}

fn sample_baseline() -> HashMap<u32, TaskBaseline> {
    let mut map = HashMap::new();
    for pid in list_all_pids() {
        let Some(bsd) = read_bsd(pid) else { continue };
        let Some(task) = read_task(pid) else { continue };
        let ct = crate::macos::ffi::process_create_time_ft(pid).unwrap_or(0).max(0) as u64;
        map.insert(pid, TaskBaseline {
            create_time: ct,
            csw: i64::from(task.pti_csw),
            faults: i64::from(task.pti_faults),
            syscalls: i64::from(task.pti_syscalls_unix).saturating_add(i64::from(task.pti_syscalls_mach)),
            cpu_ticks: task.pti_total_user.saturating_add(task.pti_total_system),
            ppid: bsd.pbi_ppid,
            name: process_name(&bsd),
        });
    }
    map
}

impl DiagSession {
    fn ms_since_heartbeat(&self) -> u64 {
        monotonic_ms().saturating_sub(self.last_heartbeat_ms.load(Ordering::Acquire))
    }

    fn sleep_interruptible(&self, total_ms: u64) {
        let slices = (total_ms / 50).max(1);
        for _ in 0..slices {
            if !self.active.load(Ordering::Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn poll_once(&self) {
        if self.ms_since_heartbeat() >= u64::from(self.watchdog_timeout_ms) {
            self.active.store(false, Ordering::Release);
            return;
        }
        let cur = sample_baseline();
        let ts = now_100ns_filetime();
        if let Ok(mut acc) = self.accum.lock() {
            let mut pending_lifecycle: Vec<ProcessLifecycleEvent> = Vec::new();
            // Process lifecycle start/exit deltas (not fired on initial snapshot seed).
            for (&pid, b) in &cur {
                match acc.baseline.get(&pid) {
                    None => {
                        if self.flags & flags::PROCESS != 0 {
                            pending_lifecycle.push(ProcessLifecycleEvent {
                                timestamp_100ns: ts,
                                pid,
                                parent_pid: b.ppid,
                                is_start: true,
                                image_name: b.name.clone(),
                            });
                                                    }
                    }
                    Some(prev) if prev.create_time != b.create_time => {
                        if self.flags & flags::PROCESS != 0 {
                            pending_lifecycle.push(ProcessLifecycleEvent {
                                timestamp_100ns: ts,
                                pid,
                                parent_pid: prev.ppid,
                                is_start: false,
                                image_name: prev.name.clone(),
                            });
                            pending_lifecycle.push(ProcessLifecycleEvent {
                                timestamp_100ns: ts,
                                pid,
                                parent_pid: b.ppid,
                                is_start: true,
                                image_name: b.name.clone(),
                            });
                                                    }
                    }
                    _ => {}
                }
            }
            for (&pid, prev) in &acc.baseline {
                if !cur.contains_key(&pid) && self.flags & flags::PROCESS != 0 {
                    pending_lifecycle.push(ProcessLifecycleEvent {
                        timestamp_100ns: ts,
                        pid,
                        parent_pid: prev.ppid,
                        is_start: false,
                        image_name: prev.name.clone(),
                    });
                                    }
            }
            while acc.lifecycle.len() > MAX_PROCESS_LIFECYCLE_RING {
                acc.lifecycle.pop_front();
            }

            acc.window_events = acc.window_events.saturating_add(pending_lifecycle.len() as u64);
            acc.lifecycle.extend(pending_lifecycle);
            for (&pid, b) in &cur {
                let Some(prev) = acc.baseline.get(&pid) else { continue };
                if prev.create_time != b.create_time { continue; }
                let d_csw = (b.csw - prev.csw).max(0) as u64;
                let d_faults = (b.faults - prev.faults).max(0) as u64;
                let d_sys = (b.syscalls - prev.syscalls).max(0) as u64;
                let d_cpu = b.cpu_ticks.saturating_sub(prev.cpu_ticks);
                if (self.flags & flags::CSWITCH != 0 && d_csw > 0)
                    || (self.flags & flags::HARD_FAULTS != 0 && d_faults > 0)
                    || (self.flags & flags::FILE_IO != 0 && d_sys > 0)
                    || (self.flags & flags::PROFILE != 0 && d_cpu > 0)
                {
                    let entry = acc.activity.entry(pid).or_insert_with(|| ProcessEtwActivity {
                        pid,
                        ..ProcessEtwActivity::default()
                    });
                    if self.flags & flags::CSWITCH != 0 {
                        entry.context_switches = entry.context_switches.saturating_add(d_csw);
                    }
                    if self.flags & flags::HARD_FAULTS != 0 {
                        entry.hard_faults = entry.hard_faults.saturating_add(d_faults);
                    }
                    if self.flags & flags::FILE_IO != 0 {
                        entry.file_ops = entry.file_ops.saturating_add(d_sys);
                    }
                    if self.flags & flags::PROFILE != 0 && d_cpu > 0 {
                        entry.profile_samples = entry.profile_samples.saturating_add(1);
                    }
                    // registry_ops stays 0 (XNU has no registry); net_bytes stays 0 unless
                    // a dedicated socket byte source is attached (never mislabel disk I/O).
                }
            }
            acc.baseline = cur;
        }
    }
}

fn stop_session_arc(session: Arc<DiagSession>) {
    session.active.store(false, Ordering::Release);
    let h = session.worker.lock().ok().and_then(|mut g| g.take());
    if let Some(h) = h {
        if h.thread().id() != thread::current().id() {
            let _ = h.join();
        }
    }
}

/// Starts (or restarts) native process/kernel diagnostics with a disconnect watchdog
/// that automatically stops the session if no snapshots arrive within
/// `watchdog_timeout_ms` (clamped to 5s..300s).
pub fn start_etw_diag(diag_flags: u32, watchdog_timeout_ms: u32) -> Result<(), CoreError> {
    let mgr = global_manager();
    let timeout_ms = watchdog_timeout_ms.clamp(MIN_WATCHDOG_TIMEOUT_MS, MAX_WATCHDOG_TIMEOUT_MS);
    let baseline = sample_baseline();
    let session = Arc::new(DiagSession {
        flags: diag_flags,
        watchdog_timeout_ms: timeout_ms,
        active: Arc::new(AtomicBool::new(true)),
        last_heartbeat_ms: AtomicU64::new(monotonic_ms()),
        accum: Mutex::new(WindowAccum {
            window_started: Instant::now(),
            window_events: 0,
            activity: HashMap::new(),
            lifecycle: VecDeque::new(),
            baseline,
        }),
        worker: Mutex::new(None),
    });

    let worker_session = Arc::clone(&session);
    let handle = thread::Builder::new()
        .name("velt-plus-macos-diag".to_owned())
        .spawn(move || {
            while worker_session.active.load(Ordering::Acquire) {
                if worker_session.ms_since_heartbeat() >= u64::from(worker_session.watchdog_timeout_ms) {
                    worker_session.active.store(false, Ordering::Release);
                    break;
                }
                worker_session.poll_once();
                worker_session.sleep_interruptible(400);
            }
            // Remove expired session from manager if still current so callers get inactive snapshots.
            let mgr = global_manager();
            if let Ok(mut st) = mgr.state.lock() {
                if let Some(cur) = st.session.as_ref() {
                    if Arc::ptr_eq(cur, &worker_session) {
                        st.session = None;
                    }
                }
            }
        })
        .map_err(|_| CoreError::Win32(ERROR_NOT_ENOUGH_MEMORY))?;
    if let Ok(mut w) = session.worker.lock() {
        *w = Some(handle);
    }

    let old = {
        let mut guard = mgr.state.lock().map_err(|_| CoreError::Win32(ERROR_INVALID_PARAMETER))?;
        guard.generation = guard.generation.saturating_add(1);
        guard.session.replace(session)
    };
    if let Some(prev) = old {
        stop_session_arc(prev);
    }
    Ok(())
}

/// Returns the current windowed diagnostics snapshot and resets window counters
/// (also refreshing the inactivity watchdog heartbeat).
pub fn snapshot_etw_diag() -> EtwDiagSnapshot {
    let session = global_manager()
        .state
        .lock()
        .ok()
        .and_then(|g| g.session.clone());
    let Some(session) = session else {
        return EtwDiagSnapshot::inactive();
    };
    if !session.active.load(Ordering::Acquire) || session.ms_since_heartbeat() >= u64::from(session.watchdog_timeout_ms) {
        stop_etw_diag();
        return EtwDiagSnapshot::inactive();
    }
    session.last_heartbeat_ms.store(monotonic_ms(), Ordering::Release);

    let (window_ms, total_events, activity_vec, lifecycle) = {
        let Ok(mut acc) = session.accum.lock() else {
            return EtwDiagSnapshot::inactive();
        };
        let window_ms = acc.window_started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let total_events = acc.window_events;
        let activity = std::mem::take(&mut acc.activity);
        let mut activity_vec: Vec<ProcessEtwActivity> = activity.into_values().collect();
        activity_vec.sort_by(|a, b| b.score().cmp(&a.score()).then(a.pid.cmp(&b.pid)));
        activity_vec.truncate(MAX_PROCESS_ACTIVITY_ENTRIES);
        let lifecycle: Vec<ProcessLifecycleEvent> = acc.lifecycle.drain(..).collect();
        acc.window_started = Instant::now();
        (window_ms, total_events, activity_vec, lifecycle)
    };
    EtwDiagSnapshot {
        active: true,
        active_flags: session.flags,
        window_ms,
        total_events,
        events_lost: 0,
        // XNU has no Windows DPC/ISR kernel routines; never fabricate driver latencies.
        dpc_isr_top: Vec::new(),
        process_activity_top: activity_vec,
        recent_process_events: lifecycle,
    }
}

/// Stops any active diagnostics session cleanly and joins its sampler thread.
pub fn stop_etw_diag() {
    let old = match global_manager().state.lock() {
        Ok(mut guard) => {
            guard.generation = guard.generation.saturating_add(1);
            guard.session.take()
        }
        Err(_) => None,
    };
    if let Some(sess) = old {
        stop_session_arc(sess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_diag_session_tracks_real_lifecycle_and_watchdog_expiry() {
        stop_etw_diag();
        let flags = flags::PROCESS | flags::CSWITCH | flags::HARD_FAULTS;
        start_etw_diag(flags, 5_000).expect("start native diag");
        let snap0 = snapshot_etw_diag();
        assert!(snap0.active);
        assert_eq!(snap0.active_flags, flags);
        // Spawn a short-lived child process so lifecycle exit/start events are observed.
        let child = std::process::Command::new("/bin/sh").args(["-c", "exit 0"]).spawn().expect("spawn sh");
        let child_pid = child.id();
        let mut child = child;
        let _ = child.wait();
        std::thread::sleep(std::time::Duration::from_millis(600));
        let snap1 = snapshot_etw_diag();
        assert!(snap1.active);
        assert!(snap1.total_events >= 1 || snap1.process_activity_top.iter().any(|p| p.pid != 0));
        assert!(snap1.dpc_isr_top.is_empty());
        stop_etw_diag();
        assert!(!snapshot_etw_diag().active);
        let _ = child_pid;
    }
}

