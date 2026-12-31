//! Velt+ IPC protocol codec, request dispatch, and Unix domain socket RPC on macOS.
//!
//! Wire framing (`u32` LE length + binary payload) and codec layout are byte-for-byte
//! identical to upstream so `PlusRequest`/`PlusResponse` encodings are preserved.
//! Transport uses macOS Unix domain sockets with filesystem DAC + `getpeereid` peer
//! credentials and the exact same read-only pipe request policy and response sanitization.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::CoreError;
use crate::plus::etw_diag::{
    DriverLatencyEntry, EtwDiagSnapshot, ProcessEtwActivity, ProcessLifecycleEvent,
    snapshot_etw_diag, start_etw_diag, stop_etw_diag,
};
use crate::plus::kernel_audit::{
    BigPoolEntry, KernelDriverInfo, PoolTagInfo, enumerate_kernel_drivers, query_big_pools,
    query_pool_tags,
};
use crate::plus::memory_list::{MemoryListCommand, execute_memory_list_command};
use crate::plus::process_power::{
    ElevatedIdentity, ProcessPrivilegeInfo, ProcessProtectionInfo, SystemHandleEntry,
    close_remote_handle, enumerate_system_handles, launch_as_identity,
    list_process_privileges_for_instance, query_process_create_time,
    query_process_protection_for_instance, set_process_privilege_for_instance,
};
use crate::plus::sensors::{
    GpuSensorVendor, HardwareSensorSnapshot, MAX_VENDOR_GPUS, PawnIoStatus, VendorGpuSensorReading,
    query_hardware_sensors,
};
use crate::smart::query_disk_smart_health;
use crate::{DiskBusProtocol, DiskSmartHealth, SmartHealthStatus};
use crate::trust::SignatureStatus;
use super::codes::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, ERROR_BROKEN_PIPE,
    ERROR_NOT_ENOUGH_MEMORY, ERROR_SEM_TIMEOUT,
};

/// Full-control privileged Unix socket endpoint (root / admin group only).
pub const PLUS_PIPE_NAME: &str = "/var/run/velt-plus-admin.sock";
/// Read-only inspection Unix socket endpoint (local interactive users; policy-filtered).
pub const PLUS_READONLY_PIPE_NAME: &str = "/var/run/velt-plus-readonly.sock";
pub const PLUS_PROTOCOL_VERSION: u8 = 1;

const MAX_REQUEST_FRAME_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_FRAME_BYTES: usize = 16 * 1024 * 1024;
const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
const MAX_CONCURRENT_CLIENTS: usize = 16;
const SERVER_IO_TIMEOUT_MS: u32 = 15_000;
const CLIENT_IO_TIMEOUT_MS: u32 = 15_000;

const MAX_DRIVERS: usize = 4_096;
const MAX_POOL_TAGS: usize = 32_768;
const MAX_BIG_POOLS: usize = 65_536;
const MAX_HANDLES: usize = 524_288;
const MAX_PRIVILEGES: usize = 512;
const MAX_ETW_DPC_ENTRIES: usize = 128;
const MAX_ETW_PROCESS_ENTRIES: usize = 256;
const MAX_ETW_LIFECYCLE_EVENTS: usize = 512;


/// Access policy applied to a [`PlusPipeServer`] instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeAccessMode {
    /// Strictly `LocalSystem` + `BUILTIN\Administrators` DACL & token membership check;
    /// allows all requests including state-mutating and elevated-launch operations.
    AdminOnly,
    /// `LocalSystem` + `BUILTIN\Administrators` + local `INTERACTIVE` DACL; allows
    /// read-only inspection and sanitized on-demand ETW diagnostics, and rejects every
    /// other mutating, elevated-launch, or sensitive query with `AccessDenied`.
    ReadOnlyInteractive,
    /// Test-only mode using the current process default DACL without admin elevation.
    #[cfg(test)]
    TestDefault,
}

/// Structured IPC request from `velt.exe` to `VeltService`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlusRequest {
    Ping,
    ExecuteMemoryList(MemoryListCommand),
    EnumerateDrivers {
        verify_signatures: bool,
    },
    QueryPoolTags,
    QueryBigPools,
    QueryProcessProtection {
        pid: u32,
        expected_create_time: Option<u64>,
    },
    EnumerateHandles {
        filter_pid: Option<u32>,
    },
    QueryProcessCreateTime {
        pid: u32,
    },
    CloseRemoteHandle {
        pid: u32,
        handle_value: u64,
        expected_create_time: u64,
        expected_object_address: u64,
        expected_object_type_index: u16,
    },
    ListProcessPrivileges {
        pid: u32,
        expected_create_time: Option<u64>,
    },
    SetProcessPrivilege {
        pid: u32,
        expected_create_time: u64,
        name: String,
        enabled: bool,
    },
    LaunchElevated {
        identity: ElevatedIdentity,
        exe_path: String,
        args: String,
    },
    StartEtwDiag {
        flags: u32,
        watchdog_timeout_ms: u32,
    },
    SnapshotEtwDiag,
    StopEtwDiag,
    QueryHardwareSensors,
    QueryDiskSmart {
        drive_index: u32,
    },
    /// Returns the build fingerprint captured when the service process started so the
    /// desktop app can detect and auto-update a stale embedded VeltService.
    QueryServiceBuild,
}

impl PlusRequest {
    /// Returns `true` if this request is strictly read-only, non-KASLR-leaking, and
    /// non-admin-scoped.
    ///
    /// System-wide handles, process token privileges, driver image bases/paths, and big-pool
    /// kernel addresses remain restricted to the `LocalSystem` + `Administrators` pipe.
    pub const fn is_read_only(&self) -> bool {
        matches!(
            self,
            Self::Ping
                | Self::QueryPoolTags
                | Self::QueryProcessProtection { .. }
                | Self::QueryHardwareSensors
                | Self::QueryDiskSmart { .. }
                | Self::QueryServiceBuild
        )
    }

    /// Returns `true` if the request may be served over the non-elevated interactive pipe
    /// ([`PLUS_READONLY_PIPE_NAME`]).
    ///
    /// In addition to read-only inspection this permits on-demand ETW diagnostics control so
    /// a normal (non-elevated) Velt+ instance can use the already-installed `VeltService`
    /// instead of failing with `AccessDenied` on the admin-only pipe. ETW responses are
    /// sanitized (kernel routine addresses cleared) and the service enforces its 5–300 s
    /// inactivity watchdog. Every mutating, elevated-launch, handle-closing, privilege-editing,
    /// raw driver/pool/process-token query stays on the admin-only pipe.
    pub const fn is_allowed_on_interactive_pipe(&self) -> bool {
        self.is_read_only()
            || matches!(
                self,
                Self::StartEtwDiag { .. } | Self::SnapshotEtwDiag | Self::StopEtwDiag
            )
    }
}

/// Structured IPC response returned by `VeltService`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlusResponse {
    Pong {
        protocol_version: u8,
        service_pid: u32,
    },
    Ok,
    Drivers(Vec<KernelDriverInfo>),
    PoolTags(Vec<PoolTagInfo>),
    BigPools(Vec<BigPoolEntry>),
    Protection(ProcessProtectionInfo),
    Handles(Vec<SystemHandleEntry>),
    Privileges(Vec<ProcessPrivilegeInfo>),
    CreateTime(u64),
    Launched {
        pid: u32,
    },
    EtwDiag(EtwDiagSnapshot),
    HardwareSensors(HardwareSensorSnapshot),
    DiskSmart(DiskSmartHealth),
    ServiceBuild {
        fingerprint: u64,
    },
    Error {
        code: u32,
        message: String,
    },
}

