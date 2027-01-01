//! Velt+ process protection, handle inspection, privileges, and elevated launch on macOS.
//!
//! Public structs/enums and bitfield decoders match upstream. OS operations map to native
//! macOS interfaces (`csops` code-signing flags, `SecStaticCode` entitlements, `proc_bsdinfo`
//! credentials, `libproc` file descriptors, and root LaunchDaemon / admin AppleScript launch).

#![allow(dead_code)]

use crate::CoreError;

/// Decoded `PS_PROTECTED_TYPE` (low 3 bits of `PS_PROTECTION`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionType {
    None,
    ProtectedLight,
    Protected,
    Unknown(u8),
}

/// Decoded `PS_PROTECTED_SIGNER` (high 4 bits of `PS_PROTECTION`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionSigner {
    None,
    Authenticode,
    CodeGen,
    Antimalware,
    Lsa,
    Windows,
    WinTcb,
    WinSystem,
    App,
    Unknown(u8),
}

/// Decoded `PS_PROTECTION` bitfield for a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessProtectionInfo {
    pub raw_level: u8,
    pub protection_type: ProtectionType,
    pub audit: bool,
    pub signer: ProtectionSigner,
}

impl ProcessProtectionInfo {
    pub const fn from_raw(level: u8) -> Self {
        let ptype = match level & 0x07 {
            0 => ProtectionType::None,
            1 => ProtectionType::ProtectedLight,
            2 => ProtectionType::Protected,
            v => ProtectionType::Unknown(v),
        };
        let audit = (level & 0x08) != 0;
        let signer = match level >> 4 {
            0 => ProtectionSigner::None,
            1 => ProtectionSigner::Authenticode,
            2 => ProtectionSigner::CodeGen,
            3 => ProtectionSigner::Antimalware,
            4 => ProtectionSigner::Lsa,
            5 => ProtectionSigner::Windows,
            6 => ProtectionSigner::WinTcb,
            7 => ProtectionSigner::WinSystem,
            8 => ProtectionSigner::App,
            v => ProtectionSigner::Unknown(v),
        };
        Self {
            raw_level: level,
            protection_type: ptype,
            audit,
            signer,
        }
    }

    pub const fn is_protected(self) -> bool {
        !matches!(self.protection_type, ProtectionType::None)
    }
}

/// System handle table entry from `SystemExtendedHandleInformation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemHandleEntry {
    pub pid: u32,
    pub handle_value: u64,
    pub object_address: u64,
    pub granted_access: u32,
    pub object_type_index: u16,
    pub handle_attributes: u32,
}

/// Token privilege entry on a target process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessPrivilegeInfo {
    pub name: String,
    pub enabled: bool,
    pub enabled_by_default: bool,
}

/// Target identity for elevated process launch via `VeltService`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevatedIdentity {
    System,
    TrustedInstaller,
}

impl ElevatedIdentity {
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::System => 1,
            Self::TrustedInstaller => 2,
        }
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::System),
            2 => Some(Self::TrustedInstaller),
            _ => None,
        }
    }
}

/// Windows `SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX` (40 bytes on x64).
#[repr(C)]
#[derive(Clone, Copy)]
struct SystemHandleTableEntryInfoExRaw {
    object: usize,
    unique_process_id: usize,
    handle_value: usize,
    granted_access: u32,
    creator_back_trace_index: u16,
    object_type_index: u16,
    handle_attributes: u32,
    reserved: u32,
}

