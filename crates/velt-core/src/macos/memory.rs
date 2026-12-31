//! Native macOS memory accounting (`host_statistics64` / `vm.swapusage`) and memory relief.

pub use crate::macos::models::{
    MemoryCleanLogEntry, MemoryCleanMode, MemoryCleanReport, MemoryCleanTargets, MemoryOverview,
    MemoryCompressionStatus,
};

use crate::CoreError;
use crate::macos::ffi;

pub const MAX_CLEAN_LOG_ENTRIES: usize = 30;

unsafe extern "C" {
    fn malloc_default_zone() -> *mut std::ffi::c_void;
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
}

/// Reads Mach `vm_statistics64` counters and returns `(vm_stats, page_size, total_phys)`.
pub(crate) fn read_vm_stats() -> Option<(libc::vm_statistics64, u64, u64)> {
    unsafe {
        let mut stats: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let kr = libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            (&mut stats as *mut libc::vm_statistics64).cast(),
            &mut count,
        );
        if kr != 0 {
            return None;
        }
        let page_size = libc::sysconf(libc::_SC_PAGESIZE).max(4096) as u64;
        let total = ffi::sysctl_u64("hw.memsize").unwrap_or(0);
        Some((stats, page_size, total))
    }
}

pub(crate) fn compressed_bytes() -> Option<u64> {
    let (stats, page, _) = read_vm_stats()?;
    Some(stats.compressor_page_count as u64 * page)
}

pub(crate) fn memory_usage_pair() -> (u64, u64) {
    let overview = query_memory_overview();
    (overview.phys_used_bytes, overview.phys_total_bytes)
}

pub fn query_memory_overview() -> MemoryOverview {
    let Some((stats, page, total)) = read_vm_stats() else {
        return MemoryOverview::default();
    };
    // Activity Monitor's canonical breakdown: App Memory + Wired + Compressed.
    let app_pages = (stats.internal_page_count as u64).saturating_sub(stats.purgeable_count as u64);
    let app_bytes = app_pages.saturating_mul(page);
    let wired_bytes = (stats.wire_count as u64).saturating_mul(page);
    let compressed = (stats.compressor_page_count as u64).saturating_mul(page);
    let used = app_bytes.saturating_add(wired_bytes).saturating_add(compressed).min(total);
    let avail = total.saturating_sub(used);
    let cache = (stats.external_page_count as u64)
        .saturating_add(stats.purgeable_count as u64)
        .saturating_mul(page);

    // vm.swapusage: three leading u64 counters (xsu_total, xsu_avail, xsu_used).
    let mut swap = [0u64; 3];
    let mut swap_len = std::mem::size_of_val(&swap);
    let cname = std::ffi::CString::new("vm.swapusage").unwrap();
    let swap_ok = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            swap.as_mut_ptr().cast(),
            &mut swap_len,
            std::ptr::null_mut(),
            0,
        ) == 0
            && swap_len >= 24
    };
    let (swap_total, swap_used) = if swap_ok {
        (swap[0], swap[2])
    } else {
        (0, 0)
    };
    let commit_total = (stats.internal_page_count as u64).saturating_mul(page);
    MemoryOverview {
        phys_total_bytes: total,
        phys_avail_bytes: avail,
        phys_used_bytes: used,
        commit_total_bytes: commit_total,
        commit_limit_bytes: total.saturating_add(swap_total).max(swap_used),
        system_cache_bytes: cache,
        kernel_paged_bytes: 0,
        kernel_nonpaged_bytes: wired_bytes,
        compressed_bytes: Some(compressed),
    }
}

