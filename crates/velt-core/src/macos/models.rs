//! Shared data models extracted verbatim from the Windows core so Velt UI/state types stay identical.
#![allow(unused_imports, non_camel_case_types, dead_code)]
use std::fmt;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use crate::{CoreError, ProcessSample, ProcessKey};

// ---- models from disk_info.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
/// Stable per-device-instance identifier within a process lifetime.
pub struct DiskId(pub u64);

impl DiskId {
    pub fn from_instance_id(instance_id: &str) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in instance_id.bytes() {
            hash ^= u64::from(b.to_ascii_uppercase());
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        Self(hash)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Physical or virtual storage bus type reported by Windows `STORAGE_BUS_TYPE`.
pub enum StorageBus  {
    Nvme,
    Sata,
    Ata,
    Atapi,
    Sas,
    Scsi,
    Usb,
    Raid,
    Spaces,
    Virtual,
    FileBackedVirtual,
    Other(u32),
}

impl StorageBus {
    
}

impl StorageBus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Nvme => "NVMe",
            Self::Sata => "SATA",
            Self::Ata => "ATA",
            Self::Atapi => "ATAPI",
            Self::Sas => "SAS",
            Self::Scsi => "SCSI",
            Self::Usb => "USB",
            Self::Raid => "RAID",
            Self::Spaces => "Storage Spaces",
            Self::Virtual => "Virtual",
            Self::FileBackedVirtual => "Virtual (File)",
            Self::Other(_) => "—",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
/// PCIe link generation and lane width reported by the parent PCIe controller node.
pub struct PcieLink  {
    pub current_gen: Option<u8>,
    pub current_width: Option<u8>,
    pub max_gen: Option<u8>,
    pub max_width: Option<u8>,
}

impl PcieLink {
    pub const fn has_any(self) -> bool {
        self.current_gen.is_some()
            || self.current_width.is_some()
            || self.max_gen.is_some()
            || self.max_width.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
/// Physical link transfer mode for a disk.
pub enum TransferMode  {
    Pcie(PcieLink),
    SataGbps(f32),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Storage command standard version reported by the disk.
pub enum DiskStandard  {
    Nvme { major: u16, minor: u8, tertiary: u8 },
    Ata,
    Scsi,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
/// Optional feature flags probed from non-destructive storage descriptors.
pub struct DiskFeatures  {
    pub trim_enabled: Option<bool>,
    pub write_cache_supported: Option<bool>,
    pub write_cache_enabled: Option<bool>,
    pub volatile_write_cache_present: Option<bool>,
    pub ata_smart_supported: Option<bool>,
    pub ncq_supported: Option<bool>,
    pub ncq_depth: Option<u16>,
}

#[derive(Debug, Clone, PartialEq)]
/// Cached read-only metadata and capabilities for one physical disk.
pub struct DiskDetails  {
    pub id: DiskId,
    pub device_number: u32,
    /// Bitmask of mounted uppercase drive letters (`A` = bit 0 .. `Z` = bit 25).
    pub drive_letters: u32,
    pub model: Arc<str>,
    pub bus: StorageBus,
    pub is_virtio: bool,
    pub transfer_mode: Option<TransferMode>,
    pub standard: Option<DiskStandard>,
    pub features: DiskFeatures,
    pub capacity_bytes: Option<u64>,
}

impl DiskDetails {
    pub fn write_interface_label(&self, buf: &mut String) {
        buf.clear();
        if self.is_virtio {
            if matches!(self.bus, StorageBus::Scsi) {
                buf.push_str("VirtIO SCSI");
            } else if matches!(self.bus, StorageBus::Nvme) {
                buf.push_str("VirtIO NVMe");
            } else if matches!(self.bus, StorageBus::Other(_)) {
                buf.push_str("VirtIO");
            } else {
                buf.push_str(self.bus.label());
                buf.push_str(" (VirtIO)");
            }
        } else {
            buf.push_str(self.bus.label());
        }
    }
}

impl DiskDetails {
    pub fn write_transfer_mode(&self, buf: &mut String) {
        buf.clear();
        match self.transfer_mode {
            Some(TransferMode::Pcie(link)) if link.has_any() => {
                buf.push_str("PCIe");
                match (link.current_gen, link.current_width) {
                    (Some(g), Some(w)) => {
                        let _ = write!(buf, " {g}.0 x{w}");
                    }
                    (Some(g), None) => {
                        let _ = write!(buf, " {g}.0");
                    }
                    (None, Some(w)) => {
                        let _ = write!(buf, " x{w}");
                    }
                    (None, None) => {}
                }
                if let (Some(mg), Some(mw)) = (link.max_gen, link.max_width)
                    && (link.current_gen != Some(mg) || link.current_width != Some(mw))
                {
                    let _ = write!(buf, " (max {mg}.0 x{mw})");
                }
            }
            Some(TransferMode::SataGbps(gbps)) if gbps.is_finite() && gbps > 0.0 => {
                let _ = write!(buf, "SATA {gbps:.0} Gbps");
            }
            _ => buf.push('—'),
        }
    }
}

impl DiskDetails {
    pub fn write_standard(&self, buf: &mut String) {
        buf.clear();
        match self.standard {
            Some(DiskStandard::Nvme {
                major,
                minor,
                tertiary,
            }) => {
                if tertiary == 0 {
                    let _ = write!(buf, "NVM Express {major}.{minor}");
                } else {
                    let _ = write!(buf, "NVM Express {major}.{minor}.{tertiary}");
                }
            }
            Some(DiskStandard::Ata) => buf.push_str("ATA"),
            Some(DiskStandard::Scsi) => buf.push_str("SCSI"),
            Some(DiskStandard::Unknown) | None => buf.push('—'),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Snapshot of enumerated physical disks, sorted numerically by `device_number`.
pub struct DiskCatalog  {
    pub disks: Arc<[DiskDetails]>,
}

impl DiskCatalog {
    pub fn find_by_device_number(&self, device_number: u32) -> Option<&DiskDetails> {
        self.disks.iter().find(|d| d.device_number == device_number)
    }
}

impl DiskCatalog {
    pub fn drive_letters_for(&self, device_number: u32) -> u32 {
        self.find_by_device_number(device_number)
            .map_or(0, |d| d.drive_letters)
    }
}

impl Default for DiskCatalog {
    fn default() -> Self {
        Self {
            disks: Arc::from([]),
        }
    }
}

/// Returns `None` when `raw == 0`.
/// Decodes the NVMe Controller `VER` register (bytes 80..84) into `(major, minor, tertiary)`.
pub const fn decode_nvme_ver(raw: u32) -> Option<(u16, u8, u8)> {
    if raw == 0 {
        return None;
    }
    let major = (raw >> 16) as u16;
    let minor = ((raw >> 8) & 0xFF) as u8;
    let tertiary = (raw & 0xFF) as u8;
    Some((major, minor, tertiary))
}
/// Clears `buf` first and never allocates beyond existing capacity.
/// Formats a drive-letter bitmask (`A` = bit 0 .. `Z` = bit 25) into `buf` (e.g. `"C: D:"`).
pub fn format_drive_letters(mask: u32, buf: &mut String) {
    buf.clear();
    let mut first = true;
    for bit in 0..26u8 {
        if (mask & (1u32 << bit)) != 0 {
            if !first {
                buf.push(' ');
            }
            buf.push((b'A' + bit) as char);
            buf.push(':');
            first = false;
        }
    }
}
/// Converts a leading ASCII drive letter (`'A'..='Z'` or `'a'..='z'`) to its bitmask bit.
pub const fn drive_letter_bit(ch: char) -> u32 {
    if ch.is_ascii_alphabetic() {
        1u32 << (ch.to_ascii_uppercase() as u8 - b'A')
    } else {
        0
    }
}
/// (e.g. `"0 C:" -> Some(0)`, `"10 D:" -> Some(10)`, `"0" -> Some(0)`, `"_Total" -> None`).
/// Extracts the leading physical drive number from a PDH instance name
pub fn parse_disk_instance_number(instance: &str) -> Option<u32> {
    let trimmed = instance.trim_start();
    let digit_end = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digit_end == 0 {
        return None;
    }
    if digit_end < trimmed.len() && !trimmed.as_bytes()[digit_end].is_ascii_whitespace() {
        return None;
    }
    trimmed[..digit_end].parse::<u32>().ok()
}
/// Detects VirtIO storage devices honestly from vendor/product/model or PnP instance ID.
pub fn detect_virtio(vendor: &str, product: &str, pnp_id: &str) -> bool {
    let haystacks = [vendor, product, pnp_id];
    haystacks.iter().any(|s| {
        let upper = s.to_ascii_uppercase();
        upper.contains("VIRTIO")
            || upper.contains("VIOSTOR")
            || upper.contains("VIOSCSI")
            || upper.contains("RED HAT")
    })
}
// ---- models from smart.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Storage bus protocol reported by Windows storage property descriptors.
pub enum DiskBusProtocol  {
    Nvme,
    Sata,
    Usb,
    Scsi,
    Raid,
    Unknown,
}

impl DiskBusProtocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nvme => "NVMe",
            Self::Sata => "SATA",
            Self::Usb => "USB",
            Self::Scsi => "SCSI",
            Self::Raid => "RAID",
            Self::Unknown => crate::i18n::strings().common.unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Overall health / protection / degradation state for a physical drive query.
pub enum SmartHealthStatus  {
    Healthy,
    Warning,
    Critical,
    ProtectedSkipped,
    Sleeping,
    AccessDenied,
    Unavailable,
}

impl SmartHealthStatus {
    pub fn label(self) -> &'static str {
        let s = &crate::i18n::strings().core;
        match self {
            Self::Healthy => s.smart_healthy,
            Self::Warning => s.smart_warning,
            Self::Critical => s.smart_critical,
            Self::ProtectedSkipped => s.smart_protected_skipped,
            Self::Sleeping => s.smart_sleeping,
            Self::AccessDenied => s.smart_access_denied,
            Self::Unavailable => s.smart_unavailable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Result of a single-shot on-demand S.M.A.R.T. health query.
pub struct DiskSmartHealth  {
    pub drive_index: u32,
    pub model: String,
    pub protocol: DiskBusProtocol,
    pub status: SmartHealthStatus,
    pub status_detail: String,
    pub remaining_life_percent: Option<u8>,
    pub temperature_celsius: Option<i32>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub data_read_bytes: Option<u64>,
    pub data_written_bytes: Option<u64>,
    pub media_errors: Option<u64>,
}

/// Extracts the leading physical drive number from a PDH instance name (e.g. `"0 C:" -> Some(0)`).
pub fn parse_physical_drive_index(instance: &str) -> Option<u32> {
    let trimmed = instance.trim_start();
    let digit_end = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digit_end == 0 {
        return None;
    }
    if let Some(&next) = trimmed.as_bytes().get(digit_end)
        && !next.is_ascii_whitespace()
        && next != b':'
        && next != b'-'
    {
        return None;
    }
    trimmed[..digit_end].parse::<u32>().ok()
}
// ---- models from lock.rs ----
#[derive(Debug, Clone)]
pub struct FileLockerInfo  {
    pub pid: u32,
    pub create_time: i64,
    pub process_name: String,
    pub service_name: String,
    pub app_type: &'static str,
    pub matched_target: String,
}

// ---- models from peb.rs ----
#[derive(Debug, Clone, Default)]
pub struct ProcessEnvInfo  {
    pub command_line: String,
    pub current_directory: String,
    pub env_vars: Vec<(String, String)>,
    pub status_note: String,
}

// ---- models from ports.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PortProtocol  {
    Tcp,
    Udp,
}

#[derive(Debug, Clone)]
pub struct ListeningPort  {
    pub protocol: PortProtocol,
    pub local_addr: String,
    pub local_port: u16,
    pub pid: u32,
    pub process_name: String,
    pub state: &'static str,
}

// ---- models from service.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStatus  {
    Running,
    Stopped,
    Paused,
    StartPending,
    StopPending,
    Other(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStartType  {
    Auto,
    AutoDelayed,
    Manual,
    Disabled,
    Boot,
    System,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct ServiceInfo  {
    pub name: String,
    pub display_name: String,
    pub pid: Option<u32>,
    pub status: ServiceStatus,
    pub start_type: ServiceStartType,
    pub description: String,
}

// ---- models from session.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState  {
    Active,
    Connected,
    Disconnected,
    Idle,
    Listen,
    Other(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserSession  {
    pub session_id: u32,
    pub username: String,
    pub domain: String,
    pub session_name: String,
    pub state: SessionState,
    pub logon_time: i64,
}

impl UserSession {
    pub fn same_login(&self, other: &Self) -> bool {
        self.logon_time > 0
            && self.session_id == other.session_id
            && self.logon_time == other.logon_time
            && self.username == other.username
            && self.domain == other.domain
    }
}

// ---- models from startup.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupSource  {
    RegistryCurrentUser,
    RegistryLocalMachine,
    StartupFolder,
}

#[derive(Debug, Clone)]
pub struct StartupItem  {
    pub id: String,
    pub name: String,
    pub command: String,
    pub source: StartupSource,
    pub enabled: bool,
}

/// Formats a startup executable or script path, quoting it if it contains spaces.
pub fn format_startup_command(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        return trimmed.to_owned();
    }
    if trimmed.contains(' ') {
        format!("\"{trimmed}\"")
    } else {
        trimmed.to_owned()
    }
}
// ---- models from ifeo.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfeoRemoveOutcome  {
    Removed,
    Missing,
    Foreign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// What a successful read of the 64-bit Task Manager registration found.
pub enum IfeoRegistration  {
    Missing,
    CurrentVelt,
    Other,
}

#[derive(Debug)]
/// Registry changes distinguish a failed write from a failed read-back.
pub enum IfeoChangeError  {
    Write(CoreError),
    Verify(Option<CoreError>),
}

impl From<CoreError> for IfeoChangeError {
    fn from(error: CoreError) -> Self {
        Self::Write(error)
    }
}

impl std::fmt::Display for IfeoChangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Write(error) => write!(f, "IFEO write: {error}"),
            Self::Verify(Some(error)) => write!(f, "IFEO read-back: {error}"),
            Self::Verify(None) => f.write_str("IFEO read-back did not match the requested value"),
        }
    }
}

impl std::error::Error for IfeoChangeError {}

// ---- models from autostart_task.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Only Enabled/Disabled refer to a correctly configured task owned by this installation.
pub enum TaskStatus  {
    Missing,
    Enabled,
    Disabled,
    Foreign,
    InvalidConfiguration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Missing and Foreign never authorize deletion.
pub enum RemoveOutcome  {
    Removed,
    Missing,
    Foreign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Boundary at which a task operation failed; the original HRESULT is kept separately.
pub enum TaskQueryStage  {
    ValidatePath,
    ReadCurrentUser,
    InitializeCom,
    CreateService,
    ConnectService,
    OpenFolder,
    ReadTask,
    ReadDefinition,
    ReadBinding,
    ResolvePrincipal,
    ReadConfiguration,
    ResolveTrigger,
    ReadEnabled,
    WriteDefinition,
    RegisterTask,
    RepairSecurity,
    SetEnabled,
    RemoveTask,
}

impl TaskQueryStage {
    pub fn label(self) -> &'static str {
        let s = &crate::i18n::strings().core;
        match self {
            Self::ValidatePath => s.autostart_stage_validate_path,
            Self::ReadCurrentUser => s.autostart_stage_read_user,
            Self::InitializeCom | Self::CreateService | Self::ConnectService | Self::OpenFolder => {
                s.autostart_stage_connect_service
            }
            Self::ReadTask | Self::ReadDefinition | Self::ReadBinding => {
                s.autostart_stage_read_task
            }
            Self::ResolvePrincipal | Self::ResolveTrigger => s.autostart_stage_resolve_account,
            Self::ReadConfiguration | Self::ReadEnabled => s.autostart_stage_read_config,
            Self::WriteDefinition | Self::RegisterTask | Self::SetEnabled => {
                s.autostart_stage_save_config
            }
            Self::RepairSecurity => s.autostart_stage_repair_security,
            Self::RemoveTask => s.autostart_stage_remove_task,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Original Windows failure together with the operation that failed.
pub struct TaskQueryError  {
    pub stage: TaskQueryStage,
    pub code: HRESULT,
}

impl std::fmt::Display for TaskQueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = &crate::i18n::strings().core;
        write!(
            f,
            "{}{} (0x{:08X})",
            self.stage.label(),
            s.autostart_error_suffix,
            self.code.0 as u32
        )
    }
}

impl std::error::Error for TaskQueryError {}

// ---- models from process.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriorityClass  {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoPriority  {
    VeryLow = 0,
    Low = 1,
    Normal = 2,
    High = 3,
}

impl IoPriority {
    pub const fn from_raw(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::VeryLow),
            1 => Some(Self::Low),
            2 => Some(Self::Normal),
            3 => Some(Self::High),
            _ => None,
        }
    }
}

impl IoPriority {
    pub fn label(self) -> &'static str {
        let s = &crate::i18n::strings().core;
        match self {
            Self::VeryLow => s.io_prio_very_low,
            Self::Low => s.io_prio_low,
            Self::Normal => s.io_prio_normal,
            Self::High => s.io_prio_high,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessDetail  {
    pub pid: u32,
    pub exe_path: String,
    pub command_line: String,
    pub affinity_mask: usize,
    pub system_affinity_mask: usize,
    pub priority_class: PriorityClass,
    pub io_priority: Option<IoPriority>,
    pub memory_priority: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadState  {
    Initialized,
    Ready,
    Running,
    Standby,
    Terminated,
    Waiting,
    Transition,
    Unknown,
}

#[derive(Debug, Clone)]
pub struct ThreadInfo  {
    pub tid: u32,
    pub state: ThreadState,
    pub wait_reason: &'static str,
    pub priority: i32,
    pub base_priority: i32,
    pub kernel_time_100ns: u64,
    pub user_time_100ns: u64,
    pub start_address: usize,
    pub context_switches: u32,
}

#[derive(Debug, Clone)]
pub struct ModuleInfo  {
    pub name: String,
    pub path: String,
    pub base_addr: usize,
    pub size_bytes: u32,
}

#[derive(Debug, Clone)]
pub struct ProcessHandleItem  {
    pub kind: String,
    pub target: String,
    pub handle_value: usize,
    pub object_address: u64,
    pub object_type_index: u16,
}

pub fn format_aedebug_command(template: &str, pid: u32) -> Option<(String, String)> {
    let (exe, raw_args) = split_command_and_args(template)?;
    let mut args = String::with_capacity(raw_args.len() + 16);
    let mut rest = raw_args.as_str();
    let mut pid_substituted = false;
    while let Some(pos) = rest.find('%') {
        args.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let spec_len = if after.starts_with("ld") || after.starts_with("lu") {
            2
        } else if after.starts_with('d') || after.starts_with('u') || after.starts_with('p') {
            1
        } else {
            0
        };
        if spec_len > 0 {
            if !pid_substituted {
                args.push_str(&pid.to_string());
                pid_substituted = true;
            } else {
                args.push('0');
            }
            rest = &after[spec_len..];
        } else {
            args.push('%');
            rest = after;
        }
    }
    args.push_str(rest);
    if !pid_substituted {
        if !args.is_empty() {
            args.push(' ');
        }
        args.push_str(&pid.to_string());
    }
    Some((exe, args.trim().to_owned()))
}
#[cfg(test)]
pub fn classify_subprocess_role(cmd_line: &str) -> Option<&'static str> {
    classify_subprocess_role_kind(cmd_line).map(crate::semantic::SubprocessRole::label)
}
// ---- models from memory.rs ----
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryCleanMode  {
    Gentle,
    Deep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryCleanTargets  {
    pub working_sets: bool,
    pub low_priority_standby: bool,
    pub standby_list: bool,
    pub system_file_cache: bool,
    pub modified_page_list: bool,
    pub combine_pages: bool,
}

impl MemoryCleanTargets {
    pub const fn gentle() -> Self {
        Self {
            working_sets: true,
            low_priority_standby: true,
            standby_list: false,
            system_file_cache: false,
            modified_page_list: false,
            combine_pages: true,
        }
    }
}

impl MemoryCleanTargets {
    pub const fn deep() -> Self {
        Self {
            working_sets: true,
            low_priority_standby: false,
            standby_list: true,
            system_file_cache: true,
            modified_page_list: true,
            combine_pages: true,
        }
    }
}

impl MemoryCleanTargets {
    pub const fn from_mode(mode: MemoryCleanMode) -> Self {
        match mode {
            MemoryCleanMode::Gentle => Self::gentle(),
            MemoryCleanMode::Deep => Self::deep(),
        }
    }
}

impl Default for MemoryCleanTargets {
    fn default() -> Self {
        Self::gentle()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryOverview  {
    pub phys_total_bytes: u64,
    pub phys_avail_bytes: u64,
    pub phys_used_bytes: u64,
    pub commit_total_bytes: u64,
    pub commit_limit_bytes: u64,
    /// System cache including the system working set; overlaps physical used/available memory.
    pub system_cache_bytes: u64,
    pub kernel_paged_bytes: u64,
    pub kernel_nonpaged_bytes: u64,
    pub compressed_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
/// Status of compressed memory telemetry so UI never mislabels query failures as "Disabled".
pub enum MemoryCompressionStatus  {
    #[default]
    Unavailable,
    PermissionDenied,
    Measured(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryCleanLogEntry  {
    pub timestamp_unix: u64,
    pub trigger: &'static str,
    pub before_pct: u8,
    pub after_pct: u8,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryCleanReport  {
    pub mode: MemoryCleanMode,
    pub before_used: u64,
    pub after_used: u64,
    pub freed_bytes: u64,
    pub before_pct: u8,
    pub after_pct: u8,
    pub elevated_needed: bool,
    pub message: String,
}

/// zero values are not mistaken for a verified 0 B store.
/// `private_working_set` reports 0. Returns `None` when both counters are 0 so permission-hidden
/// (`MemCompression` or `Memory Compression`), falling back to `working_set_size` when
/// Extracts compressed memory bytes from the Windows memory compression pseudo-process
pub fn compressed_from_processes(processes: &[crate::ProcessSample]) -> Option<u64> {
    processes
        .iter()
        .find(|p| {
            let name = p.name.trim();
            name.eq_ignore_ascii_case("MemCompression")
                || name.eq_ignore_ascii_case("Memory Compression")
        })
        .and_then(|p| {
            if p.private_working_set > 0 {
                Some(p.private_working_set)
            } else if p.working_set_size > 0 {
                Some(p.working_set_size)
            } else {
                None
            }
        })
}
/// Preserves an explicit `Some(0)` from the kernel store without falling back.
/// Arbitrates kernel store compression size over the `MemCompression` process fallback.
pub const fn choose_compressed_bytes(
    store_bytes: Option<u64>,
    process_bytes: Option<u64>,
) -> Option<u64> {
    match store_bytes {
        Some(v) => Some(v),
        None => process_bytes,
    }
}
// ---- models from updater.rs ----
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo  {
    pub tag_name: String,
    pub html_url: String,
    pub body_summary: String,
    pub download_url: Option<String>,
    pub sha256sums_url: Option<String>,
    pub asset_size_bytes: Option<u64>,
    pub published_at: Option<String>,
    pub prerelease: Option<bool>,
    pub is_newer: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer  {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

pub fn parse_semver(version: &str) -> Option<SemVer> {
    let trimmed = version.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
    })
}
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (channel_version(current), channel_version(candidate)) {
        (Some((cur, preview)), Some((cand, false))) => cand > cur || (preview && cand == cur),
        _ => false,
    }
}
// ---- models from wait_chain.rs ----
#[derive(Debug, Clone)]
pub struct WaitChainNode  {
    pub tid: u32,
    pub object_type: &'static str,
    pub object_status: &'static str,
    pub object_name: String,
    pub is_deadlock: bool,
}

#[derive(Debug, Clone)]
/// Query coverage distinguishes a clean observation from an incomplete result.
pub struct WaitChainReport  {
    pub key: ProcessKey,
    pub queried_threads: usize,
    pub failed_threads: usize,
    pub skipped_threads: usize,
    pub is_deadlock: bool,
    pub nodes: Vec<WaitChainNode>,
    pub summary: String,
}

// ---- models from trust.rs ----
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureStatus  {
    Verified,
    Unsigned,
    Invalid(String),
    Unknown,
}

#[derive(Debug, Clone)]
pub struct TrustReport  {
    pub status: SignatureStatus,
    pub signer: Option<String>,
    pub path_anomaly: Option<String>,
}

pub fn virustotal_file_url(sha256: &str) -> String {
    format!("https://www.virustotal.com/gui/file/{sha256}")
}
// ---- models from icon.rs ----
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconPixels  {
    pub width: u32,
    pub height: u32,
    /// 32-bit RGBA pixels (R, G, B, A), top-down, length = width * height * 4.
    pub rgba: Vec<u8>,
}

// ---- models from cpu.rs ----
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
/// Identifies which counter backend produced the current CPU utilization reading.
pub enum CpuSource  {
    #[default]
    Pending,
    PdhUtility,
    PdhTime,
    NtFallback,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
/// Result of a single CPU telemetry sample.
pub struct CpuSample  {
    pub percent: Option<f32>,
    /// Time-basis total CPU utilization (`% Processor Time` or NT fallback), matching
    /// per-process and kernel CPU basis even when `percent` uses `% Processor Utility`.
    pub time_percent: Option<f32>,
    pub live_mhz: u32,
    /// True only when `live_mhz` came from a verified dynamic execution-basis frequency source
    /// (per-core/total PDH `% Processor Performance` or PPM distribution); false when it fell
    /// back to OS-reported nominal/policy frequency (`Processor Frequency` / `CurrentMhz`),
    /// static registry `base_mhz`, or is unavailable.
    pub cpu_mhz_is_live: bool,
    pub source: CpuSource,
}


#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HRESULT(pub i32);

pub type TaskResult<T> = std::result::Result<T, TaskQueryError>;

pub fn startup_name_from_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let p = Path::new(trimmed);
    p.file_stem()
        .or_else(|| p.file_name())
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("StartupApp")
        .to_owned()
}

pub(crate) fn split_command_and_args(input: &str) -> Option<(String, String)> {
    let s = input.trim_start();
    if s.is_empty() { return None; }
    if let Some(rest) = s.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].to_string();
        let args = rest[end + 1..].trim().to_string();
        return Some((exe, args));
    }
    let mut parts = s.splitn(2, char::is_whitespace);
    let exe = parts.next()?.to_string();
    let args = parts.next().unwrap_or("").trim().to_string();
    Some((exe, args))
}

pub fn classify_subprocess_role_kind(cmd_line: &str) -> Option<crate::semantic::SubprocessRole> {
    use crate::semantic::SubprocessRole;
    let lower = cmd_line.to_ascii_lowercase();
    let idx = lower.find("--type=")?;
    let rest = &lower[idx + "--type=".len()..];
    let proc_type = rest.split(|c: char| c.is_whitespace() || c == '"' || c == '\'').next().unwrap_or("");
    match proc_type {
        "gpu-process" => Some(SubprocessRole::GpuProcess),
        "renderer" => Some(SubprocessRole::Renderer),
        "utility" => {
            if lower.contains("network.mojom.networkservice") { Some(SubprocessRole::NetworkService) }
            else if lower.contains("audio.mojom.audioservice") { Some(SubprocessRole::AudioService) }
            else if lower.contains("storage.mojom.storageservice") { Some(SubprocessRole::StorageService) }
            else { Some(SubprocessRole::Utility) }
        }
        "crashpad-handler" => Some(SubprocessRole::Crashpad),
        "ppapi" => Some(SubprocessRole::Plugin),
        "extension" => Some(SubprocessRole::Extension),
        "zygote" => Some(SubprocessRole::Zygote),
        "broker" => Some(SubprocessRole::Broker),
        _ => None,
    }
}

fn channel_version(v: &str) -> Option<((u64, u64, u64), bool)> {
    let s = v.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut p = core.split('.');
    let maj = p.next()?.parse().ok()?;
    let min = p.next().unwrap_or("0").parse().ok()?;
    let patch = p.next().unwrap_or("0").parse().ok()?;
    let preview = s.contains('-');
    Some(((maj, min, patch), preview))
}