/// Parses a raw `SYSTEM_HANDLE_INFORMATION_EX` buffer, optionally filtering by `filter_pid`.
pub(crate) fn parse_system_handles(
    buf: &[u8],
    filter_pid: Option<u32>,
) -> Result<Vec<SystemHandleEntry>, CoreError> {
    let header_size = size_of::<usize>() * 2;
    let entry_size = size_of::<SystemHandleTableEntryInfoExRaw>();
    if buf.len() < header_size {
        return Err(CoreError::Win32(ERROR_INVALID_DATA));
    }
    let count = usize::from_ne_bytes(buf[..size_of::<usize>()].try_into().unwrap());
    let required = header_size
        .checked_add(
            count
                .checked_mul(entry_size)
                .ok_or(CoreError::Win32(ERROR_INVALID_DATA))?,
        )
        .ok_or(CoreError::Win32(ERROR_INVALID_DATA))?;
    if required > buf.len() {
        return Err(CoreError::Win32(ERROR_INVALID_DATA));
    }

    let mut out = Vec::new();
    for i in 0..count {
        let off = header_size + i * entry_size;
        // SAFETY: `off + entry_size <= buf.len()` is verified above.
        let raw: SystemHandleTableEntryInfoExRaw =
            unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast()) };
        let Ok(pid) = u32::try_from(raw.unique_process_id) else {
            continue;
        };
        if let Some(target) = filter_pid
            && pid != target
        {
            continue;
        }
        out.push(SystemHandleEntry {
            pid,
            handle_value: raw.handle_value as u64,
            object_address: raw.object as u64,
            granted_access: raw.granted_access,
            object_type_index: raw.object_type_index,
            handle_attributes: raw.handle_attributes,
        });
    }
    Ok(out)
}

// --- Native macOS Process Protection, Handles, Credentials, and Launch ---

