//! Windows system telemetry, process/service/network inspection, and control primitives.
//!
//! Pure backend crate with zero UI or Win32 windowing dependencies; all external
//! kernel/Win32 buffers are bounds-checked and mapped to [`CoreError`].

#[cfg(windows)]
pub mod autostart_task;
#[cfg(target_os = "macos")]
#[path = "macos/autostart_task.rs"]
pub mod autostart_task;
#[cfg(windows)]
mod cpu;
#[cfg(target_os = "macos")]
#[path = "macos/cpu.rs"]
mod cpu;
#[cfg(windows)]
mod disk;
#[cfg(windows)]
pub mod disk_info;
#[cfg(target_os = "macos")]
#[path = "macos/disk_info.rs"]
pub mod disk_info;
#[cfg(windows)]
mod etw;
#[cfg(windows)]
mod file_ops;
mod fixed;
#[cfg(windows)]
mod gpu;
mod history;
mod hotkey;
pub mod i18n;
#[cfg(windows)]
mod icon;
#[cfg(target_os = "macos")]
#[path = "macos/icon.rs"]
mod icon;
#[cfg(windows)]
mod ifeo;
#[cfg(target_os = "macos")]
#[path = "macos/ifeo.rs"]
mod ifeo;
#[cfg(windows)]
mod lock;
#[cfg(target_os = "macos")]
#[path = "macos/lock.rs"]
mod lock;
#[cfg(windows)]
mod memory;
#[cfg(target_os = "macos")]
#[path = "macos/memory.rs"]
mod memory;
#[cfg(windows)]
mod native_process;
#[cfg(windows)]
mod net;
#[cfg(target_os = "macos")]
#[path = "macos/net.rs"]
mod net;
#[cfg(windows)]
mod nt;
#[cfg(windows)]
mod peb;
#[cfg(target_os = "macos")]
#[path = "macos/peb.rs"]
mod peb;
mod persistence;
#[cfg(feature = "plus")]
#[cfg(windows)]
pub mod plus;
#[cfg(all(feature = "plus", target_os = "macos"))]
#[path = "macos/plus/mod.rs"]
pub mod plus;
#[cfg(windows)]
mod ports;
#[cfg(target_os = "macos")]
#[path = "macos/ports.rs"]
mod ports;
#[cfg(windows)]
mod process;
#[cfg(target_os = "macos")]
#[path = "macos/process.rs"]
mod process;
#[cfg(windows)]
mod registry;
mod rules;
mod semantic;
#[cfg(windows)]
mod service;
#[cfg(target_os = "macos")]
#[path = "macos/service.rs"]
mod service;
#[cfg(windows)]
mod session;
#[cfg(target_os = "macos")]
#[path = "macos/session.rs"]
mod session;
mod settings;
#[cfg(windows)]
mod smart;
#[cfg(target_os = "macos")]
#[path = "macos/smart.rs"]
mod smart;
#[cfg(windows)]
mod startup;
#[cfg(target_os = "macos")]
#[path = "macos/startup.rs"]
mod startup;
#[cfg(windows)]
mod trust;
#[cfg(target_os = "macos")]
#[path = "macos/trust.rs"]
mod trust;
#[cfg(windows)]
mod updater;
#[cfg(target_os = "macos")]
#[path = "macos/updater.rs"]
mod updater;
#[cfg(windows)]
mod wait_chain;
#[cfg(target_os = "macos")]
#[path = "macos/wait_chain.rs"]
mod wait_chain;
mod webview;
#[cfg(windows)]
mod window_ops;
#[cfg(target_os = "macos")]
#[path = "macos/window_ops.rs"]
mod window_ops;

