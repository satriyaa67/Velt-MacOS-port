//! macOS code signature verification via Security.framework and SHA-256 via CommonCrypto.

pub use crate::macos::models::{SignatureStatus, TrustReport, virustotal_file_url};

use crate::CoreError;
use crate::macos::ffi::*;
use std::ffi::c_void;
use std::path::Path;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecStaticCodeCreateWithPath(path: *const c_void, flags: u32, code: *mut *mut c_void) -> i32;
    fn SecStaticCodeCheckValidityWithErrors(
        code: *const c_void,
        flags: u32,
        requirement: *const c_void,
        errors: *mut *mut c_void,
    ) -> i32;
    fn SecCodeCopySigningInformation(
        code: *const c_void,
        flags: u32,
        info: *mut *mut c_void,
    ) -> i32;
    fn SecCopyErrorMessageString(status: i32, reserved: *const c_void) -> *const c_void;
}

const ERR_SEC_CS_UNSIGNED: i32 = -67062;
const ERR_SEC_CS_NO_SUCH_CODE: i32 = -67050;

pub fn compute_file_sha256(path: &str) -> Result<String, CoreError> {
    file_sha256(Path::new(path)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => CoreError::NotFound,
        std::io::ErrorKind::PermissionDenied => CoreError::AccessDenied,
        _ => CoreError::Win32(e.raw_os_error().unwrap_or(1).unsigned_abs()),
    })
}

fn check_path_anomaly(exe_path: &str, process_name: &str) -> Option<String> {
    let base = process_name.rsplit('/').next().unwrap_or(process_name);
    let core_name = matches!(
        base.to_ascii_lowercase().as_str(),
        "kernel_task" | "launchd" | "windowserver" | "finder" | "dock" | "loginwindow"
    );
    if core_name
        && !(exe_path.starts_with("/System/")
            || exe_path.starts_with("/usr/")
            || exe_path.is_empty())
    {
        return Some(format!(
            "System process name '{base}' running outside system directories"
        ));
    }
    None
}

pub fn verify_process_trust(exe_path: &str, process_name: &str) -> TrustReport {
    let path_anomaly = check_path_anomaly(exe_path, process_name);
    if exe_path.is_empty() {
        return TrustReport {
            status: SignatureStatus::Unknown,
            signer: None,
            path_anomaly,
        };
    }
    unsafe {
        let pool = autorelease_pool_new();
        let cf_path = cfstring_from_str(exe_path);
        // CFURLCreateWithFileSystemPath(allocator, path, kCFURLPOSIXPathStyle=0, isDirectory=false)
        unsafe extern "C" {
            fn CFURLCreateWithFileSystemPath(
                alloc: *const c_void,
                path: *const c_void,
                style: usize,
                isDirectory: bool,
            ) -> *const c_void;
        }
        let url = CFURLCreateWithFileSystemPath(kCFAllocatorDefault, cf_path, 0, false);
        CFRelease(cf_path);
        if url.is_null() {
            msg_void0(pool, b"drain\0");
            return TrustReport {
                status: SignatureStatus::Unknown,
                signer: None,
                path_anomaly,
            };
        }
        let mut code: *mut c_void = std::ptr::null_mut();
        let create_status = SecStaticCodeCreateWithPath(url, 0, &mut code);
        CFRelease(url);
        if create_status != 0 || code.is_null() {
            msg_void0(pool, b"drain\0");
            return TrustReport {
                status: if create_status == ERR_SEC_CS_NO_SUCH_CODE {
                    SignatureStatus::Unsigned
                } else {
                    SignatureStatus::Unknown
                },
                signer: None,
                path_anomaly,
            };
        }

        let mut err_info: *mut c_void = std::ptr::null_mut();
        let validity =
            SecStaticCodeCheckValidityWithErrors(code, 0, std::ptr::null(), &mut err_info);
        let status = if validity == 0 {
            SignatureStatus::Verified
        } else if validity == ERR_SEC_CS_UNSIGNED {
            SignatureStatus::Unsigned
        } else {
            let msg = if !err_info.is_null() {
                let desc = CFCopyDescription(err_info);
                let s = string_from_cfstring(desc);
                if !desc.is_null() {
                    CFRelease(desc);
                }
                s
            } else {
                let s_ref = SecCopyErrorMessageString(validity, std::ptr::null());
                let text = string_from_cfstring(s_ref);
                if !s_ref.is_null() {
                    CFRelease(s_ref);
                }
                if text.is_empty() {
                    format!("Code signature validation failed ({validity})")
                } else {
                    text
                }
            };
            SignatureStatus::Invalid(msg)
        };
        if !err_info.is_null() {
            CFRelease(err_info);
        }

        let mut info_dict: *mut c_void = std::ptr::null_mut();
        // kSecCSSigningInformation = 1 << 1: request detailed signing info (TeamIdentifier, etc.).
        const K_SEC_CS_SIGNING_INFORMATION: u32 = 1 << 1;
        let signer =
            if SecCodeCopySigningInformation(code, K_SEC_CS_SIGNING_INFORMATION, &mut info_dict)
                == 0
                && !info_dict.is_null()
            {
                let team_key = cfstring_from_str("TeamIdentifier");
                let id_key = cfstring_from_str("Identifier");
                let team = CFDictionaryGetValue(info_dict as *const c_void, team_key);
                let ident = CFDictionaryGetValue(info_dict as *const c_void, id_key);
                let team_s = if team.is_null() {
                    String::new()
                } else {
                    string_from_cfstring(team)
                };
                let id_s = if ident.is_null() {
                    String::new()
                } else {
                    string_from_cfstring(ident)
                };
                CFRelease(team_key);
                CFRelease(id_key);
                CFRelease(info_dict);
                if !team_s.is_empty() && !id_s.is_empty() {
                    Some(format!("{team_s} ({id_s})"))
                } else if !id_s.is_empty() {
                    Some(id_s)
                } else if !team_s.is_empty() {
                    Some(team_s)
                } else {
                    None
                }
            } else {
                None
            };

        CFRelease(code);
        msg_void0(pool, b"drain\0");
        TrustReport {
            status,
            signer,
            path_anomaly,
        }
    }
}