use std::ffi::{CStr, c_void};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[link(name = "Security", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn SecStaticCodeCreateWithPath(path: CFRef, flags: u32, code: *mut CFRef) -> i32;
    fn SecCodeCopySigningInformation(code: CFRef, flags: u32, info: *mut *mut c_void) -> i32;
    fn CFURLCreateWithFileSystemPath(
        allocator: CFRef,
        file_path: CFRef,
        path_style: usize,
        is_directory: bool,
    ) -> CFRef;
    fn CFStringCreateWithCString(allocator: CFRef, c_str: *const i8, encoding: u32) -> CFRef;
    fn CFStringGetCString(s: CFRef, buf: *mut i8, size: isize, encoding: u32) -> bool;
    fn CFBooleanGetValue(b: CFRef) -> bool;
    fn CFGetTypeID(cf: CFRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDictionaryGetValue(dict: CFRef, key: *const c_void) -> CFRef;
    fn CFDictionaryGetCount(dict: CFRef) -> isize;
    fn CFDictionaryGetKeysAndValues(dict: CFRef, keys: *mut *const c_void, values: *mut CFRef);
    fn CFRelease(cf: CFRef);

    static kCFAllocatorDefault: CFRef;
    static kSecCodeInfoEntitlementsDict: CFRef;

    fn csops(pid: libc::pid_t, ops: libc::c_uint, useraddr: *mut c_void, usersize: libc::size_t) -> libc::c_int;
}

type CFRef = *const c_void;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const CS_OPS_STATUS: libc::c_uint = 0;
const CS_PLATFORM_BINARY: u32 = 0x0400_0000;
const CS_RESTRICT: u32 = 0x0000_0800;

use super::codes::{
    ERROR_CANCELLED, ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND, ERROR_NOT_SUPPORTED,
};

fn read_process_create_time(pid: u32) -> Option<u64> {
    crate::macos::ffi::process_create_time_ft(pid).and_then(|v| u64::try_from(v).ok()).filter(|&v| v > 0)
}

fn verify_instance(pid: u32, expected_create_time: Option<u64>) -> Result<u64, CoreError> {
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(CoreError::NotFound);
    }
    let actual = read_process_create_time(pid).ok_or(CoreError::NotFound)?;
    if let Some(exp) = expected_create_time {
        if exp == 0 {
            return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
        }
        if actual != exp {
            return Err(CoreError::NotFound);
        }
    }
    Ok(actual)
}

pub fn query_process_protection(pid: u32) -> Result<ProcessProtectionInfo, CoreError> {
    query_process_protection_for_instance(pid, None)
}

/// Queries macOS code-signing / SIP protection state for `pid` via `csops(CS_OPS_STATUS)`.
///
/// Apple platform binaries (`CS_PLATFORM_BINARY`) carry kernel-enforced signing and
/// (with `CS_RESTRICT`) SIP restrictions; third-party and unsigned processes report
/// unprotected (`ProtectionType::None`) rather than Windows PPL levels.
pub fn query_process_protection_for_instance(
    pid: u32,
    expected_create_time: Option<u64>,
) -> Result<ProcessProtectionInfo, CoreError> {
    verify_instance(pid, expected_create_time)?;
    let mut flags: u32 = 0;
    let rc = unsafe {
        csops(
            pid as libc::pid_t,
            CS_OPS_STATUS,
            (&mut flags as *mut u32).cast(),
            size_of::<u32>(),
        )
    };
    if rc != 0 {
        return Err(CoreError::NotFound);
    }
    if flags & CS_PLATFORM_BINARY != 0 {
        // Signer nibble 8 = ProtectionSigner::App; type 1 = ProtectedLight, 2 = Protected.
        let ptype_code: u8 = if flags & CS_RESTRICT != 0 { 2 } else { 1 };
        Ok(ProcessProtectionInfo::from_raw((8 << 4) | ptype_code))
    } else {
        Ok(ProcessProtectionInfo::from_raw(0))
    }
}

pub fn enumerate_system_handles(
    filter_pid: Option<u32>,
) -> Result<Vec<SystemHandleEntry>, CoreError> {
    const MAX_HANDLES: usize = 524_288;
    let pids: Vec<u32> = match filter_pid {
        Some(p) => vec![p],
        None => {
            unsafe {
                let bytes = libc::proc_listpids(1, 0, std::ptr::null_mut(), 0);
                if bytes <= 0 {
                    return Ok(Vec::new());
                }
                let mut buf = vec![0i32; (bytes as usize / size_of::<i32>()) + 64];
                let got = libc::proc_listpids(
                    1,
                    0,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * size_of::<i32>()) as i32,
                );
                if got <= 0 {
                    return Ok(Vec::new());
                }
                let count = (got as usize / size_of::<i32>()).min(buf.len());
                buf.truncate(count);
                buf.into_iter().filter(|&p| p > 0).map(|p| p as u32).collect()
            }
        }
    };
    let mut out = Vec::new();
    for pid in pids {
        if pid == 0 || pid > i32::MAX as u32 {
            continue;
        }
        for fd in crate::ports::list_process_fds(pid) {
            if fd.proc_fd < 0 {
                continue;
            }
            if out.len() >= MAX_HANDLES {
                return Ok(out);
            }
            out.push(SystemHandleEntry {
                pid,
                handle_value: fd.proc_fd as u64,
                // XNU's public libproc API does not expose kernel object pointers to
                // unprivileged callers; zero address also prevents offering unsupported
                // cross-process close operations in the frontend.
                object_address: 0,
                granted_access: 0,
                object_type_index: fd.proc_fdtype.min(u16::MAX as u32) as u16,
                handle_attributes: 0,
            });
        }
    }
    Ok(out)
}

pub fn query_process_create_time(pid: u32) -> Result<u64, CoreError> {
    verify_instance(pid, None)
}

/// Closing another process's file descriptors on macOS requires task-port injection
/// which XNU and SIP explicitly prohibit; reports `AccessDenied` honestly after
/// verifying process instance identity.
pub fn close_remote_handle(
    pid: u32,
    _handle_value: u64,
    expected_create_time: u64,
    _expected_object_address: u64,
    _expected_object_type_index: u16,
) -> Result<(), CoreError> {
    if pid == 0 || pid == 1 || pid == std::process::id() {
        return Err(CoreError::AccessDenied);
    }
    if expected_create_time == 0 {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    verify_instance(pid, Some(expected_create_time))?;
    Err(CoreError::AccessDenied)
}

fn read_bsdinfo(pid: u32) -> Option<libc::proc_bsdinfo> {
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let n = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size_of::<libc::proc_bsdinfo>() as i32,
        );
        if n as usize == size_of::<libc::proc_bsdinfo>() { Some(info) } else { None }
    }
}