pub use cpu::{CpuSample, CpuSource};
pub use disk_info::{
    DiskCatalog, DiskDetails, DiskFeatures, DiskId, DiskStandard, PcieLink, StorageBus,
    TransferMode, decode_nvme_ver, drive_letter_bit, format_drive_letters,
    parse_disk_instance_number, probe_disk_catalog,
};
pub use fixed::{
    Fixed, write_bytes_mb, write_bytes_unit, write_compact_rate, write_mem_unit, write_rate_mb_s,
    write_rate_unit,
};
pub use history::{
    HISTORY_RETENTION_SECS, HISTORY_SAMPLE_SECS, HistoryPoint, HistoryStore, HistorySummary,
    ONE_DAY_SECS, SEVEN_DAYS_SECS, TopProcessStat, format_filetime_local, format_process_uptime,
    format_unix_local, format_unix_local_hms_into, format_unix_local_into, local_utc_offset_secs,
    now_unix_secs, round_history_percent, summarize_history, top5_from_processes,
};
pub use hotkey::HotkeyConfig;
pub use i18n::{
    Language, LanguageMeta, ResolvedLang, SUPPORTED_LANGUAGES, Strings, apply_language_setting,
    current_lang, detect_system_language, resolve_lang_id, set_current_lang, strings, strings_for,
};
pub use icon::{IconCache, IconPixels, extract_exe_icon};
pub use ifeo::{
    IfeoChangeError, IfeoRegistration, IfeoRemoveOutcome, is_elevated, is_taskmgr_replaced,
    query_elevation, query_taskmgr_replacement, remove_taskmgr_replacement,
    set_taskmgr_replacement, sync_taskmgr_replacement_if_needed,
};
pub use lock::{
    FileLockerInfo, find_file_lockers, find_file_lockers_with_processes, find_lockers_for_paths,
    format_lock_error, normalize_lock_path, parse_lock_paths,
};
pub use memory::{
    MAX_CLEAN_LOG_ENTRIES, MemoryCleanLogEntry, MemoryCleanMode, MemoryCleanReport,
    MemoryCleanTargets, MemoryCompressionStatus, MemoryOverview, clean_system_memory,
    clean_system_memory_with_targets, clean_system_memory_with_targets_status,
    flush_system_file_cache_result, format_freed_bytes, load_clean_history, memory_usage_percent,
    query_memory_overview, save_clean_history, write_freed_bytes,
};
pub use net::flush_dns_cache;
pub use peb::{ProcessEnvInfo, inspect_process_env};
pub use persistence::atomic_write_file;
pub use ports::{ListeningPort, PortProtocol, disconnect_tcp_port_connections};
pub use process::{
    IoPriority, ModuleInfo, PriorityClass, ProcessDetail, ProcessHandleItem, ThreadInfo,
    ThreadState, attach_debugger, attach_debugger_for_instance, default_minidump_path,
    empty_working_set, empty_working_set_for_instance, explorer_pids, format_aedebug_command,
    get_process_io_priority, get_process_memory_priority, inspect_process,
    inspect_process_for_instance, inspect_process_handles, inspect_process_handles_for_instance,
    inspect_process_modules, inspect_process_modules_for_instance, inspect_process_threads,
    inspect_process_threads_for_instance, query_aedebug_command, restart_explorer, resume_process,
    resume_process_for_instance, resume_thread, run_new_task, set_efficiency_mode,
    set_efficiency_mode_for_instance, set_process_affinity, set_process_affinity_for_instance,
    set_process_io_priority, set_process_io_priority_for_instance, set_process_memory_priority,
    set_process_memory_priority_for_instance, set_process_priority,
    set_process_priority_for_instance, suspend_process, suspend_process_for_instance,
    suspend_thread, terminate_process, terminate_process_for_instance, terminate_process_tree,
    trim_current_working_set, verify_process_instance, write_minidump, write_minidump_for_instance,
};
pub use rules::{
    PaletteCommand, RuleAction, RuleAlert, RuleEvaluator, ServiceOp, WatchdogRule,
    allocate_rule_id, load_rules, parse_palette_command, process_name_matches, save_rules,
};
pub use semantic::{
    MAX_SEMANTIC_TAG_CHARS, SemanticTag, SemanticTagCache, SemanticTagKind, SubprocessRole,
    classify_semantic_tag, extract_semantic_tag,
};
pub use service::{
    ServiceInfo, ServiceStartType, ServiceStatus, delete_service, list_services,
    observe_service_start, restart_service, start_service, stop_service,
};
pub use session::{
    SessionState, UserSession, current_session_id, disconnect_session,
    disconnect_session_for_instance, list_user_sessions, logoff_session,
    logoff_session_for_instance,
};
pub use settings::{
    ByteUnit, CloseBehavior, DEFAULT_TAB_MAX, EXTRA_COL_ALL_MASK, EXTRA_COL_ARCH,
    EXTRA_COL_COMMAND_LINE, EXTRA_COL_CONTEXT_SWITCHES, EXTRA_COL_ELEVATED, EXTRA_COL_FILE_VERSION,
    EXTRA_COL_GPU_DEDICATED, EXTRA_COL_GPU_SHARED, EXTRA_COL_HARD_FAULTS,
    EXTRA_COL_KERNEL_USER_CPU, EXTRA_COL_NON_PAGED_POOL, EXTRA_COL_PAGED_POOL,
    EXTRA_COL_POWER_USAGE, EXTRA_COL_RUNTIME, FLOATING_SUPPORTED_METRICS, METRIC_ALL_MASK,
    METRIC_CPU, METRIC_DISK, METRIC_GPU, METRIC_MEM, METRIC_NET, METRIC_NPU, METRIC_TEMP,
    MetricMask, MonitorMetrics, NetSpeedOrder, PillDoubleClickAction, PillSurface,
    SettingsLoadOutcome, TASKBAR_SUPPORTED_METRICS, TaskbarDockSide, TaskbarLayoutMode,
    TrayIconStyle, UpdatePolicy, VeltSettings, WIDGET_METRIC_COUNT, WIDGET_OPACITY_PRESETS,
    WidgetDensity, WidgetMetric, WidgetMetricOrder, app_data_dir, has_unmarked_login_command,
    is_run_at_startup, load_settings, load_settings_checked_from, load_settings_from,
    parse_apps_use_light_theme, parse_settings_json, query_system_dark_mode,
    query_system_taskbar_dark_mode, save_settings, save_settings_to, serialize_settings_json,
    set_run_at_startup, sync_run_at_startup_if_needed,
};
#[cfg(feature = "plus")]
pub use settings::{METRIC_FAN, METRIC_POWER};
/// Returns `true` when compiled with the `plus` edition feature enabled.
#[inline]
pub const fn is_plus_edition() -> bool {
    cfg!(feature = "plus")
}