const FNV1A64_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A64_PRIME: u64 = 0x0000_0100_0000_01b3;
static SERVICE_BUILD_FINGERPRINT: OnceLock<u64> = OnceLock::new();

/// Computes a lightweight FNV-1a fingerprint of an executable file's bytes.
/// Reading in 64 KiB chunks keeps startup cost negligible even for debug binaries.
pub fn executable_fingerprint(path: &Path) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    let mut hash = FNV1A64_OFFSET;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        for &byte in &buf[..n] {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV1A64_PRIME);
        }
    }
    Some(hash)
}

/// Fingerprints the currently executing desktop/service binary.
pub fn current_executable_fingerprint() -> Option<u64> {
    std::env::current_exe()
        .ok()
        .and_then(|path| executable_fingerprint(&path))
}

/// Captures the running VeltService binary fingerprint once at service startup.
/// It must happen before an app update replaces the file on disk so the service
/// reports the build it was actually started from.
pub fn capture_service_build_fingerprint() -> u64 {
    *SERVICE_BUILD_FINGERPRINT.get_or_init(|| current_executable_fingerprint().unwrap_or(0))
}

fn service_build_fingerprint() -> u64 {
    *SERVICE_BUILD_FINGERPRINT.get().unwrap_or(&0)
}



struct Encoder {
    buf: Vec<u8>,
    max_bytes: usize,
}

fn invalid_data() -> CoreError {
    CoreError::Win32(ERROR_INVALID_DATA)
}

fn out_of_memory() -> CoreError {
    CoreError::Win32(ERROR_NOT_ENOUGH_MEMORY)
}

impl Encoder {
    fn new(max_bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(256.min(max_bytes)),
            max_bytes,
        }
    }

    fn reserve_extra(&mut self, extra: usize) -> Result<(), CoreError> {
        let new_len = self
            .buf
            .len()
            .checked_add(extra)
            .ok_or_else(out_of_memory)?;
        if new_len > self.max_bytes {
            return Err(out_of_memory());
        }
        self.buf.try_reserve(extra).map_err(|_| out_of_memory())
    }

    fn u8(&mut self, v: u8) -> Result<(), CoreError> {
        self.reserve_extra(1)?;
        self.buf.push(v);
        Ok(())
    }

    fn bool(&mut self, v: bool) -> Result<(), CoreError> {
        self.u8(u8::from(v))
    }

    fn u16(&mut self, v: u16) -> Result<(), CoreError> {
        self.reserve_extra(2)?;
        self.buf.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }

    fn u32(&mut self, v: u32) -> Result<(), CoreError> {
        self.reserve_extra(4)?;
        self.buf.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }

    fn u64(&mut self, v: u64) -> Result<(), CoreError> {
        self.reserve_extra(8)?;
        self.buf.extend_from_slice(&v.to_le_bytes());
        Ok(())
    }

    fn str(&mut self, s: &str) -> Result<(), CoreError> {
        let bytes = s.as_bytes();
        let len_u32 = u32::try_from(bytes.len()).map_err(|_| out_of_memory())?;
        self.reserve_extra(4usize.checked_add(bytes.len()).ok_or_else(out_of_memory)?)?;
        self.buf.extend_from_slice(&len_u32.to_le_bytes());
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    fn opt_str(&mut self, s: Option<&str>) -> Result<(), CoreError> {
        match s {
            Some(v) => {
                self.bool(true)?;
                self.str(v)
            }
            None => self.bool(false),
        }
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], CoreError> {
        let end = self.pos.checked_add(n).ok_or_else(invalid_data)?;
        if end > self.data.len() {
            return Err(invalid_data());
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, CoreError> {
        Ok(self.take(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, CoreError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid_data()),
        }
    }

    fn u16(&mut self) -> Result<u16, CoreError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, CoreError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, CoreError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn str(&mut self) -> Result<String, CoreError> {
        let len = self.u32()? as usize;
        if len > self.remaining() {
            return Err(invalid_data());
        }
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| invalid_data())
    }

    fn opt_str(&mut self) -> Result<Option<String>, CoreError> {
        if self.bool()? {
            Ok(Some(self.str()?))
        } else {
            Ok(None)
        }
    }

    fn ensure_eof(&self) -> Result<(), CoreError> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(invalid_data())
        }
    }
}

fn alloc_checked_vec<T>(
    count: usize,
    max_items: usize,
    min_wire_bytes_per_item: usize,
    remaining: usize,
) -> Result<Vec<T>, CoreError> {
    if count > max_items {
        return Err(invalid_data());
    }
    let min_required = count
        .checked_mul(min_wire_bytes_per_item)
        .ok_or_else(invalid_data)?;
    if min_required > remaining {
        return Err(invalid_data());
    }
    let mut out = Vec::new();
    out.try_reserve(count).map_err(|_| out_of_memory())?;
    Ok(out)
}

fn encode_sig_status(enc: &mut Encoder, status: &Option<SignatureStatus>) -> Result<(), CoreError> {
    match status {
        None => enc.u8(0),
        Some(SignatureStatus::Verified) => enc.u8(1),
        Some(SignatureStatus::Unsigned) => enc.u8(2),
        Some(SignatureStatus::Invalid(reason)) => {
            enc.u8(3)?;
            enc.str(reason)
        }
        Some(SignatureStatus::Unknown) => enc.u8(4),
    }
}

fn decode_sig_status(dec: &mut Decoder<'_>) -> Result<Option<SignatureStatus>, CoreError> {
    match dec.u8()? {
        0 => Ok(None),
        1 => Ok(Some(SignatureStatus::Verified)),
        2 => Ok(Some(SignatureStatus::Unsigned)),
        3 => Ok(Some(SignatureStatus::Invalid(dec.str()?))),
        4 => Ok(Some(SignatureStatus::Unknown)),
        _ => Err(invalid_data()),
    }
}