fn read_entitlement_privileges(pid: u32) -> Vec<ProcessPrivilegeInfo> {
    let mut out = Vec::new();
    let mut path_buf = [0i8; 4096];
    let n = unsafe { libc::proc_pidpath(pid as i32, path_buf.as_mut_ptr().cast(), path_buf.len() as u32) };
    if n <= 0 {
        return out;
    }
    let cstr = unsafe { CStr::from_ptr(path_buf.as_ptr()) };
    let exe_path = cstr.to_string_lossy();
    if exe_path.is_empty() {
        return out;
    }
    unsafe {
        let c_path = std::ffi::CString::new(exe_path.to_string()).unwrap_or_default();
        let cf_path = CFStringCreateWithCString(kCFAllocatorDefault, c_path.as_ptr(), K_CF_STRING_ENCODING_UTF8);
        if cf_path.is_null() { return out; }
        let url = CFURLCreateWithFileSystemPath(kCFAllocatorDefault, cf_path, 0, false);
        CFRelease(cf_path);
        if url.is_null() { return out; }
        let mut code: CFRef = std::ptr::null();
        let s1 = SecStaticCodeCreateWithPath(url, 0, &mut code);
        CFRelease(url);
        if s1 != 0 || code.is_null() { return out; }
        let mut info_raw: *mut c_void = std::ptr::null_mut();
        let s2 = SecCodeCopySigningInformation(code, 1 << 1, &mut info_raw);
        let info: CFRef = info_raw as CFRef;
        CFRelease(code);
        if s2 != 0 || info.is_null() { return out; }
        let ent = CFDictionaryGetValue(info, kSecCodeInfoEntitlementsDict);
        if !ent.is_null() {
            let count = CFDictionaryGetCount(ent).max(0).min(256) as usize;
            if count > 0 {
                let mut keys = vec![std::ptr::null::<c_void>(); count];
                let mut vals = vec![std::ptr::null::<c_void>(); count];
                CFDictionaryGetKeysAndValues(ent, keys.as_mut_ptr(), vals.as_mut_ptr());
                for i in 0..count {
                    let k = keys[i] as CFRef;
                    let v = vals[i] as CFRef;
                    if k.is_null() { continue; }
                    if CFGetTypeID(k) == CFStringGetTypeID() {
                        let mut buf = [0i8; 512];
                        if CFStringGetCString(k, buf.as_mut_ptr(), buf.len() as isize, K_CF_STRING_ENCODING_UTF8) {
                            let name = CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned();
                            let enabled = if v.is_null() { true } else { CFBooleanGetValue(v) };
                            out.push(ProcessPrivilegeInfo {
                                name,
                                enabled,
                                enabled_by_default: enabled,
                            });
                        }
                    }
                }
            }
        }
        CFRelease(info);
    }
    out
}

/// Lists real macOS entitlements and POSIX credential privileges for `pid`.
pub fn list_process_privileges(pid: u32) -> Result<Vec<ProcessPrivilegeInfo>, CoreError> {
    list_process_privileges_for_instance(pid, None)
}

pub fn list_process_privileges_for_instance(
    pid: u32,
    expected_create_time: Option<u64>,
) -> Result<Vec<ProcessPrivilegeInfo>, CoreError> {
    verify_instance(pid, expected_create_time)?;
    let bsd = read_bsdinfo(pid).ok_or(CoreError::NotFound)?;
    let euid = bsd.pbi_uid == 0;
    let ruid = bsd.pbi_ruid == 0;
    let mut out = vec![
        ProcessPrivilegeInfo {
            name: "posix:root-effective-uid".to_owned(),
            enabled: euid,
            enabled_by_default: euid,
        },
        ProcessPrivilegeInfo {
            name: "posix:root-real-uid".to_owned(),
            enabled: ruid,
            enabled_by_default: ruid,
        },
        ProcessPrivilegeInfo {
            name: format!("posix:user-id-{}", bsd.pbi_uid),
            enabled: true,
            enabled_by_default: true,
        },
    ];
    let mut ent = read_entitlement_privileges(pid);
    ent.sort_by(|a, b| a.name.cmp(&b.name));
    out.extend(ent);
    Ok(out)
}