/// Returns the user-facing application brand name (`"Velt+"` or `"Velt"`).
#[inline]
pub const fn app_brand_name() -> &'static str {
    if cfg!(feature = "plus") {
        "Velt+"
    } else {
        "Velt"
    }
}

pub use smart::{
    DiskBusProtocol, DiskSmartHealth, SmartHealthStatus, parse_physical_drive_index,
    query_disk_smart_health,
};
pub use startup::{
    StartupItem, StartupSource, add_startup_item, format_startup_command,
    is_protected_startup_item, list_startup_items, remove_startup_item, set_startup_enabled,
    startup_name_from_path,
};
pub use trust::{
    SignatureStatus, TrustReport, compute_file_sha256, verify_process_trust, virustotal_file_url,
};
pub use updater::{
    ReleaseInfo, SemVer, check_latest_release, download_and_apply_update, is_newer_version,
    parse_semver, run_update_helper, signal_update_ready,
};
pub use wait_chain::{
    WaitChainNode, WaitChainReport, analyze_process_wait_chain, analyze_wait_chain,
};
pub use webview::{
    is_generic_shell_or_launcher, is_webview2_process_name, parse_webview_exe_name,
    parse_webview_user_data_dir, process_group_key, resolve_webview_hosts, same_process_group,
};
pub use window_ops::{
    center_process_window, find_main_window_for_pid, is_window_topmost, toggle_window_topmost,
};

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[cfg(windows)]
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND};
#[cfg(windows)]
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
#[cfg(target_os = "macos")]
pub(crate) mod macos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessGroup {
    App,
    Background,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessCategory {
    App,
    Background,
    Windows,
}

impl ProcessCategory {
    pub const ALL: [Self; 3] = [Self::App, Self::Background, Self::Windows];