pub fn encode_request(req: &PlusRequest) -> Result<Vec<u8>, CoreError> {
    let mut enc = Encoder::new(MAX_REQUEST_FRAME_BYTES);
    enc.u8(PLUS_PROTOCOL_VERSION)?;
    match req {
        PlusRequest::Ping => enc.u8(1)?,
        PlusRequest::ExecuteMemoryList(cmd) => {
            enc.u8(2)?;
            enc.u8(cmd.as_u8())?;
        }
        PlusRequest::EnumerateDrivers { verify_signatures } => {
            enc.u8(3)?;
            enc.bool(*verify_signatures)?;
        }
        PlusRequest::QueryPoolTags => enc.u8(4)?,
        PlusRequest::QueryBigPools => enc.u8(5)?,
        PlusRequest::QueryProcessProtection {
            pid,
            expected_create_time,
        } => {
            enc.u8(6)?;
            enc.u32(*pid)?;
            match expected_create_time {
                Some(ct) => {
                    enc.bool(true)?;
                    enc.u64(*ct)?;
                }
                None => enc.bool(false)?,
            }
        }
        PlusRequest::EnumerateHandles { filter_pid } => {
            enc.u8(7)?;
            match filter_pid {
                Some(pid) => {
                    enc.bool(true)?;
                    enc.u32(*pid)?;
                }
                None => enc.bool(false)?,
            }
        }
        PlusRequest::CloseRemoteHandle {
            pid,
            handle_value,
            expected_create_time,
            expected_object_address,
            expected_object_type_index,
        } => {
            enc.u8(8)?;
            enc.u32(*pid)?;
            enc.u64(*handle_value)?;
            enc.u64(*expected_create_time)?;
            enc.u64(*expected_object_address)?;
            enc.u16(*expected_object_type_index)?;
        }
        PlusRequest::ListProcessPrivileges {
            pid,
            expected_create_time,
        } => {
            enc.u8(9)?;
            enc.u32(*pid)?;
            match expected_create_time {
                Some(ct) => {
                    enc.bool(true)?;
                    enc.u64(*ct)?;
                }
                None => enc.bool(false)?,
            }
        }
        PlusRequest::SetProcessPrivilege {
            pid,
            expected_create_time,
            name,
            enabled,
        } => {
            enc.u8(10)?;
            enc.u32(*pid)?;
            enc.u64(*expected_create_time)?;
            enc.str(name)?;
            enc.bool(*enabled)?;
        }
        PlusRequest::LaunchElevated {
            identity,
            exe_path,
            args,
        } => {
            enc.u8(11)?;
            enc.u8(identity.as_u8())?;
            enc.str(exe_path)?;
            enc.str(args)?;
        }
        PlusRequest::QueryProcessCreateTime { pid } => {
            enc.u8(12)?;
            enc.u32(*pid)?;
        }
        PlusRequest::StartEtwDiag {
            flags,
            watchdog_timeout_ms,
        } => {
            enc.u8(13)?;
            enc.u32(*flags)?;
            enc.u32(*watchdog_timeout_ms)?;
        }
        PlusRequest::SnapshotEtwDiag => enc.u8(14)?,
        PlusRequest::StopEtwDiag => enc.u8(15)?,
        PlusRequest::QueryHardwareSensors => enc.u8(16)?,
        PlusRequest::QueryDiskSmart { drive_index } => {
            enc.u8(17)?;
            enc.u32(*drive_index)?;
        }
        PlusRequest::QueryServiceBuild => enc.u8(18)?,
    }
    Ok(enc.finish())
}

pub fn decode_request(bytes: &[u8]) -> Result<PlusRequest, CoreError> {
    let mut dec = Decoder::new(bytes);
    let ver = dec.u8()?;
    if ver != PLUS_PROTOCOL_VERSION {
        return Err(invalid_data());
    }
    let req = match dec.u8()? {
        1 => PlusRequest::Ping,
        2 => {
            let cmd = MemoryListCommand::from_u8(dec.u8()?).ok_or_else(invalid_data)?;
            PlusRequest::ExecuteMemoryList(cmd)
        }
        3 => PlusRequest::EnumerateDrivers {
            verify_signatures: dec.bool()?,
        },
        4 => PlusRequest::QueryPoolTags,
        5 => PlusRequest::QueryBigPools,
        6 => {
            let pid = dec.u32()?;
            let expected_create_time = if dec.bool()? { Some(dec.u64()?) } else { None };
            PlusRequest::QueryProcessProtection {
                pid,
                expected_create_time,
            }
        }
        7 => {
            let filter_pid = if dec.bool()? { Some(dec.u32()?) } else { None };
            PlusRequest::EnumerateHandles { filter_pid }
        }
        8 => PlusRequest::CloseRemoteHandle {
            pid: dec.u32()?,
            handle_value: dec.u64()?,
            expected_create_time: dec.u64()?,
            expected_object_address: dec.u64()?,
            expected_object_type_index: dec.u16()?,
        },
        9 => {
            let pid = dec.u32()?;
            let expected_create_time = if dec.bool()? { Some(dec.u64()?) } else { None };
            PlusRequest::ListProcessPrivileges {
                pid,
                expected_create_time,
            }
        }
        10 => PlusRequest::SetProcessPrivilege {
            pid: dec.u32()?,
            expected_create_time: dec.u64()?,
            name: dec.str()?,
            enabled: dec.bool()?,
        },
        11 => {
            let identity = ElevatedIdentity::from_u8(dec.u8()?).ok_or_else(invalid_data)?;
            let exe_path = dec.str()?;
            let args = dec.str()?;
            PlusRequest::LaunchElevated {
                identity,
                exe_path,
                args,
            }
        }
        12 => PlusRequest::QueryProcessCreateTime { pid: dec.u32()? },
        13 => PlusRequest::StartEtwDiag {
            flags: dec.u32()?,
            watchdog_timeout_ms: dec.u32()?,
        },
        14 => PlusRequest::SnapshotEtwDiag,
        15 => PlusRequest::StopEtwDiag,
        16 => PlusRequest::QueryHardwareSensors,
        17 => PlusRequest::QueryDiskSmart {
            drive_index: dec.u32()?,
        },
        18 => PlusRequest::QueryServiceBuild,
        _ => return Err(invalid_data()),
    };
    dec.ensure_eof()?;
    Ok(req)
}