/// POSIX user IDs and code-signing entitlements of another running process cannot
/// be altered dynamically on XNU; verifies instance identity and fails honestly.
pub fn set_process_privilege(
    pid: u32,
    privilege_name: &str,
    enabled: bool,
) -> Result<(), CoreError> {
    let _ = privilege_name;
    set_process_privilege_inner(pid, None, enabled)
}

pub fn set_process_privilege_for_instance(
    pid: u32,
    expected_create_time: u64,
    privilege_name: &str,
    enabled: bool,
) -> Result<(), CoreError> {
    let _ = privilege_name;
    if expected_create_time == 0 {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    set_process_privilege_inner(pid, Some(expected_create_time), enabled)
}

fn set_process_privilege_inner(
    pid: u32,
    expected_create_time: Option<u64>,
    _enabled: bool,
) -> Result<(), CoreError> {
    verify_instance(pid, expected_create_time)?;
    Err(CoreError::AccessDenied)
}

/// Launches a process elevated as root (`System` / `TrustedInstaller` map to macOS root).
///
/// Returns the real spawned process PID. When already running as root (inside the
/// privileged service) spawns directly; otherwise requests native macOS admin
/// authorization via AppleScript `with administrator privileges`.
pub fn launch_as_identity(
    _identity: ElevatedIdentity,
    exe_path: &str,
    args: &str,
    _target_session_id: Option<u32>,
) -> Result<u32, CoreError> {
    if exe_path.trim().is_empty() {
        return Err(CoreError::Win32(ERROR_INVALID_DATA));
    }
    let argv = split_shell_args(args);
    if unsafe { libc::geteuid() } == 0 {
        let child = Command::new(exe_path)
            .args(&argv)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(map_io_error)?;
        return Ok(child.id());
    }

    let shell_cmd = std::iter::once(shell_escape_posix(exe_path))
        .chain(argv.iter().map(|a| shell_escape_posix(a)))
        .collect::<Vec<_>>()
        .join(" ");
    let inner = format!("{shell_cmd} > /dev/null 2>&1 < /dev/null & echo $!");
    let escaped_as = inner.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("do shell script \"{escaped_as}\" with administrator privileges");

    let mut child = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| CoreError::AccessDenied)?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let mut so = String::new();
                if let Some(mut out) = child.stdout.take() {
                    use std::io::Read;
                    let _ = out.read_to_string(&mut so);
                }
                if !st.success() {
                    let code = st.code().unwrap_or(1);
                    if code == 1 || code == -128 || code == 255 {
                        return Err(CoreError::Win32(ERROR_CANCELLED));
                    }
                    return Err(CoreError::AccessDenied);
                }
                if let Some(pid) = parse_last_pid(&so) {
                    return Ok(pid);
                }
                return Err(CoreError::Win32(ERROR_INVALID_DATA));
            }
            Ok(None) => {
                if start.elapsed() >= Duration::from_secs(180) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CoreError::Win32(ERROR_CANCELLED));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => return Err(CoreError::AccessDenied),
        }
    }
}

fn parse_last_pid(s: &str) -> Option<u32> {
    for line in s.lines().rev() {
        let t = line.trim();
        if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(p) = t.parse::<u32>() {
                if p > 0 { return Some(p); }
            }
        }
    }
    None
}

fn map_io_error(e: std::io::Error) -> CoreError {
    match e.kind() {
        std::io::ErrorKind::NotFound => CoreError::Win32(super::codes::ERROR_FILE_NOT_FOUND),
        std::io::ErrorKind::PermissionDenied => CoreError::AccessDenied,
        _ => CoreError::Win32(e.raw_os_error().map(|v| v.unsigned_abs()).unwrap_or(1)),
    }
}