    pub const fn index(self) -> usize {
        match self {
            Self::App => 0,
            Self::Background => 1,
            Self::Windows => 2,
        }
    }

    pub fn label(self) -> &'static str {
        let s = &crate::i18n::strings().core;
        match self {
            Self::App => s.cat_app,
            Self::Background => s.cat_background,
            Self::Windows => s.cat_windows,
        }
    }
}

fn is_core_windows_process_name(name: &str) -> bool {
    let base = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name);
    [
        "system",
        "system idle process",
        "secure system",
        "registry",
        "memory compression",
        "smss",
        "csrss",
        "wininit",
        "winlogon",
        "services",
        "lsass",
        "svchost",
        "dwm",
        "fontdrvhost",
        "sihost",
        "taskhostw",
        "runtimebroker",
        "searchhost",
        "shellexperiencehost",
        "startmenuexperiencehost",
        "conhost",
        "ctfmon",
        "audiodg",
        "spoolsv",
        "wmiprvse",
        "msmpeng",
        "applicationframehost",
    ]
    .iter()
    .any(|known| base.eq_ignore_ascii_case(known))
}

fn is_core_platform_path(exe_path: &str) -> bool {
    let lower = exe_path.to_ascii_lowercase();
    if cfg!(windows) {
        lower.contains("\\windows\\system32\\") || lower.contains("\\windows\\syswow64\\")
    } else {
        lower.starts_with("/system/") || lower.starts_with("/usr/libexec/")
    }
}

fn is_core_system_process_name(name: &str) -> bool {
    if cfg!(windows) {
        return is_core_windows_process_name(name);
    }
    let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    [
        "kernel_task", "launchd", "windowserver", "syslogd", "fseventsd", "mds", "mds_stores",
        "coreaudiod", "bluetoothd", "configd", "diskarbitrationd", "powerd", "securityd",
        "distnoted", "notifyd", "opendirectoryd", "usbd", "iokituserd", "loginwindow",
        "dock", "finder", "systemuiserver", "controlcenter", "airportd", "mDNSResponder",
    ].iter().any(|known| base == known.to_ascii_lowercase())
}

/// Classifies a process into `App`, `Background`, or `Windows` (the system bucket on macOS).
pub fn classify_process_category(
    pid: u32,
    name: &str,
    exe_path: &str,
    has_visible_window: bool,
) -> ProcessCategory {
    if pid <= 1 || is_core_system_process_name(name) {
        ProcessCategory::Windows
    } else if has_visible_window {
        ProcessCategory::App
    } else if is_core_platform_path(exe_path) {
        ProcessCategory::Windows
    } else {
        ProcessCategory::Background
    }
}

/// A PID paired with its Windows creation time; never identifies a replacement process.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessKey {
    pub pid: u32,
    pub create_time: u64,
}

impl ProcessKey {
    pub const fn new(pid: u32, create_time: i64) -> Self {
        Self {
            pid,
            create_time: create_time as u64,
        }
    }
}

impl From<&ProcessSample> for ProcessKey {
    fn from(process: &ProcessSample) -> Self {
        Self::new(process.pid, process.create_time)
    }
}