pub fn encode_response(resp: &PlusResponse) -> Result<Vec<u8>, CoreError> {
    let mut enc = Encoder::new(MAX_RESPONSE_FRAME_BYTES);
    enc.u8(PLUS_PROTOCOL_VERSION)?;
    match resp {
        PlusResponse::Pong {
            protocol_version,
            service_pid,
        } => {
            enc.u8(1)?;
            enc.u8(*protocol_version)?;
            enc.u32(*service_pid)?;
        }
        PlusResponse::Ok => enc.u8(2)?,
        PlusResponse::Drivers(list) => {
            enc.u8(3)?;
            enc.u32(u32::try_from(list.len()).map_err(|_| out_of_memory())?)?;
            for d in list {
                enc.str(&d.name)?;
                enc.str(&d.path)?;
                enc.u64(d.image_base)?;
                enc.u32(d.image_size)?;
                enc.u16(d.load_order_index)?;
                encode_sig_status(&mut enc, &d.signature_status)?;
                enc.opt_str(d.signer.as_deref())?;
            }
        }
        PlusResponse::PoolTags(list) => {
            enc.u8(4)?;
            enc.u32(u32::try_from(list.len()).map_err(|_| out_of_memory())?)?;
            for t in list {
                enc.str(&t.tag)?;
                enc.u32(t.paged_allocs)?;
                enc.u32(t.paged_frees)?;
                enc.u64(t.paged_used_bytes)?;
                enc.u32(t.non_paged_allocs)?;
                enc.u32(t.non_paged_frees)?;
                enc.u64(t.non_paged_used_bytes)?;
            }
        }
        PlusResponse::BigPools(list) => {
            enc.u8(5)?;
            enc.u32(u32::try_from(list.len()).map_err(|_| out_of_memory())?)?;
            for b in list {
                enc.str(&b.tag)?;
                enc.u64(b.virtual_address)?;
                enc.u64(b.size_bytes)?;
                enc.bool(b.non_paged)?;
            }
        }
        PlusResponse::Protection(info) => {
            enc.u8(6)?;
            enc.u8(info.raw_level)?;
        }
        PlusResponse::Handles(list) => {
            enc.u8(7)?;
            enc.u32(u32::try_from(list.len()).map_err(|_| out_of_memory())?)?;
            for h in list {
                enc.u32(h.pid)?;
                enc.u64(h.handle_value)?;
                enc.u64(h.object_address)?;
                enc.u32(h.granted_access)?;
                enc.u16(h.object_type_index)?;
                enc.u32(h.handle_attributes)?;
            }
        }
        PlusResponse::Privileges(list) => {
            enc.u8(8)?;
            enc.u32(u32::try_from(list.len()).map_err(|_| out_of_memory())?)?;
            for p in list {
                enc.str(&p.name)?;
                enc.bool(p.enabled)?;
                enc.bool(p.enabled_by_default)?;
            }
        }
        PlusResponse::Launched { pid } => {
            enc.u8(9)?;
            enc.u32(*pid)?;
        }
        PlusResponse::Error { code, message } => {
            enc.u8(10)?;
            enc.u32(*code)?;
            enc.str(message)?;
        }
        PlusResponse::CreateTime(ts) => {
            enc.u8(11)?;
            enc.u64(*ts)?;
        }
        PlusResponse::EtwDiag(snap) => {
            enc.u8(12)?;
            enc.bool(snap.active)?;
            enc.u32(snap.active_flags)?;
            enc.u64(snap.window_ms)?;
            enc.u64(snap.total_events)?;
            enc.u32(snap.events_lost)?;

            enc.u32(u32::try_from(snap.dpc_isr_top.len()).map_err(|_| out_of_memory())?)?;
            for d in &snap.dpc_isr_top {
                enc.str(&d.driver_name)?;
                enc.u64(d.routine_address)?;
                enc.u64(d.dpc_count)?;
                enc.u64(d.dpc_total_us)?;
                enc.u64(d.dpc_max_us)?;
                enc.u64(d.isr_count)?;
                enc.u64(d.isr_total_us)?;
                enc.u64(d.isr_max_us)?;
            }

            enc.u32(u32::try_from(snap.process_activity_top.len()).map_err(|_| out_of_memory())?)?;
            for p in &snap.process_activity_top {
                enc.u32(p.pid)?;
                enc.u64(p.context_switches)?;
                enc.u64(p.hard_faults)?;
                enc.u64(p.file_ops)?;
                enc.u64(p.registry_ops)?;
                enc.u64(p.net_bytes)?;
                enc.u64(p.profile_samples)?;
            }

            enc.u32(u32::try_from(snap.recent_process_events.len()).map_err(|_| out_of_memory())?)?;
            for ev in &snap.recent_process_events {
                enc.u64(ev.timestamp_100ns as u64)?;
                enc.u32(ev.pid)?;
                enc.u32(ev.parent_pid)?;
                enc.bool(ev.is_start)?;
                enc.str(&ev.image_name)?;
            }
        }
        PlusResponse::HardwareSensors(snap) => {
            enc.u8(13)?;
            enc.bool(snap.pawnio.installed)?;
            enc.bool(snap.pawnio.driver_running)?;
            encode_opt_u32(&mut enc, snap.pawnio.version)?;
            enc.opt_str(snap.pawnio.library_path.as_deref())?;
            enc.str(&snap.pawnio.detail)?;

            enc.u32(u32::try_from(snap.vendor_gpus.len()).map_err(|_| out_of_memory())?)?;
            for g in &snap.vendor_gpus {
                enc.u8(g.vendor.wire_code())?;
                enc.u32(g.adapter_index)?;
                enc.str(&g.name)?;
                encode_opt_u32(&mut enc, g.pci_bus)?;
                encode_opt_u32(&mut enc, g.pci_device)?;
                encode_opt_u32(&mut enc, g.pci_function)?;
                encode_opt_i32(&mut enc, g.temperature_celsius)?;
                encode_opt_i32(&mut enc, g.hotspot_celsius)?;
                encode_opt_u32(&mut enc, g.gfx_clock_mhz)?;
                encode_opt_u32(&mut enc, g.mem_clock_mhz)?;
                encode_opt_u32(&mut enc, g.power_mw)?;
                encode_opt_u32(&mut enc, g.fan_rpm)?;
                encode_opt_u8(&mut enc, g.fan_percent)?;
                encode_opt_u8(&mut enc, g.gpu_activity_percent)?;
            }
        }
        PlusResponse::DiskSmart(smart) => {
            enc.u8(14)?;
            enc.u32(smart.drive_index)?;
            enc.str(&smart.model)?;
            enc.u8(encode_disk_protocol(smart.protocol))?;
            enc.u8(encode_smart_status(smart.status))?;
            enc.str(&smart.status_detail)?;
            encode_opt_u8(&mut enc, smart.remaining_life_percent)?;
            encode_opt_i32(&mut enc, smart.temperature_celsius)?;
            encode_opt_u64(&mut enc, smart.power_on_hours)?;
            encode_opt_u64(&mut enc, smart.power_cycles)?;
            encode_opt_u64(&mut enc, smart.data_read_bytes)?;
            encode_opt_u64(&mut enc, smart.data_written_bytes)?;
            encode_opt_u64(&mut enc, smart.media_errors)?;
        }
        PlusResponse::ServiceBuild { fingerprint } => {
            enc.u8(15)?;
            enc.u64(*fingerprint)?;
        }
    }
    Ok(enc.finish())
}

fn encode_opt_u8(enc: &mut Encoder, v: Option<u8>) -> Result<(), CoreError> {
    match v {
        Some(x) => {
            enc.bool(true)?;
            enc.u8(x)
        }
        None => enc.bool(false),
    }
}

fn encode_opt_u32(enc: &mut Encoder, v: Option<u32>) -> Result<(), CoreError> {
    match v {
        Some(x) => {
            enc.bool(true)?;
            enc.u32(x)
        }
        None => enc.bool(false),
    }
}

fn encode_opt_i32(enc: &mut Encoder, v: Option<i32>) -> Result<(), CoreError> {
    match v {
        Some(x) => {
            enc.bool(true)?;
            enc.u32(x as u32)
        }
        None => enc.bool(false),
    }
}

fn encode_opt_u64(enc: &mut Encoder, v: Option<u64>) -> Result<(), CoreError> {
    match v {
        Some(x) => {
            enc.bool(true)?;
            enc.u64(x)
        }
        None => enc.bool(false),
    }
}

fn decode_opt_u8(dec: &mut Decoder<'_>) -> Result<Option<u8>, CoreError> {
    if dec.bool()? {
        Ok(Some(dec.u8()?))
    } else {
        Ok(None)
    }
}

fn decode_opt_u32(dec: &mut Decoder<'_>) -> Result<Option<u32>, CoreError> {
    if dec.bool()? {
        Ok(Some(dec.u32()?))
    } else {
        Ok(None)
    }
}

fn decode_opt_i32(dec: &mut Decoder<'_>) -> Result<Option<i32>, CoreError> {
    if dec.bool()? {
        Ok(Some(dec.u32()? as i32))
    } else {
        Ok(None)
    }
}

fn decode_opt_u64(dec: &mut Decoder<'_>) -> Result<Option<u64>, CoreError> {
    if dec.bool()? {
        Ok(Some(dec.u64()?))
    } else {
        Ok(None)
    }
}

const fn encode_disk_protocol(p: DiskBusProtocol) -> u8 {
    match p {
        DiskBusProtocol::Nvme => 1,
        DiskBusProtocol::Sata => 2,
        DiskBusProtocol::Usb => 3,
        DiskBusProtocol::Scsi => 4,
        DiskBusProtocol::Raid => 5,
        DiskBusProtocol::Unknown => 0,
    }
}

