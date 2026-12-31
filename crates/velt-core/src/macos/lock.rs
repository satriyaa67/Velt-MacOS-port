//! File and folder open-handle lookup via native libproc vnode descriptor inspection.
//! (macOS uses advisory file locks rather than Windows mandatory sharing locks; processes
//! holding an open file descriptor to the path are the actionable equivalent.)

use crate::macos::ffi;
use crate::ports::list_process_fds;
use crate::{CoreError, ProcessSample};
use std::ffi::CStr;
use std::path::{Path, PathBuf};

pub use crate::macos::models::FileLockerInfo;

const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;
const VNODE_FDINFO_PATH_SIZE: usize = 1200;
const VNODE_PATH_OFFSET: usize = 24 + 152;

pub fn normalize_lock_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest).to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_owned())
    } else {
        trimmed.to_owned()
    };
    PathBuf::from(&expanded)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&expanded))
        .to_string_lossy()
        .into_owned()
}

pub fn parse_lock_paths(raw: &str) -> Vec<String> {
    raw.lines()
        .flat_map(|line| line.split([';', '\n', '\r']).map(str::to_string).collect::<Vec<_>>())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(|s| normalize_lock_path(&s))
        .filter(|s| !s.is_empty())
        .collect()
}

fn fd_vnode_path(pid: u32, fd: i32) -> Option<String> {
    if fd < 0 {
        return None;
    }
    let mut buf = [0u8; VNODE_FDINFO_PATH_SIZE];
    let n = unsafe {
        libc::proc_pidfdinfo(
            pid as i32,
            fd,
            PROC_PIDFDVNODEPATHINFO,
            buf.as_mut_ptr().cast(),
            VNODE_FDINFO_PATH_SIZE as i32,
        )
    };
    if n as usize != VNODE_FDINFO_PATH_SIZE {
        return None;
    }
    let p = unsafe { CStr::from_ptr(buf.as_ptr().add(VNODE_PATH_OFFSET) as *const i8) };
    let s = p.to_str().ok()?;
    if s.is_empty() {
        None
    } else {
        Some(s.to_owned())
    }
}

pub(crate) fn process_open_paths(pid: u32) -> Vec<(i32, String)> {
    let mut out = Vec::new();
    for fd in list_process_fds(pid) {
        if fd.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32 {
            if let Some(path) = fd_vnode_path(pid, fd.proc_fd) {
                out.push((fd.proc_fd, path));
            }
        }
    }
    out
}

fn path_matches(open_path: &str, target: &str) -> bool {
    if open_path == target {
        return true;
    }
    let target_is_dir = Path::new(target).is_dir() || target.ends_with('/');
    let trimmed = target.trim_end_matches('/');
    target_is_dir && open_path.starts_with(&format!("{trimmed}/"))
}

pub fn find_file_lockers(path: &str) -> Result<Vec<FileLockerInfo>, CoreError> {
    let procs = crate::SystemCollector::new_fast()
        .ok()
        .and_then(|mut c| c.collect_fast_initial().ok())
        .map(|s| s.processes)
        .unwrap_or_default();
    find_file_lockers_with_processes(path, &procs)
        .map_err(|e| if e.contains("denied") { CoreError::AccessDenied } else { CoreError::NotFound })
}

pub fn format_lock_error(err: &CoreError) -> String {
    err.to_string()
}

pub fn find_file_lockers_with_processes(
    path: &str,
    processes: &[ProcessSample],
) -> Result<Vec<FileLockerInfo>, String> {
    find_lockers_for_paths(&[path.to_owned()], processes)
}

pub fn find_lockers_for_paths(
    paths: &[String],
    processes: &[ProcessSample],
) -> Result<Vec<FileLockerInfo>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let targets: Vec<String> = paths.iter().map(|p| normalize_lock_path(p)).filter(|p| !p.is_empty()).collect();
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let mut pids: Vec<u32> = processes.iter().map(|p| p.pid).filter(|p| *p > 0).collect();
    if pids.is_empty() {
        // Enumerate system PIDs if caller passed an empty process snapshot.
        unsafe {
            const PROC_ALL_PIDS_T: u32 = 1;
            let count = libc::proc_listpids(PROC_ALL_PIDS_T, 0, std::ptr::null_mut(), 0);
            if count > 0 {
                let mut buf = vec![0i32; (count as usize / 4) + 64];
                let n = libc::proc_listpids(PROC_ALL_PIDS_T, 0, buf.as_mut_ptr().cast(), (buf.len() * 4) as i32);
                if n > 0 {
                    pids = buf[..(n as usize / 4)].iter().map(|p| *p as u32).filter(|p| *p > 0).collect();
                }
            }
        }
    }
    let proc_names: std::collections::HashMap<u32, &str> =
        processes.iter().map(|p| (p.pid, p.name.as_str())).collect();
    let s = &crate::i18n::strings().core;
    let mut out: Vec<FileLockerInfo> = Vec::new();
    for pid in pids {
        if pid == std::process::id() {
            continue;
        }
        let fds = list_process_fds(pid);
        if fds.is_empty() {
            continue;
        }
        let mut matched_targets = Vec::new();
        for fd in fds {
            if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
                continue;
            }
            let Some(open_path) = fd_vnode_path(pid, fd.proc_fd) else { continue };
            for target in &targets {
                if path_matches(&open_path, target) && !matched_targets.contains(target) {
                    matched_targets.push(target.clone());
                }
            }
        }
        for target in matched_targets {
            out.push(FileLockerInfo {
                pid,
                create_time: ffi::process_create_time_ft(pid).unwrap_or(0),
                process_name: proc_names
                    .get(&pid)
                    .map_or_else(|| format!("PID {pid}"), |n| (*n).to_owned()),
                service_name: String::new(),
                app_type: s.lock_type_process_image,
                matched_target: target,
            });
        }
    }
    out.sort_by(|a, b| a.process_name.cmp(&b.process_name).then(a.pid.cmp(&b.pid)));
    if out.is_empty() && paths.iter().any(|p| !Path::new(p).exists()) {
        return Err(s.lock_err_invalid_path.to_owned());
    }
    Ok(out)
}