#[derive(Debug, Clone)]
pub struct ProcessSample {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub group: ProcessGroup,
    pub cpu_percent: f32,
    pub private_working_set: u64,
    pub working_set_size: u64,
    pub disk_bytes_per_sec: u64,
    pub net_bps: u64,
    pub threads: u32,
    pub handles: u32,
    pub priority_base: i32,
    pub is_suspended: bool,
    pub session_id: u32,
    pub commit_bytes: u64,
    pub kernel_percent: f32,
    pub user_percent: f32,
    pub read_total_bytes: u64,
    pub write_total_bytes: u64,
    pub create_time: i64,
    pub exe_path: Arc<str>,
    pub file_description: Arc<str>,
    pub window_title: String,
    pub subprocess_role: Option<SubprocessRole>,
    pub semantic_tag: SemanticTag,
    pub user: Arc<str>,
    pub arch: String,
    pub integrity: String,
    pub is_efficiency_mode: bool,
    pub is_hung: bool,
    pub has_visible_window: bool,
    pub category: ProcessCategory,
    pub gpu_percent: f32,
    pub context_switches: u64,
    pub hard_faults: u32,
    pub paged_pool_bytes: u64,
    pub non_paged_pool_bytes: u64,
    pub gpu_dedicated_bytes: u64,
    pub gpu_shared_bytes: u64,
    pub command_line: Arc<str>,
    pub file_version: Arc<str>,
    pub webview_host_name: Arc<str>,
    pub webview_host_exe_path: Arc<str>,
}

impl ProcessSample {
    /// Canonical grouping key; splits attributed WebView2 processes by host app.
    pub fn group_key(&self) -> String {
        webview::process_group_key(&self.name, &self.webview_host_name)
    }