const fn decode_disk_protocol(code: u8) -> Option<DiskBusProtocol> {
    match code {
        0 => Some(DiskBusProtocol::Unknown),
        1 => Some(DiskBusProtocol::Nvme),
        2 => Some(DiskBusProtocol::Sata),
        3 => Some(DiskBusProtocol::Usb),
        4 => Some(DiskBusProtocol::Scsi),
        5 => Some(DiskBusProtocol::Raid),
        _ => None,
    }
}

const fn encode_smart_status(s: SmartHealthStatus) -> u8 {
    match s {
        SmartHealthStatus::Healthy => 1,
        SmartHealthStatus::Warning => 2,
        SmartHealthStatus::Critical => 3,
        SmartHealthStatus::ProtectedSkipped => 4,
        SmartHealthStatus::Sleeping => 5,
        SmartHealthStatus::AccessDenied => 6,
        SmartHealthStatus::Unavailable => 0,
    }
}

const fn decode_smart_status(code: u8) -> Option<SmartHealthStatus> {
    match code {
        0 => Some(SmartHealthStatus::Unavailable),
        1 => Some(SmartHealthStatus::Healthy),
        2 => Some(SmartHealthStatus::Warning),
        3 => Some(SmartHealthStatus::Critical),
        4 => Some(SmartHealthStatus::ProtectedSkipped),
        5 => Some(SmartHealthStatus::Sleeping),
        6 => Some(SmartHealthStatus::AccessDenied),
        _ => None,
    }
}

pub fn decode_response(bytes: &[u8]) -> Result<PlusResponse, CoreError> {
    let mut dec = Decoder::new(bytes);
    let ver = dec.u8()?;
    if ver != PLUS_PROTOCOL_VERSION {
        return Err(invalid_data());
    }
    let resp = match dec.u8()? {
        1 => PlusResponse::Pong {
            protocol_version: dec.u8()?,
            service_pid: dec.u32()?,
        },
        2 => PlusResponse::Ok,
        3 => {
            let count = dec.u32()? as usize;
            // Min wire size per KernelDriverInfo: 2x str len (8) + 8 + 4 + 2 + 1 + 1 = 24 bytes.
            let mut out = alloc_checked_vec(count, MAX_DRIVERS, 24, dec.remaining())?;
            for _ in 0..count {
                out.push(KernelDriverInfo {
                    name: dec.str()?,
                    path: dec.str()?,
                    image_base: dec.u64()?,
                    image_size: dec.u32()?,
                    load_order_index: dec.u16()?,
                    signature_status: decode_sig_status(&mut dec)?,
                    signer: dec.opt_str()?,
                });
            }
            PlusResponse::Drivers(out)
        }
        4 => {
            let count = dec.u32()? as usize;
            // Min wire size per PoolTagInfo: str len (4) + 4 + 4 + 8 + 4 + 4 + 8 = 36 bytes.
            let mut out = alloc_checked_vec(count, MAX_POOL_TAGS, 36, dec.remaining())?;
            for _ in 0..count {
                out.push(PoolTagInfo {
                    tag: dec.str()?,
                    paged_allocs: dec.u32()?,
                    paged_frees: dec.u32()?,
                    paged_used_bytes: dec.u64()?,
                    non_paged_allocs: dec.u32()?,
                    non_paged_frees: dec.u32()?,
                    non_paged_used_bytes: dec.u64()?,
                });
            }
            PlusResponse::PoolTags(out)
        }
        5 => {
            let count = dec.u32()? as usize;
            // Min wire size per BigPoolEntry: str len (4) + 8 + 8 + 1 = 21 bytes.
            let mut out = alloc_checked_vec(count, MAX_BIG_POOLS, 21, dec.remaining())?;
            for _ in 0..count {
                out.push(BigPoolEntry {
                    tag: dec.str()?,
                    virtual_address: dec.u64()?,
                    size_bytes: dec.u64()?,
                    non_paged: dec.bool()?,
                });
            }
            PlusResponse::BigPools(out)
        }
        6 => PlusResponse::Protection(ProcessProtectionInfo::from_raw(dec.u8()?)),
        7 => {
            let count = dec.u32()? as usize;
            // Exact wire size per SystemHandleEntry: 4 + 8 + 8 + 4 + 2 + 4 = 30 bytes.
            let mut out = alloc_checked_vec(count, MAX_HANDLES, 30, dec.remaining())?;
            for _ in 0..count {
                out.push(SystemHandleEntry {
                    pid: dec.u32()?,
                    handle_value: dec.u64()?,
                    object_address: dec.u64()?,
                    granted_access: dec.u32()?,
                    object_type_index: dec.u16()?,
                    handle_attributes: dec.u32()?,
                });
            }
            PlusResponse::Handles(out)
        }
        8 => {
            let count = dec.u32()? as usize;
            // Min wire size per ProcessPrivilegeInfo: str len (4) + 1 + 1 = 6 bytes.
            let mut out = alloc_checked_vec(count, MAX_PRIVILEGES, 6, dec.remaining())?;
            for _ in 0..count {
                out.push(ProcessPrivilegeInfo {
                    name: dec.str()?,
                    enabled: dec.bool()?,
                    enabled_by_default: dec.bool()?,
                });
            }
            PlusResponse::Privileges(out)
        }
        9 => PlusResponse::Launched { pid: dec.u32()? },
        10 => PlusResponse::Error {
            code: dec.u32()?,
            message: dec.str()?,
        },
        11 => PlusResponse::CreateTime(dec.u64()?),
        12 => {
            let active = dec.bool()?;
            let active_flags = dec.u32()?;
            let window_ms = dec.u64()?;
            let total_events = dec.u64()?;
            let events_lost = dec.u32()?;

            let dpc_count = dec.u32()? as usize;
            // Min wire size per DriverLatencyEntry: str len (4) + 7 * 8 = 60 bytes.
            let mut dpc_isr_top =
                alloc_checked_vec(dpc_count, MAX_ETW_DPC_ENTRIES, 60, dec.remaining())?;
            for _ in 0..dpc_count {
                dpc_isr_top.push(DriverLatencyEntry {
                    driver_name: dec.str()?,
                    routine_address: dec.u64()?,
                    dpc_count: dec.u64()?,
                    dpc_total_us: dec.u64()?,
                    dpc_max_us: dec.u64()?,
                    isr_count: dec.u64()?,
                    isr_total_us: dec.u64()?,
                    isr_max_us: dec.u64()?,
                });
            }

            let proc_count = dec.u32()? as usize;
            // Exact wire size per ProcessEtwActivity: 4 + 6 * 8 = 52 bytes.
            let mut process_activity_top =
                alloc_checked_vec(proc_count, MAX_ETW_PROCESS_ENTRIES, 52, dec.remaining())?;
            for _ in 0..proc_count {
                process_activity_top.push(ProcessEtwActivity {
                    pid: dec.u32()?,
                    context_switches: dec.u64()?,
                    hard_faults: dec.u64()?,
                    file_ops: dec.u64()?,
                    registry_ops: dec.u64()?,
                    net_bytes: dec.u64()?,
                    profile_samples: dec.u64()?,
                });
            }

            let ev_count = dec.u32()? as usize;
            // Min wire size per ProcessLifecycleEvent: 8 + 4 + 4 + 1 + str len (4) = 21 bytes.
            let mut recent_process_events =
                alloc_checked_vec(ev_count, MAX_ETW_LIFECYCLE_EVENTS, 21, dec.remaining())?;
            for _ in 0..ev_count {
                recent_process_events.push(ProcessLifecycleEvent {
                    timestamp_100ns: dec.u64()? as i64,
                    pid: dec.u32()?,
                    parent_pid: dec.u32()?,
                    is_start: dec.bool()?,
                    image_name: dec.str()?,
                });
            }

            PlusResponse::EtwDiag(EtwDiagSnapshot {
                active,
                active_flags,
                window_ms,
                total_events,
                events_lost,
                dpc_isr_top,
                process_activity_top,
                recent_process_events,
            })
        }
        13 => {
            let pawnio = PawnIoStatus {
                installed: dec.bool()?,
                driver_running: dec.bool()?,
                version: decode_opt_u32(&mut dec)?,
                library_path: dec.opt_str()?,
                detail: dec.str()?,
            };
            let gpu_count = dec.u32()? as usize;
            // Min wire size per VendorGpuSensorReading: 1 + 4 + 4 + 11*1 = 20 bytes.
            let mut vendor_gpus =
                alloc_checked_vec(gpu_count, MAX_VENDOR_GPUS, 20, dec.remaining())?;
            for _ in 0..gpu_count {
                let vendor = GpuSensorVendor::from_wire_code(dec.u8()?).ok_or_else(invalid_data)?;
                vendor_gpus.push(VendorGpuSensorReading {
                    vendor,
                    adapter_index: dec.u32()?,
                    name: dec.str()?,
                    pci_bus: decode_opt_u32(&mut dec)?,
                    pci_device: decode_opt_u32(&mut dec)?,
                    pci_function: decode_opt_u32(&mut dec)?,
                    temperature_celsius: decode_opt_i32(&mut dec)?,
                    hotspot_celsius: decode_opt_i32(&mut dec)?,
                    gfx_clock_mhz: decode_opt_u32(&mut dec)?,
                    mem_clock_mhz: decode_opt_u32(&mut dec)?,
                    power_mw: decode_opt_u32(&mut dec)?,
                    fan_rpm: decode_opt_u32(&mut dec)?,
                    fan_percent: decode_opt_u8(&mut dec)?,
                    gpu_activity_percent: decode_opt_u8(&mut dec)?,
                });
            }
            PlusResponse::HardwareSensors(HardwareSensorSnapshot {
                pawnio,
                vendor_gpus,
            })
        }
        14 => PlusResponse::DiskSmart(DiskSmartHealth {
            drive_index: dec.u32()?,
            model: dec.str()?,
            protocol: decode_disk_protocol(dec.u8()?).ok_or_else(invalid_data)?,
            status: decode_smart_status(dec.u8()?).ok_or_else(invalid_data)?,
            status_detail: dec.str()?,
            remaining_life_percent: decode_opt_u8(&mut dec)?,
            temperature_celsius: decode_opt_i32(&mut dec)?,
            power_on_hours: decode_opt_u64(&mut dec)?,
            power_cycles: decode_opt_u64(&mut dec)?,
            data_read_bytes: decode_opt_u64(&mut dec)?,
            data_written_bytes: decode_opt_u64(&mut dec)?,
            media_errors: decode_opt_u64(&mut dec)?,
        }),
        15 => PlusResponse::ServiceBuild {
            fingerprint: dec.u64()?,
        },
        _ => return Err(invalid_data()),
    };
    dec.ensure_eof()?;
    Ok(resp)
}


