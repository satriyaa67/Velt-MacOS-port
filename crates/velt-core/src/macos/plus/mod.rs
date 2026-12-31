//! Velt+ privileged system inspection, control, and IPC primitives on macOS.
//!
//! Public types and dispatch semantics match the upstream Velt+ API so the frontend
//! remains unchanged. Windows-specific facilities (Named Pipes, NT pool tags, ETW kernel
//! logger, DPAPI, PPL tokens, PawnIO, ADL2/IGCL) are mapped to native macOS equivalents
//! (`launchd` + Unix domain sockets, XNU zones via `zprint`, loaded kexts via `kmutil`,
//! `libproc`/`proc_pidinfo`/`proc_pid_rusage` sampling, Keychain + CommonCrypto, IOKit HID
//! sensors, Security.framework code signing). Capabilities that do not exist on macOS
//! report honest errors rather than fabricating success.

pub(crate) mod codes {
    #![allow(dead_code)]
    pub const ERROR_FILE_NOT_FOUND: u32 = 2;
    pub const ERROR_NOT_FOUND: u32 = 1168;
    pub const ERROR_ACCESS_DENIED: u32 = 5;
    pub const ERROR_INVALID_HANDLE: u32 = 6;
    pub const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
    pub const ERROR_INVALID_DATA: u32 = 13;
    pub const ERROR_NOT_SUPPORTED: u32 = 50;
    pub const ERROR_INVALID_PARAMETER: u32 = 87;
    pub const ERROR_BROKEN_PIPE: u32 = 109;
    pub const ERROR_SEM_TIMEOUT: u32 = 121;
    pub const ERROR_PIPE_BUSY: u32 = 231;
    pub const ERROR_OPERATION_ABORTED: u32 = 995;
    pub const ERROR_CANCELLED: u32 = 1223;
    pub const ERROR_TIMEOUT: u32 = 1460;
}

pub mod away_alerts;
pub mod etw_diag;
pub mod ipc;
pub mod kernel_audit;
pub mod memory_list;
pub mod process_power;
pub mod sensors;

pub use away_alerts::{
    AlertEngine, AlertNotification, AlertRule, AlertRuleKind, AlertSeverity, AlertTelemetrySample,
    PostAlertAction, TriggeredAlert, WebhookConfig, WebhookDeliveryResult, WebhookPreset,
    decode_hex, dpapi_protect, dpapi_unprotect, encode_hex, execute_post_alert_action,
    format_webhook_payload, query_idle_duration_ms, send_webhook_notification,
};

pub use etw_diag::{
    DEFAULT_WATCHDOG_TIMEOUT_MS, DriverLatencyEntry, EtwDiagSnapshot, ProcessEtwActivity,
    ProcessLifecycleEvent, flags as etw_diag_flags, snapshot_etw_diag, start_etw_diag,
    stop_etw_diag,
};

pub use ipc::{
    PLUS_PIPE_NAME, PLUS_PROTOCOL_VERSION, PLUS_READONLY_PIPE_NAME, PipeAccessMode, PlusClient,
    PlusPipeServer, PlusRequest, PlusResponse, capture_service_build_fingerprint,
    current_executable_fingerprint, dispatch_request, executable_fingerprint,
};
pub use kernel_audit::{
    BigPoolEntry, KernelDriverInfo, PoolTagDelta, PoolTagInfo, compute_pool_tag_deltas,
    enumerate_kernel_drivers, query_big_pools, query_pool_tags,
};
pub use memory_list::{MemoryListCommand, execute_memory_list_command};
pub use process_power::{
    ElevatedIdentity, ProcessPrivilegeInfo, ProcessProtectionInfo, ProtectionSigner,
    ProtectionType, SystemHandleEntry, close_remote_handle, enumerate_system_handles,
    launch_as_identity, list_process_privileges, list_process_privileges_for_instance,
    query_process_create_time, query_process_protection, query_process_protection_for_instance,
    set_process_privilege, set_process_privilege_for_instance,
};
pub use sensors::{
    GpuSensorSummary, GpuSensorVendor, HardwareSensorSnapshot, PAWNIO_RELEASE_VERSION,
    PAWNIO_SETUP_SHA256, PAWNIO_SETUP_URL, PAWNIO_UNINSTALLER_PATH, PawnIoStatus,
    VendorGpuSensorReading, VerifiedPawnIoInstaller, download_verified_pawnio_setup,
    matching_vendor_gpu_for_adapter, pawnio_uninstaller_path, probe_pawnio_status,
    query_amd_adl2_sensors, query_hardware_sensors, query_intel_igcl_sensors,
};