    /// Executable path to use for icon loading (host app icon for attributed WebView2).
    pub fn icon_exe_path(&self) -> &str {
        if !self.webview_host_exe_path.is_empty() {
            self.webview_host_exe_path.as_ref()
        } else {
            self.exe_path.as_ref()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuAdapterSample {
    pub luid: u64,
    pub name: String,
    pub vendor_id: u32,
    pub pci_bus: Option<u32>,
    pub pci_device: Option<u32>,
    pub pci_function: Option<u32>,
    pub utilization_percent: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    pub shared_vram_used_bytes: u64,
    pub shared_vram_total_bytes: u64,
    pub engine_3d: f32,
    pub engine_copy: f32,
    pub engine_video_encode: f32,
    pub engine_video_decode: f32,
    pub temp_celsius: Option<u32>,
    pub power_watts: Option<f32>,
    pub core_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub power_limit_watts: Option<f32>,
    pub max_temp_celsius: Option<u32>,
    pub max_core_clock_mhz: Option<u32>,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
    pub directx_version: Option<String>,
    pub engine_count: u16,
}

/// A process's utilization of one physical GPU engine, before busiest-engine reduction.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuProcessEngine {
    pub pid: u32,
    pub luid: u64,
    pub physical: u32,
    pub engine: u32,
    pub utilization_percent: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NpuAdapterSample {
    pub luid: u64,
    pub name: String,
    pub vendor_id: u32,
    pub utilization_percent: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskSample {
    pub instance: String,
    pub device_number: Option<u32>,
    /// Bitmask of mounted uppercase drive letters (`A` = bit 0 .. `Z` = bit 25).
    pub drive_letters: u32,
    pub active_available: bool,
    pub throughput_available: bool,
    pub active_percent: f32,
    pub read_bytes_per_sec: u64,
    pub write_bytes_per_sec: u64,
    pub queue_length: Option<f64>,
    pub avg_latency_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkAdapterSample {
    pub luid: u64,
    pub name: String,
    pub description: String,
    pub is_hardware: bool,
    /// Selected by the current default route, independently of the viewed adapter.
    pub is_default_egress: bool,
    pub rx_bytes_per_sec: u64,
    pub tx_bytes_per_sec: u64,
    pub link_speed_bps: u64,
}

/// Availability of an optional subsystem. No request or a missing rate
/// baseline must not be reported as a successful measurement of zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SampleStatus {
    #[default]
    NotRequested,
    Ready,
    Unavailable,
}

/// Availability of the requested network series, independent of other NICs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkAvailability {
    Ready,
    WarmingUp,
    Disconnected,
    Unavailable,
}

fn collect_optional<T, E>(
    requested: bool,
    fetch: impl FnOnce() -> Result<Vec<T>, E>,
) -> (Vec<T>, SampleStatus) {
    if !requested {
        return (Vec::new(), SampleStatus::NotRequested);
    }
    match fetch() {
        Ok(items) => (items, SampleStatus::Ready),
        Err(_) => (Vec::new(), SampleStatus::Unavailable),
    }
}

/// Minimum elapsed sampling window (seconds) accepted for delta-based rate calculations.
pub(crate) const MIN_RATE_DT_SECS: f64 = 0.05;

#[derive(Debug, Clone, Default)]
pub struct SystemSummary {
    /// Enumeration status only. Use network_rates() for the selected series.
    pub network_status: SampleStatus,
    /// Interfaces seen this frame, without two adjacent comparable observations.
    pub net_pending_luids: Vec<u64>,
    /// A CPU time delta could not be measured, independently of other metrics.
    pub cpu_pending: bool,
    /// Counter backend that produced `total_cpu_percent`.
    pub cpu_source: CpuSource,
    /// GPU/NPU PDH sample was not ready or failed on this tick (previous valid values held if any).
    pub gpu_pending: bool,
    pub port_status: SampleStatus,
    /// PID-only deltas have no safe baseline for these process instances.
    pub pid_rates_pending: Vec<ProcessKey>,
    pub total_cpu_percent: f32,
    /// Time-basis total CPU utilization (`% Processor Time` or NT fallback), matching
    /// per-process and kernel CPU basis even when `total_cpu_percent` uses `% Processor Utility`.
    pub cpu_time_percent: Option<f32>,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub memory_committed_bytes: u64,
    pub memory_commit_limit_bytes: u64,
    pub memory_compressed_bytes: Option<u64>,
    pub memory_compression_status: MemoryCompressionStatus,
    pub disk_active_available: bool,
    pub disk_throughput_available: bool,
    /// Arithmetic mean of valid physical disks' active % (aligns with Task Manager Processes tab).
    pub disk_active_percent: f32,
    /// Maximum active % across valid physical disks (busiest single disk).
    pub disk_max_active_percent: f32,
    pub disk_total_bytes_per_sec: u64,
    pub disks: Vec<DiskSample>,
    pub disk_catalog: Option<Arc<DiskCatalog>>,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
    pub cpu_name: String,
    pub cpu_mhz: u32,
    /// True when `cpu_mhz` came from a valid live `% Processor Performance` reading;
    /// false when it is the static registry base clock or unavailable.
    pub cpu_mhz_is_live: bool,
    pub net_adapter_name: String,
    pub net_adapters: Vec<NetworkAdapterSample>,
    pub active_net_adapter_luid: Option<u64>,
    pub net_link_speed_bps: u64,
    pub process_net_access_denied: bool,
    /// Per-process network fallback (TCP EStats) is priming a fresh baseline on this tick.
    pub process_net_pending: bool,
    pub process_count: u32,
    pub thread_count: u32,
    pub handle_count: u32,
    pub logical_cpus: u32,
    pub per_core_cpu: Vec<f32>,
    pub gpu_name: String,
    pub gpu_vram_total_bytes: u64,
    pub gpu_vram_used_bytes: u64,
    pub gpu_shared_vram_used_bytes: u64,
    pub gpu_utilization_percent: f32,
    pub gpus: Vec<GpuAdapterSample>,
    pub gpu_process_engines: Vec<GpuProcessEngine>,
    pub npus: Vec<NpuAdapterSample>,
    pub self_private_bytes: u64,
    pub uptime_secs: u64,
    pub telemetry_pending: bool,
}

impl SystemSummary {
    pub fn widget_gpu_rate(&self) -> Option<f32> {
        (!self.telemetry_pending
            && !self.gpu_pending
            && !self.gpu_name.is_empty()
            && self.gpu_utilization_percent.is_finite())
        .then_some(self.gpu_utilization_percent)
    }

    pub fn widget_disk_rate(&self) -> Option<f32> {
        (!self.telemetry_pending
            && self.disk_active_available
            && self.disk_active_percent.is_finite())
        .then_some(self.disk_active_percent)
    }

    pub fn cpu_rate(&self) -> Option<f32> {
        (!self.telemetry_pending && !self.cpu_pending && self.total_cpu_percent.is_finite())
            .then_some(self.total_cpu_percent)
    }

    /// Time-basis total CPU utilization (`% Processor Time` or NT fallback).
    /// Returns `None` when absent rather than silently substituting Utility.
    pub fn cpu_time_rate(&self) -> Option<f32> {
        if self.telemetry_pending || self.cpu_pending {
            return None;
        }
        self.cpu_time_percent.filter(|v| v.is_finite())
    }

    pub fn network_availability_for(&self, luid: Option<u64>) -> NetworkAvailability {
        use NetworkAvailability::*;
        if self.telemetry_pending || self.network_status == SampleStatus::NotRequested {
            return WarmingUp;
        }
        if self.network_status == SampleStatus::Unavailable {
            return Unavailable;
        }
        if let Some(id) = luid {
            if !self.net_adapters.iter().any(|a| a.luid == id) {
                return Disconnected;
            }
            if self.net_pending_luids.contains(&id) {
                return WarmingUp;
            }
        } else if !self.net_pending_luids.is_empty() {
            // Mirror the hardware-first eligibility in select_network_summary.
            let hardware = self.net_adapters.iter().any(|a| a.is_hardware);
            if self
                .net_adapters
                .iter()
                .any(|a| (!hardware || a.is_hardware) && self.net_pending_luids.contains(&a.luid))
            {
                return WarmingUp;
            }
        }
        Ready
    }

    pub fn network_availability(&self) -> NetworkAvailability {
        self.network_availability_for(self.active_net_adapter_luid)
    }

    /// The network source is independent of both CPU availability and an idle NIC.
    pub fn network_rates(&self) -> Option<(u64, u64)> {
        (self.network_availability() == NetworkAvailability::Ready)
            .then_some((self.net_rx_bytes_per_sec, self.net_tx_bytes_per_sec))
    }

    pub fn history_network_kbps(&self) -> Option<u32> {
        self.network_rates()
            .map(|(rx, tx)| (rx.saturating_add(tx) / 1024).min(u64::from(u32::MAX)) as u32)
    }
}

#[derive(Debug, Clone)]
pub struct SystemSnapshot {
    pub timestamp_ms: u64,
    pub summary: SystemSummary,
    pub processes: Vec<ProcessSample>,
    pub ports: Vec<ListeningPort>,
}

#[derive(Debug)]
pub enum CoreError {
    Win32(u32),
    NtStatus(i32),
    AccessDenied,
    NotFound,
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(windows)]
            Self::Win32(code) => write!(f, "Windows error {code}"),
            #[cfg(target_os = "macos")]
            Self::Win32(code) => write!(f, "OS error {code}"),
            Self::NtStatus(status) => write!(f, "NTSTATUS 0x{:08X}", *status as u32),
            Self::AccessDenied => f.write_str("Access denied"),
            Self::NotFound => f.write_str("Process not found"),
        }
    }
}