fn shell_escape_posix(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn split_shell_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has_cur = false;
    for ch in s.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => { quote = Some(ch); has_cur = true; }
            None if ch.is_whitespace() => {
                if has_cur || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has_cur = false;
                }
            }
            None => { cur.push(ch); has_cur = true; }
        }
    }
    if has_cur || !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

        #[test]
        fn process_protection_decodes_ppl_type_audit_and_signer_bits() {
            let unprotected = ProcessProtectionInfo::from_raw(0x00);
            assert!(!unprotected.is_protected());
            assert_eq!(unprotected.protection_type, ProtectionType::None);
            assert_eq!(unprotected.signer, ProtectionSigner::None);

            // WinTcb-Light = (6 << 4) | 1 = 0x61
            let wintcb_light = ProcessProtectionInfo::from_raw(0x61);
            assert!(wintcb_light.is_protected());
            assert_eq!(wintcb_light.protection_type, ProtectionType::ProtectedLight);
            assert!(!wintcb_light.audit);
            assert_eq!(wintcb_light.signer, ProtectionSigner::WinTcb);

            // Antimalware-Light with audit bit = (3 << 4) | 0x08 | 1 = 0x39
            let am_light = ProcessProtectionInfo::from_raw(0x39);
            assert_eq!(am_light.protection_type, ProtectionType::ProtectedLight);
            assert!(am_light.audit);
            assert_eq!(am_light.signer, ProtectionSigner::Antimalware);
        }

        #[test]
        fn system_handle_ex_x64_abi_layout_and_parser() {
            #[cfg(target_pointer_width = "64")]
            {
                assert_eq!(size_of::<SystemHandleTableEntryInfoExRaw>(), 40);
                assert_eq!(
                    std::mem::offset_of!(SystemHandleTableEntryInfoExRaw, unique_process_id),
                    8
                );
                assert_eq!(
                    std::mem::offset_of!(SystemHandleTableEntryInfoExRaw, handle_value),
                    16
                );
                assert_eq!(
                    std::mem::offset_of!(SystemHandleTableEntryInfoExRaw, granted_access),
                    24
                );
                assert_eq!(
                    std::mem::offset_of!(SystemHandleTableEntryInfoExRaw, object_type_index),
                    30
                );
                assert_eq!(
                    std::mem::offset_of!(SystemHandleTableEntryInfoExRaw, handle_attributes),
                    32
                );
            }

            let header = size_of::<usize>() * 2;
            let entry = size_of::<SystemHandleTableEntryInfoExRaw>();
            let mut buf = vec![0u8; header + entry * 2];
            buf[..size_of::<usize>()].copy_from_slice(&2usize.to_ne_bytes());

            let e0 = SystemHandleTableEntryInfoExRaw {
                object: 0xffff_1234,
                unique_process_id: 1000,
                handle_value: 0x44,
                granted_access: 0x001f_0001,
                creator_back_trace_index: 0,
                object_type_index: 37,
                handle_attributes: 2,
                reserved: 0,
            };
            let e1 = SystemHandleTableEntryInfoExRaw {
                object: 0xffff_5678,
                unique_process_id: 2000,
                handle_value: 0x88,
                granted_access: 0x0012_019f,
                creator_back_trace_index: 0,
                object_type_index: 15,
                handle_attributes: 0,
                reserved: 0,
            };
            // SAFETY: Writing POD structs into a properly sized byte buffer.
            unsafe {
                std::ptr::write_unaligned(buf.as_mut_ptr().add(header).cast(), e0);
                std::ptr::write_unaligned(buf.as_mut_ptr().add(header + entry).cast(), e1);
            }

            let all = parse_system_handles(&buf, None).unwrap();
            assert_eq!(all.len(), 2);
            let filtered = parse_system_handles(&buf, Some(2000)).unwrap();
            assert_eq!(filtered.len(), 1);
            assert_eq!(filtered[0].handle_value, 0x88);
            assert_eq!(filtered[0].object_type_index, 15);
        }

        #[test]
        fn live_queries_work_on_current_process() {
            let pid = std::process::id();
            let prot = query_process_protection(pid).expect("current process protection query");
            assert!(!prot.is_protected());

            let privs = list_process_privileges(pid).expect("current process privileges");
            assert!(!privs.is_empty());

            let handles = enumerate_system_handles(Some(pid)).expect("current process handles");
            assert!(!handles.is_empty());
        }
}
