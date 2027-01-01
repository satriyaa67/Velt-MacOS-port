//! Task Manager replacement registration mapped to macOS Task Monitor replacement shortcut
//! ownership (Ctrl+Shift+Esc global hotkey owned by Velt). Persisted in Velt's Application Support.

pub use crate::macos::models::{IfeoChangeError, IfeoRegistration, IfeoRemoveOutcome};

use crate::{CoreError, macos::ffi};
use std::path::PathBuf;

fn state_file() -> Option<PathBuf> {
    crate::app_data_dir().map(|d| d.join("taskmgr_replacement.json"))
}

pub fn is_elevated() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn query_elevation() -> Option<bool> {
    Some(is_elevated())
}

pub fn query_taskmgr_replacement() -> Result<IfeoRegistration, CoreError> {
    let Some(path) = state_file() else {
        return Err(CoreError::NotFound);
    };
    if !path.is_file() {
        return Ok(IfeoRegistration::Missing);
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| CoreError::Win32(e.raw_os_error().unwrap_or(1).unsigned_abs()))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| CoreError::Win32(13))?;
    let enabled = json
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !enabled {
        return Ok(IfeoRegistration::Missing);
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let registered = json.get("debugger").and_then(|v| v.as_str()).unwrap_or("");
    // Treat the same app bundle or binary path as CurrentVelt.
    if registered == exe
        || (ffi::app_bundle_for_exe(registered).is_some()
            && ffi::app_bundle_for_exe(registered) == ffi::app_bundle_for_exe(&exe))
    {
        Ok(IfeoRegistration::CurrentVelt)
    } else {
        Ok(IfeoRegistration::Other)
    }
}

pub fn is_taskmgr_replaced() -> bool {
    matches!(
        query_taskmgr_replacement(),
        Ok(IfeoRegistration::CurrentVelt)
    )
}

pub fn needs_ifeo_sync(debugger: &str, current_exe: &str) -> bool {
    debugger.is_empty() || debugger != current_exe
}

pub fn sync_taskmgr_replacement_if_needed() {
    // On macOS replacement ownership is persisted in taskmgr_replacement.json and driven
    // by the global Ctrl+Shift+Esc Carbon hotkey. Keep `debugger` pointing at this binary
    // after an app bundle move/update so `is_taskmgr_replaced()` stays true.
    let Some(path) = state_file() else { return };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    if !json
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return;
    }
    let debugger = json.get("debugger").and_then(|v| v.as_str()).unwrap_or("");
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let current = exe.to_string_lossy();
    let same_bundle = !debugger.is_empty()
        && ffi::app_bundle_for_exe(debugger).is_some()
        && ffi::app_bundle_for_exe(debugger) == ffi::app_bundle_for_exe(&current);
    if needs_ifeo_sync(debugger, &current) && !same_bundle {
        let _ = set_taskmgr_replacement(true);
    }
}

pub fn remove_taskmgr_replacement() -> Result<IfeoRemoveOutcome, IfeoChangeError> {
    let path = state_file().ok_or(IfeoChangeError::Write(CoreError::NotFound))?;
    if !path.is_file() {
        return Ok(IfeoRemoveOutcome::Missing);
    }
    let current = query_taskmgr_replacement().map_err(IfeoChangeError::Write)?;
    if current == IfeoRegistration::Other {
        return Ok(IfeoRemoveOutcome::Foreign);
    }
    std::fs::remove_file(&path).map_err(|e| {
        IfeoChangeError::Write(CoreError::Win32(
            e.raw_os_error().unwrap_or(1).unsigned_abs(),
        ))
    })?;
    Ok(IfeoRemoveOutcome::Removed)
}

pub fn set_taskmgr_replacement(enable: bool) -> Result<(), IfeoChangeError> {
    if !enable {
        remove_taskmgr_replacement()?;
        return Ok(());
    }
    let path = state_file().ok_or(IfeoChangeError::Write(CoreError::NotFound))?;
    let exe = std::env::current_exe().map_err(|e| {
        IfeoChangeError::Write(CoreError::Win32(
            e.raw_os_error().unwrap_or(1).unsigned_abs(),
        ))
    })?;
    let json = serde_json::json!({
        "enabled": true,
        "debugger": exe.to_string_lossy(),
    });
    let bytes = serde_json::to_vec_pretty(&json).unwrap_or_default();
    crate::atomic_write_file(&path, &bytes).map_err(|e| {
        IfeoChangeError::Write(CoreError::Win32(
            e.raw_os_error().unwrap_or(1).unsigned_abs(),
        ))
    })?;
    match query_taskmgr_replacement() {
        Ok(IfeoRegistration::CurrentVelt) => Ok(()),
        Ok(_) => Err(IfeoChangeError::Verify(None)),
        Err(e) => Err(IfeoChangeError::Verify(Some(e))),
    }
}