impl std::error::Error for CoreError {}

#[cfg(windows)]
include!("collector_win.rs");

#[cfg(target_os = "macos")]
mod collector_mac;
#[cfg(target_os = "macos")]
pub use collector_mac::SystemCollector;

fn select_network_summary(
    adapters: &[NetworkAdapterSample],
    selected_luid: Option<u64>,
) -> (u64, u64, String, u64) {
    if let Some(luid) = selected_luid {
        return match adapters.iter().find(|a| a.luid == luid) {
            Some(a) => (
                a.rx_bytes_per_sec,
                a.tx_bytes_per_sec,
                a.name.clone(),
                a.link_speed_bps,
            ),
            None => (
                0,
                0,
                crate::i18n::strings()
                    .core
                    .net_adapter_disconnected
                    .to_owned(),
                0,
            ),
        };
    }
    let hw: Vec<&NetworkAdapterSample> = adapters.iter().filter(|a| a.is_hardware).collect();
    let active: Vec<&NetworkAdapterSample> = if hw.is_empty() {
        adapters.iter().collect()
    } else {
        hw
    };
    let mut rx = 0_u64;
    let mut tx = 0_u64;
    let mut total_link = 0_u64;
    for a in &active {
        rx = rx.saturating_add(a.rx_bytes_per_sec);
        tx = tx.saturating_add(a.tx_bytes_per_sec);
        total_link = total_link.saturating_add(a.link_speed_bps);
    }
    let label = match active.as_slice() {
        [] => String::new(),
        [only] => only.name.clone(),
        many => {
            let s = &crate::i18n::strings().core;
            format!(
                "{}{}{}",
                s.net_all_adapters_prefix,
                many.len(),
                s.net_all_adapters_suffix
            )
        }
    };
    (rx, tx, label, total_link)
}