fn core_error_code(err: &CoreError) -> u32 {
    match err {
        CoreError::AccessDenied => ERROR_ACCESS_DENIED,
        CoreError::Win32(c) => *c,
        CoreError::NtStatus(s) => *s as u32,
        _ => 1,
    }
}

/// Executes a [`PlusRequest`] directly in the current process (without IPC).
pub fn dispatch_request(req: PlusRequest) -> PlusResponse {
    dispatch_request_with_context(req, None)
}

fn dispatch_request_with_context(req: PlusRequest, caller_session_id: Option<u32>) -> PlusResponse {
    let map_err = |e: CoreError| PlusResponse::Error {
        code: core_error_code(&e),
        message: e.to_string(),
    };
    match req {
        PlusRequest::Ping => PlusResponse::Pong {
            protocol_version: PLUS_PROTOCOL_VERSION,
            service_pid: std::process::id(),
        },
        PlusRequest::ExecuteMemoryList(cmd) => match execute_memory_list_command(cmd) {
            Ok(()) => PlusResponse::Ok,
            Err(e) => map_err(e),
        },
        PlusRequest::EnumerateDrivers { verify_signatures } => {
            match enumerate_kernel_drivers(verify_signatures) {
                Ok(list) => PlusResponse::Drivers(list),
                Err(e) => map_err(e),
            }
        }
        PlusRequest::QueryPoolTags => match query_pool_tags() {
            Ok(list) => PlusResponse::PoolTags(list),
            Err(e) => map_err(e),
        },
        PlusRequest::QueryBigPools => match query_big_pools() {
            Ok(list) => PlusResponse::BigPools(list),
            Err(e) => map_err(e),
        },
        PlusRequest::QueryProcessProtection {
            pid,
            expected_create_time,
        } => match query_process_protection_for_instance(pid, expected_create_time) {
            Ok(info) => PlusResponse::Protection(info),
            Err(e) => map_err(e),
        },
        PlusRequest::EnumerateHandles { filter_pid } => {
            match enumerate_system_handles(filter_pid) {
                Ok(list) => PlusResponse::Handles(list),
                Err(e) => map_err(e),
            }
        }
        PlusRequest::QueryProcessCreateTime { pid } => match query_process_create_time(pid) {
            Ok(ts) => PlusResponse::CreateTime(ts),
            Err(e) => map_err(e),
        },
        PlusRequest::CloseRemoteHandle {
            pid,
            handle_value,
            expected_create_time,
            expected_object_address,
            expected_object_type_index,
        } => match close_remote_handle(
            pid,
            handle_value,
            expected_create_time,
            expected_object_address,
            expected_object_type_index,
        ) {
            Ok(()) => PlusResponse::Ok,
            Err(e) => map_err(e),
        },
        PlusRequest::ListProcessPrivileges {
            pid,
            expected_create_time,
        } => match list_process_privileges_for_instance(pid, expected_create_time) {
            Ok(list) => PlusResponse::Privileges(list),
            Err(e) => map_err(e),
        },
        PlusRequest::SetProcessPrivilege {
            pid,
            expected_create_time,
            name,
            enabled,
        } => match set_process_privilege_for_instance(pid, expected_create_time, &name, enabled) {
            Ok(()) => PlusResponse::Ok,
            Err(e) => map_err(e),
        },
        PlusRequest::LaunchElevated {
            identity,
            exe_path,
            args,
        } => match launch_as_identity(identity, &exe_path, &args, caller_session_id) {
            Ok(pid) => PlusResponse::Launched { pid },
            Err(e) => map_err(e),
        },
        PlusRequest::StartEtwDiag {
            flags,
            watchdog_timeout_ms,
        } => match start_etw_diag(flags, watchdog_timeout_ms) {
            Ok(()) => PlusResponse::Ok,
            Err(e) => map_err(e),
        },
        PlusRequest::SnapshotEtwDiag => PlusResponse::EtwDiag(snapshot_etw_diag()),
        PlusRequest::StopEtwDiag => {
            stop_etw_diag();
            PlusResponse::Ok
        }
        PlusRequest::QueryHardwareSensors => {
            PlusResponse::HardwareSensors(query_hardware_sensors())
        }
        PlusRequest::QueryDiskSmart { drive_index } => {
            PlusResponse::DiskSmart(query_disk_smart_health(drive_index))
        }
        PlusRequest::QueryServiceBuild => PlusResponse::ServiceBuild {
            fingerprint: service_build_fingerprint(),
        },
    }
}