pub fn memory_usage_percent(used_bytes: u64, total_bytes: u64) -> u8 {
    if total_bytes == 0 {
        return 0;
    }
    ((used_bytes as f64 / total_bytes as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

pub fn format_freed_bytes(bytes: u64) -> String {
    let mut out = String::new();
    write_freed_bytes(&mut out, bytes);
    out
}

pub fn write_freed_bytes(out: &mut String, bytes: u64) {
    crate::write_bytes_unit(out, bytes, crate::ByteUnit::Legacy);
}

fn mode_label(mode: MemoryCleanMode) -> &'static str {
    let s = &crate::i18n::strings().core;
    match mode {
        MemoryCleanMode::Gentle => s.mem_mode_gentle,
        MemoryCleanMode::Deep => s.mem_mode_deep,
    }
}

fn compute_report(
    mode: MemoryCleanMode,
    before_used: u64,
    after_used: u64,
    total_phys: u64,
    elevated_needed: bool,
) -> MemoryCleanReport {
    let freed_bytes = before_used.saturating_sub(after_used);
    let before_pct = memory_usage_percent(before_used, total_phys);
    let after_pct = memory_usage_percent(after_used, total_phys);
    let s = &crate::i18n::strings().core;
    let message = if elevated_needed {
        s.mem_clean_admin_required.to_owned()
    } else if freed_bytes > 0 {
        format!(
            "{}{}{}{before_pct}{}{after_pct}{}",
            s.mem_clean_freed_prefix,
            format_freed_bytes(freed_bytes),
            s.mem_clean_freed_open_paren,
            s.mem_clean_freed_arrow,
            s.mem_clean_freed_close_paren,
        )
    } else {
        format!(
            "{}{}{}{after_pct}{}",
            s.mem_clean_done_prefix,
            mode_label(mode),
            s.mem_clean_done_mid,
            s.mem_clean_done_suffix,
        )
    };
    MemoryCleanReport {
        mode,
        before_used,
        after_used,
        freed_bytes,
        before_pct,
        after_pct,
        elevated_needed,
        message,
    }
}

pub fn clean_system_memory(mode: MemoryCleanMode) -> MemoryCleanReport {
    clean_system_memory_with_targets(mode, MemoryCleanTargets::from_mode(mode))
}

pub fn clean_system_memory_with_targets(
    mode: MemoryCleanMode,
    targets: MemoryCleanTargets,
) -> MemoryCleanReport {
    clean_system_memory_with_targets_status(mode, targets).0
}

pub fn clean_system_memory_with_targets_status(
    mode: MemoryCleanMode,
    targets: MemoryCleanTargets,
) -> (MemoryCleanReport, bool) {
    let (before_used, total_phys) = memory_usage_pair();
    let any_requested = targets.working_sets
        || targets.low_priority_standby
        || targets.standby_list
        || targets.system_file_cache
        || targets.modified_page_list
        || targets.combine_pages;
    let mut all_ok = any_requested;
    let mut privileged_denied = false;

    if targets.working_sets {
        unsafe {
            let zone = malloc_default_zone();
            if zone.is_null() {
                all_ok = false;
            } else {
                malloc_zone_pressure_relief(zone, 0);
            }
        }
    }

    let want_purge = targets.system_file_cache
        || targets.standby_list
        || targets.low_priority_standby
        || targets.modified_page_list
        || targets.combine_pages;
    if want_purge {
        let r = std::process::Command::new("/usr/sbin/purge")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output();
        match r {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                all_ok = false;
                privileged_denied = true;
                let _ = out;
            }
            Err(_) => {
                all_ok = false;
            }
        }
    }

    // Brief settle window so vm_statistics64 reflects purged pages.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let (after_used, _) = memory_usage_pair();
    let elevated_needed = privileged_denied && unsafe { libc::geteuid() != 0 };
    (
        compute_report(
            mode,
            before_used,
            after_used,
            total_phys,
            privileged_denied,
        ),
        all_ok && !elevated_needed,
    )
}

pub fn flush_system_file_cache_result() -> Result<(), CoreError> {
    let out = std::process::Command::new("/usr/sbin/purge")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| CoreError::NotFound)?;
    if out.success() {
        Ok(())
    } else if unsafe { libc::geteuid() } != 0 {
        Err(CoreError::AccessDenied)
    } else {
        Err(CoreError::Win32(out.code().unwrap_or(1).max(1) as u32))
    }
}

fn clean_history_file_path() -> Option<std::path::PathBuf> {
    crate::settings::app_data_dir().map(|dir| dir.join("clean_history.json"))
}

fn clean_trigger_from_token(token: &str) -> &'static str {
    let s = &crate::i18n::strings().core;
    match token.trim().trim_matches('"') {
        "托盘" | "Tray" | "tray" => s.trigger_tray,
        "阈值" | "Threshold" | "threshold" => s.trigger_threshold,
        "定时" | "Scheduled" | "scheduled" => s.trigger_scheduled,
        "快捷键" | "Hotkey" | "hotkey" => s.trigger_hotkey,
        "浮窗" | "Overlay" | "Pill" | "pill" => s.trigger_pill,
        "任务栏" | "Taskbar" | "taskbar" => s.trigger_taskbar,
        _ => s.trigger_manual,
    }
}

pub fn load_clean_history() -> Vec<MemoryCleanLogEntry> {
    let Some(path) = clean_history_file_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(&text) else {
        return Vec::new();
    };
    items
        .into_iter()
        .take(MAX_CLEAN_LOG_ENTRIES)
        .filter_map(|v| {
            let obj = v.as_object()?;
            let t = obj.get("t")?.as_u64()?;
            let trigger = obj
                .get("src")
                .and_then(|x| x.as_str())
                .map(clean_trigger_from_token)
                .unwrap_or(crate::i18n::strings().core.trigger_manual);
            let before_pct = obj.get("before").and_then(|x| x.as_u64()).unwrap_or(0).min(100) as u8;
            let after_pct = obj.get("after").and_then(|x| x.as_u64()).unwrap_or(0).min(100) as u8;
            let freed_bytes = obj.get("freed").and_then(|x| x.as_u64()).unwrap_or(0);
            Some(MemoryCleanLogEntry {
                timestamp_unix: t,
                trigger,
                before_pct,
                after_pct,
                freed_bytes,
            })
        })
        .collect()
}

pub fn save_clean_history(entries: &[MemoryCleanLogEntry]) -> Result<(), CoreError> {
    let path = clean_history_file_path().ok_or(CoreError::NotFound)?;
    let arr: Vec<serde_json::Value> = entries
        .iter()
        .take(MAX_CLEAN_LOG_ENTRIES)
        .map(|e| {
            serde_json::json!({
                "t": e.timestamp_unix,
                "src": e.trigger,
                "before": e.before_pct,
                "after": e.after_pct,
                "freed": e.freed_bytes,
            })
        })
        .collect();
    let bytes = serde_json::to_vec_pretty(&arr).map_err(|e| CoreError::Win32(e.to_string().len() as u32))?;
    crate::atomic_write_file(&path, &bytes).map_err(|e| CoreError::Win32(e.raw_os_error().unwrap_or(1).unsigned_abs()))
}