pub fn list_listening_ports(processes: &[ProcessSample]) -> Result<Vec<ListeningPort>, CoreError> {
    ports::collect(&mut Vec::new(), processes)
}

#[inline(never)]
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[inline(never)]
pub fn decode_utf16_nul(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[inline(never)]
pub fn to_lowercase_unicode(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.to_lowercase()
}

/// Builds a binary Windows NLS collation sort key matching Windows Task Manager ordering:
/// English/Latin sorted case-insensitively `a-z`, digits sorted numerically, and Simplified
/// Chinese sorted by Pinyin `a-z` via `LCMapStringEx("zh-CN", LCMAP_SORTKEY | ...)`.
#[inline(never)]
pub fn locale_sort_key(s: &str) -> Vec<u8> {
    #[cfg(windows)]
    {
        windows_locale_sort_key(s)
    }
    #[cfg(target_os = "macos")]
    {
        macos::ffi::collation_sort_key(s)
    }
}

#[cfg(windows)]
fn windows_locale_sort_key(s: &str) -> Vec<u8> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Globalization::{LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE};
    use windows::core::w;

    const SORT_DIGITSASNUMBERS: u32 = 0x0000_0008;

    if s.is_empty() {
        return Vec::new();
    }
    let utf16: Vec<u16> = s.encode_utf16().collect();
    if utf16.is_empty() {
        return Vec::new();
    }
    let flags = LCMAP_SORTKEY | NORM_IGNORECASE.0 | SORT_DIGITSASNUMBERS;
    // SAFETY: With `LCMAP_SORTKEY`, `LCMapStringEx` queries the required sort-key byte count
    // when `lpdeststr` is `None`.
    let needed_bytes =
        unsafe { LCMapStringEx(w!("zh-CN"), flags, &utf16, None, None, None, LPARAM(0)) };
    if needed_bytes <= 0 {
        return to_lowercase_unicode(s).into_bytes();
    }
    let byte_len = needed_bytes as usize;
    // SAFETY: With `LCMAP_SORTKEY`, `LCMapStringEx` interprets `cchDest` in bytes while the
    // `windows` binding passes `slice.len()`. Allocate `byte_len` `u16` elements so both
    // `cchDest == byte_len` and the underlying buffer (`byte_len * 2` bytes) are sufficient.
    let mut wide_buf = vec![0u16; byte_len];
    // SAFETY: `utf16` is a valid NUL-terminated UTF-16 buffer and `wide_buf` has
    // at least `byte_len` UTF-16 elements as required for `LCMAP_SORTKEY` output.
    let written = unsafe {
        LCMapStringEx(
            w!("zh-CN"),
            flags,
            &utf16,
            Some(&mut wide_buf),
            None,
            None,
            LPARAM(0),
        )
    };
    if written <= 0 || (written as usize) > byte_len {
        return to_lowercase_unicode(s).into_bytes();
    }
    // SAFETY: `wide_buf` has `byte_len * 2` initialized bytes and `LCMapStringEx` wrote
    // `written` sort-key bytes at its start.
    let bytes =
        unsafe { std::slice::from_raw_parts(wide_buf.as_ptr().cast::<u8>(), written as usize) };
    bytes.to_vec()
}

#[cfg(all(test, windows))]
mod tests;

#[cfg(all(test, windows))]
mod telemetry_tests;