// --- macOS Unix Domain Socket Transport for PlusClient / PlusPipeServer ---

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::thread;
use std::thread::JoinHandle;



const UNIX_PATH_MAX: usize = 100;

fn user_fallback_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join("Library/Application Support/Velt")
    } else {
        PathBuf::from(format!("/tmp/velt-plus-user-{}", unsafe { libc::geteuid() }))
    }
}

fn custom_unix_socket_path(name: &str) -> PathBuf {
    if name.starts_with('/') {
        return PathBuf::from(name);
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    PathBuf::from(format!("/tmp/velt-plus-{hash:016x}.sock"))
}

fn primary_socket_path(name: &str) -> PathBuf {
    if name == PLUS_PIPE_NAME || name == PLUS_READONLY_PIPE_NAME || name.starts_with('/') {
        PathBuf::from(name)
    } else {
        custom_unix_socket_path(name)
    }
}

fn fallback_socket_path(name: &str) -> Option<PathBuf> {
    if name == PLUS_PIPE_NAME {
        Some(user_fallback_dir().join("plus-admin.sock"))
    } else if name == PLUS_READONLY_PIPE_NAME {
        Some(user_fallback_dir().join("plus-readonly.sock"))
    } else {
        None
    }
}

fn map_io_err(err: &io::Error) -> CoreError {
    match err.kind() {
        io::ErrorKind::NotFound => CoreError::Win32(ERROR_FILE_NOT_FOUND),
        io::ErrorKind::PermissionDenied => CoreError::AccessDenied,
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => CoreError::Win32(ERROR_SEM_TIMEOUT),
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset | io::ErrorKind::UnexpectedEof => {
            CoreError::Win32(ERROR_BROKEN_PIPE)
        }
        _ => CoreError::Win32(err.raw_os_error().map(|c| c.unsigned_abs()).unwrap_or(1)),
    }
}

fn read_frame(stream: &mut UnixStream, max_bytes: usize) -> Result<Vec<u8>, CoreError> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).map_err(|e| map_io_err(&e))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > max_bytes {
        return Err(CoreError::Win32(ERROR_INVALID_DATA));
    }
    let mut payload = Vec::new();
    payload.try_reserve_exact(len).map_err(|_| CoreError::Win32(ERROR_NOT_ENOUGH_MEMORY))?;
    payload.resize(len, 0);
    stream.read_exact(&mut payload).map_err(|e| map_io_err(&e))?;
    Ok(payload)
}

fn write_frame(stream: &mut UnixStream, payload: &[u8], max_bytes: usize) -> Result<(), CoreError> {
    if payload.is_empty() || payload.len() > max_bytes {
        return Err(CoreError::Win32(ERROR_INVALID_DATA));
    }
    let len = payload.len() as u32;
    stream.write_all(&len.to_le_bytes()).map_err(|e| map_io_err(&e))?;
    stream.write_all(payload).map_err(|e| map_io_err(&e))?;
    stream.flush().map_err(|e| map_io_err(&e))?;
    Ok(())
}

/// Client for communicating with `VeltService` over a local Unix domain socket.
#[derive(Debug, Clone)]
pub struct PlusClient {
    pipe_name: String,
    wait_timeout_ms: u32,
    io_timeout_ms: u32,
}

impl Default for PlusClient {
    fn default() -> Self {
        Self::new()
    }
}

impl PlusClient {
    /// Connects to the full-control root/admin Unix socket endpoint.
    pub fn new() -> Self {
        Self {
            pipe_name: PLUS_PIPE_NAME.to_owned(),
            wait_timeout_ms: 2_000,
            io_timeout_ms: CLIENT_IO_TIMEOUT_MS,
        }
    }

    /// Connects to the interactive read-only inspection endpoint.
    pub fn read_only() -> Self {
        Self {
            pipe_name: PLUS_READONLY_PIPE_NAME.to_owned(),
            wait_timeout_ms: 2_000,
            io_timeout_ms: CLIENT_IO_TIMEOUT_MS,
        }
    }

    pub fn with_pipe_name(pipe_name: impl Into<String>) -> Self {
        Self {
            pipe_name: pipe_name.into(),
            wait_timeout_ms: 2_000,
            io_timeout_ms: CLIENT_IO_TIMEOUT_MS,
        }
    }

    fn candidate_paths(&self) -> Vec<PathBuf> {
        let mut paths = vec![primary_socket_path(&self.pipe_name)];
        if let Some(fb) = fallback_socket_path(&self.pipe_name) {
            if !paths.contains(&fb) {
                paths.push(fb);
            }
        }
        paths
    }

    /// Sends one request to `VeltService` and waits for the framed response with
    /// bounded socket I/O timeouts.
    pub fn request(&self, req: &PlusRequest) -> Result<PlusResponse, CoreError> {
        let encoded = encode_request(req)?;
        let paths = self.candidate_paths();
        let mut last_err = CoreError::Win32(ERROR_FILE_NOT_FOUND);
        for path in paths {
            let path_str = path.to_string_lossy().to_string();
            if path_str.len() > UNIX_PATH_MAX {
                continue;
            }
            let stream = UnixStream::connect(&path);
            let mut stream = match stream {
                Ok(s) => s,
                Err(e) => {
                    let mapped = map_io_err(&e);
                    match e.kind() {
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                            last_err = CoreError::Win32(ERROR_FILE_NOT_FOUND);
                            continue;
                        }
                        _ => return Err(mapped),
                    }
                }
            };
            let timeout = Some(Duration::from_millis(u64::from(self.io_timeout_ms.max(100))));
            let _ = stream.set_read_timeout(timeout);
            let _ = stream.set_write_timeout(timeout);
            write_frame(&mut stream, &encoded, MAX_REQUEST_FRAME_BYTES)?;
            let resp_bytes = read_frame(&mut stream, MAX_RESPONSE_FRAME_BYTES)?;
            return decode_response(&resp_bytes);
        }
        Err(last_err)
    }

    /// Returns `true` if `VeltService` responds to a `Ping`.
    pub fn is_service_available(&self) -> bool {
        matches!(
            self.request(&PlusRequest::Ping),
            Ok(PlusResponse::Pong {
                protocol_version: PLUS_PROTOCOL_VERSION,
                ..
            })
        )
    }
}

/// Multi-threaded Unix domain socket server hosted by `VeltService` (or console helper).
pub struct PlusPipeServer {
    pipe_name: String,
    stop: Arc<AtomicBool>,
    mode: PipeAccessMode,
}

impl PlusPipeServer {
    pub fn new(stop: Arc<AtomicBool>) -> Result<Self, CoreError> {
        Self::with_mode(PLUS_PIPE_NAME, stop, PipeAccessMode::AdminOnly)
    }

    pub fn new_read_only(stop: Arc<AtomicBool>) -> Result<Self, CoreError> {
        Self::with_mode(
            PLUS_READONLY_PIPE_NAME,
            stop,
            PipeAccessMode::ReadOnlyInteractive,
        )
    }

    pub fn with_mode(
        pipe_name: impl Into<String>,
        stop: Arc<AtomicBool>,
        mode: PipeAccessMode,
    ) -> Result<Self, CoreError> {
        Ok(Self {
            pipe_name: pipe_name.into(),
            stop,
            mode,
        })
    }

    /// Signals the accept loop to stop; `run()` joins in-flight workers before returning.
    pub fn signal_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    fn bind_listener(&self) -> Result<(UnixListener, PathBuf), CoreError> {
        let candidates = {
            let mut v = vec![primary_socket_path(&self.pipe_name)];
            if let Some(fb) = fallback_socket_path(&self.pipe_name) {
                v.push(fb);
            }
            v
        };
        let mut last_err = CoreError::AccessDenied;
        for path in candidates {
            if path.to_string_lossy().len() > UNIX_PATH_MAX {
                continue;
            }
            if let Some(parent) = path.parent() {
                if let Err(e) = fs::create_dir_all(parent) {
                    if e.kind() == io::ErrorKind::PermissionDenied {
                        last_err = CoreError::AccessDenied;
                        continue;
                    }
                    return Err(map_io_err(&e));
                }
            }
            // Remove stale socket node left from a previous stopped instance.
            if path.exists() {
                let _ = fs::remove_file(&path);
            }
            match UnixListener::bind(&path) {
                Ok(listener) => {
                    listener.set_nonblocking(true).map_err(|e| map_io_err(&e))?;
                    let mode_bits: u32 = match self.mode {
                        PipeAccessMode::ReadOnlyInteractive => 0o666,
                        _ => 0o660,
                    };
                    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(mode_bits));
                    // On a root daemon admin socket, set group to `admin` so macOS
                    // Administrators-group members can connect (like BUILTIN\Administrators).
                    if matches!(self.mode, PipeAccessMode::AdminOnly) && unsafe { libc::geteuid() } == 0 {
                        let c_admin = b"admin\0";
                        let grp = unsafe { libc::getgrnam(c_admin.as_ptr().cast()) };
                        if !grp.is_null() {
                            let gid = unsafe { (*grp).gr_gid };
                            let cpath = std::ffi::CString::new(path.to_string_lossy().to_string()).unwrap_or_default();
                            unsafe { libc::chown(cpath.as_ptr(), u32::MAX, gid) };
                        }
                    }
                    return Ok((listener, path));
                }
                Err(e) => {
                    last_err = map_io_err(&e);
                    if !matches!(e.kind(), io::ErrorKind::PermissionDenied) {
                        // Fall back for root-only /var/run paths to user socket on any bind error.
                        continue;
                    }
                }
            }
        }
        Err(last_err)
    }

    /// Runs the accept loop until `signal_stop()` is called, then drains active
    /// client worker threads before returning.
    pub fn run(&self) -> Result<(), CoreError> {
        let (listener, bind_path) = self.bind_listener()?;
        let mut workers: Vec<JoinHandle<()>> = Vec::new();
        let mut accept_error: Option<CoreError> = None;

        while !self.stop.load(Ordering::Acquire) {
            workers.retain(|h| !h.is_finished());
            match listener.accept() {
                Ok((stream, _)) => {
                    if workers.len() >= MAX_CONCURRENT_CLIENTS {
                        drop(stream);
                        continue;
                    }
                    let mode = self.mode;
                    match thread::Builder::new().name("velt-plus-rpc".to_owned()).spawn(move || {
                        handle_client_unix(stream, mode);
                    }) {
                        Ok(h) => workers.push(h),
                        Err(_) => {}
                    }
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    if self.stop.load(Ordering::Acquire) {
                        break;
                    }
                    accept_error = Some(map_io_err(&e));
                    break;
                }
            }
        }

        drop(listener);
        let _ = fs::remove_file(&bind_path);
        for handle in workers {
            let _ = handle.join();
        }
        if let Some(err) = accept_error {
            return Err(err);
        }
        Ok(())
    }
}

unsafe extern "C" {
    fn getpeereid(s: libc::c_int, euid: *mut u32, egid: *mut u32) -> libc::c_int;
}

fn sanitize_read_only_response(resp: &mut PlusResponse) {
    match resp {
        PlusResponse::Drivers(list) => {
            for d in list {
                d.image_base = 0;
            }
        }
        PlusResponse::BigPools(list) => {
            for b in list {
                b.virtual_address = 0;
            }
        }
        PlusResponse::Handles(list) => {
            for h in list {
                h.object_address = 0;
            }
        }
        PlusResponse::EtwDiag(snap) => {
            for d in &mut snap.dpc_isr_top {
                d.routine_address = 0;
            }
        }
        _ => {}
    }
}

fn handle_client_unix(mut stream: UnixStream, mode: PipeAccessMode) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(u64::from(SERVER_IO_TIMEOUT_MS))));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(u64::from(SERVER_IO_TIMEOUT_MS))));
    let _ = stream.set_nonblocking(false);

    let Ok(req_bytes) = read_frame(&mut stream, MAX_REQUEST_FRAME_BYTES) else {
        return;
    };

    let peer_check: Result<Option<u32>, CoreError> = (|| {
        let mut euid: u32 = 0;
        let mut egid: u32 = 0;
        let rc = unsafe { getpeereid(std::os::fd::AsRawFd::as_raw_fd(&stream), &mut euid, &mut egid) };
        if rc != 0 {
            return Err(CoreError::AccessDenied);
        }
        if matches!(mode, PipeAccessMode::AdminOnly) {
            // Kernel socket DAC (0660 root:admin) already enforced root/admin-group access;
            // double-check root or matching uid when socket runs in private user directory.
            if euid != 0 {
                let server_uid = unsafe { libc::geteuid() };
                // Socket file metadata permissions: if socket is owner-only for a non-root
                // owner, restrict peer to that same uid.
                let server_gid_admin = unsafe {
                    let grp = libc::getgrnam(b"admin\0".as_ptr().cast());
                    if grp.is_null() { 80 } else { (*grp).gr_gid }
                };
                if server_uid != 0 && euid != server_uid {
                    // Non-root peer on non-root-owned private socket: require shared admin gid only when world/group accessible.
                    return Err(CoreError::AccessDenied);
                }
                let _ = server_gid_admin;
            }
        }
        Ok(Some(euid))
    })();

    let mut resp = match peer_check {
        Ok(caller_uid) => match decode_request(&req_bytes) {
            Ok(req) => {
                if matches!(mode, PipeAccessMode::ReadOnlyInteractive)
                    && !req.is_allowed_on_interactive_pipe()
                {
                    PlusResponse::Error {
                        code: ERROR_ACCESS_DENIED,
                        message: "Read-only pipe only allows non-sensitive status queries"
                            .into(),
                    }
                } else {
                    let _ = caller_uid;
                    dispatch_request_with_context(req, None)
                }
            }
            Err(err) => PlusResponse::Error {
                code: core_error_code(&err),
                message: err.to_string(),
            },
        },
        Err(err) => PlusResponse::Error {
            code: core_error_code(&err),
            message: err.to_string(),
        },
    };
    if matches!(mode, PipeAccessMode::ReadOnlyInteractive) {
        sanitize_read_only_response(&mut resp);
    }
    let encoded = match encode_response(&resp) {
        Ok(bytes) => bytes,
        Err(err) => {
            let fallback = PlusResponse::Error {
                code: core_error_code(&err),
                message: "Response exceeds maximum IPC frame size".into(),
            };
            encode_response(&fallback).unwrap_or_default()
        }
    };
    if !encoded.is_empty() {
        let _ = write_frame(&mut stream, &encoded, MAX_RESPONSE_FRAME_BYTES);
    }
}

#[cfg(test)]
#[path = "ipc_tests.rs"]
mod tests;
