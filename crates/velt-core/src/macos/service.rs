//! Native macOS launchd service enumeration and control (`launchctl` domains, jobs and plists).

pub use crate::macos::models::{ServiceInfo, ServiceStartType, ServiceStatus};

use crate::CoreError;
use crate::macos::ffi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn candidate_dirs() -> Vec<(PathBuf, bool)> {
    let mut dirs = vec![
        (PathBuf::from("/Library/LaunchDaemons"), false),
        (PathBuf::from("/Library/LaunchAgents"), true),
    ];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push((home.join("Library/LaunchAgents"), true));
    }
    dirs
}

struct DomainSnapshot {
    /// label -> (pid > 0 if running, disabled in launchctl)
    jobs: HashMap<String, (Option<u32>, bool, bool)>,
}

fn snapshot_domain(domain: &str) -> DomainSnapshot {
    let mut jobs = HashMap::new();
    if let Ok(out) = ffi::run_output("/bin/launchctl", &["print", domain]) {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(start) = text.find("services = {") {
            let rest = &text[start + "services = {".len()..];
            let end = rest.find("\n\t}").unwrap_or(rest.len());
            for line in rest[..end].lines() {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 3 {
                    let label = cols[cols.len() - 1].to_owned();
                    let pid = cols[0].parse::<u32>().ok().filter(|p| *p > 0);
                    jobs.insert(label, (pid, false, true));
                }
            }
        }
    }
    if let Ok(out) = ffi::run_output("/bin/launchctl", &["print-disabled", domain]) {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            let Some((lhs, rhs)) = line.split_once("=>") else {
                continue;
            };
            let label = lhs.trim().trim_matches('"').to_owned();
            if label.is_empty() || label == "disabled services" {
                continue;
            }
            let disabled = matches!(rhs.trim(), "disabled" | "1" | "true");
            if let Some(entry) = jobs.get_mut(&label) {
                entry.1 = disabled;
            } else {
                jobs.insert(label, (None, disabled, false));
            }
        }
    }
    DomainSnapshot { jobs }
}

fn read_label(plist: &serde_json::Value, fallback: &str) -> String {
    plist
        .get("Label")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

pub fn list_services() -> Result<Vec<ServiceInfo>, CoreError> {
    let uid = unsafe { libc::geteuid() };
    let gui_domain = format!("gui/{uid}");
    let gui_snap = snapshot_domain(&gui_domain);
    let sys_snap = if uid == 0 {
        snapshot_domain("system")
    } else {
        // Non-root users cannot print the system domain details on modern macOS, but
        // print-disabled and plist files plus ps PIDs still expose status. Use a cached
        // `launchctl print system` attempt; empty snapshot is fine.
        snapshot_domain("system")
    };
    let ps_pids = system_job_pids();

    let mut by_name: HashMap<String, (PathBuf, bool)> = HashMap::new();
    for (dir, is_user_domain) in candidate_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "plist") {
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let fallback = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let label = ffi::read_plist(&path)
                .map(|p| read_label(&p, &fallback))
                .unwrap_or(fallback);
            // Prefer the first source for duplicate labels (system daemons before user).
            by_name.entry(label).or_insert((path, is_user_domain));
        }
    }

    let mut out = Vec::with_capacity(by_name.len());
    for (label, (path, is_user_domain)) in by_name {
        let plist = ffi::read_plist(&path).unwrap_or(serde_json::Value::Null);
        let display_name = plist
            .get("DisplayName")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&label)
            .to_owned();
        let desc = plist
            .get("Description")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                plist
                    .get("Program")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| {
                plist
                    .get("ProgramArguments")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_str())
                    .unwrap_or(&label)
                    .to_owned()
            });
        let (snap, domain) = if is_user_domain {
            (&gui_snap, gui_domain.as_str())
        } else {
            (&sys_snap, "system")
        };
        let entry = snap.jobs.get(&label);
        let disabled = entry.is_some_and(|e| e.1)
            || plist
                .get("Disabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let pid = entry
            .and_then(|e| e.0)
            .or_else(|| ps_pids.get(&label).copied());
        let run_at_load = plist
            .get("RunAtLoad")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let keep_alive = plist.get("KeepAlive").is_some_and(|v| {
            v.as_bool().unwrap_or(false) || v.as_object().is_some_and(|o| !o.is_empty())
        });
        let start_type = if disabled {
            ServiceStartType::Disabled
        } else if run_at_load || keep_alive {
            ServiceStartType::Auto
        } else {
            ServiceStartType::Manual
        };
        let status = if pid.is_some() {
            ServiceStatus::Running
        } else {
            ServiceStatus::Stopped
        };
        let _ = domain;
        out.push(ServiceInfo {
            name: label,
            display_name,
            pid,
            status,
            start_type,
            description: desc,
        });
    }
    out.sort_by(|a, b| {
        a.display_name
            .to_lowercase()
            .cmp(&b.display_name.to_lowercase())
            .then(a.name.cmp(&b.name))
    });
    Ok(out)
}

fn plist_program(plist: &serde_json::Value) -> Option<String> {
    if let Some(p) = plist
        .get("Program")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(p.to_owned());
    }
    plist
        .get("ProgramArguments")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(crate) fn running_pids_by_exe() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        // SAFETY: proc_listpids byte count query then bounded buffer fill; proc_pidpath per PID.
        let bytes = libc::proc_listpids(1, 0, std::ptr::null_mut(), 0);
        if bytes <= 0 {
            return out;
        }
        let mut pids = vec![0i32; (bytes as usize / 4) + 64];
        let got = libc::proc_listpids(1, 0, pids.as_mut_ptr().cast(), (pids.len() * 4) as i32);
        if got <= 0 {
            return out;
        }
        let count = (got as usize / 4).min(pids.len());
        for &pid in &pids[..count] {
            if pid <= 0 {
                continue;
            }
            let mut buf = [0u8; 4096];
            let n = libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32);
            if n <= 0 {
                continue;
            }
            let exe = std::ffi::CStr::from_ptr(buf.as_ptr().cast())
                .to_string_lossy()
                .into_owned();
            if !exe.is_empty() {
                out.push((pid as u32, exe));
            }
        }
    }
    out
}

pub(crate) fn find_running_pid_for_program(program: &Path) -> Option<u32> {
    if program.as_os_str().is_empty() {
        return None;
    }
    let want_str = program.to_string_lossy().into_owned();
    let want_canon = std::fs::canonicalize(program).ok();
    for (pid, exe) in running_pids_by_exe() {
        if exe == want_str {
            return Some(pid);
        }
        if let Some(wc) = &want_canon {
            if std::fs::canonicalize(&exe).ok().as_ref() == Some(wc) {
                return Some(pid);
            }
        }
    }
    None
}

fn system_job_pids() -> HashMap<String, u32> {
    // Non-root callers cannot read `launchctl print system`; resolve LaunchDaemon PIDs
    // from live process executable paths (`proc_pidpath`) matched to daemon plists.
    let mut by_label = HashMap::new();
    let Ok(rd) = std::fs::read_dir("/Library/LaunchDaemons") else {
        return by_label;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "plist") || !path.is_file() {
            continue;
        }
        let Some(plist) = ffi::read_plist(&path) else {
            continue;
        };
        let fallback = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let label = read_label(&plist, &fallback);
        if let Some(program) = plist_program(&plist) {
            if let Some(pid) = find_running_pid_for_program(Path::new(&program)) {
                by_label.insert(label, pid);
            }
        }
    }
    by_label
}

fn find_service_plist(name: &str) -> Option<(PathBuf, String)> {
    let domain_gui = ffi::launchd_domain(true);
    for (dir, is_user_domain) in candidate_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "plist") || !path.is_file() {
                continue;
            }
            let fallback = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let label = ffi::read_plist(&path)
                .map(|p| read_label(&p, &fallback))
                .unwrap_or(fallback);
            if label == name || path.file_stem().is_some_and(|s| s == name) {
                let domain = if is_user_domain {
                    domain_gui.clone()
                } else {
                    "system".to_owned()
                };
                return Some((path, domain));
            }
        }
    }
    None
}

fn launchctl(args: &[&str], domain: &str) -> Result<(), CoreError> {
    let mut full = Vec::with_capacity(args.len() + 1);
    full.push(args[0]);
    full.extend_from_slice(&args[1..]);
    let out = std::process::Command::new("/bin/launchctl")
        .args(&full)
        .env("VELT_DOMAIN_HINT", domain)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|_| CoreError::NotFound)?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    if stderr.contains("operation not permitted")
        || stderr.contains("permission denied")
        || stderr.contains("could not find domain")
            && domain.starts_with("system")
            && unsafe { libc::geteuid() } != 0
    {
        return Err(CoreError::AccessDenied);
    }
    Err(CoreError::Win32(
        out.status.code().unwrap_or(1).unsigned_abs() as u32,
    ))
}

fn is_loaded_running(name: &str, domain: &str) -> bool {
    let target = format!("{domain}/{name}");
    if let Ok(out) = ffi::run_output("/bin/launchctl", &["print", &target]) {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if text.contains("state = running")
                || text.lines().any(|l| l.trim_start().starts_with("pid = "))
            {
                return true;
            }
        }
    }
    false
}

pub fn start_service(name: &str) -> Result<(), CoreError> {
    let (path, domain) = find_service_plist(name).ok_or_else(|| {
        // Dynamic service without plist on disk: try kickstart directly.
        CoreError::NotFound
    })?;
    let domain_label = format!("{domain}/{name}");
    if is_loaded_running(name, &domain) {
        return Ok(());
    }
    let path_s = path.to_string_lossy();
    let boot = std::process::Command::new("/bin/launchctl")
        .args(["bootstrap", &domain, path_s.as_ref()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|_| CoreError::NotFound)?;
    if !boot.status.success() {
        let err = String::from_utf8_lossy(&boot.stderr).to_ascii_lowercase();
        // Already bootstrapped -> kickstart; not permitted -> surface access error.
        if err.contains("operation not permitted") || err.contains("permission denied") {
            return Err(CoreError::AccessDenied);
        }
        let _ = launchctl(&["kickstart", &domain_label], &domain);
    } else {
        let _ = launchctl(&["kickstart", &domain_label], &domain);
    }
    std::thread::sleep(Duration::from_millis(150));
    Ok(())
}

pub fn observe_service_start(name: &str, timeout: Duration) -> Result<ServiceStatus, CoreError> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(list) = list_services() {
            if let Some(s) = list.into_iter().find(|s| s.name == name) {
                if s.status == ServiceStatus::Running {
                    return Ok(ServiceStatus::Running);
                }
            }
        }
        if Instant::now() >= deadline {
            return Ok(ServiceStatus::Stopped);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn stop_service(name: &str) -> Result<(), CoreError> {
    let (domain, target) = if let Some((_, d)) = find_service_plist(name) {
        let t = format!("{d}/{name}");
        (d, t)
    } else {
        let d = "system".to_owned();
        let t = format!("{d}/{name}");
        (d, t)
    };
    let _ = &domain;
    let out = std::process::Command::new("/bin/launchctl")
        .args(["bootout", &target])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|_| CoreError::NotFound)?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    if err.contains("operation not permitted") || err.contains("permission denied") {
        return Err(CoreError::AccessDenied);
    }
    // Not loaded already -> treat stop as succeeded if no pid is running.
    if err.contains("could not find service")
        || err.contains("no such process")
        || err.contains("113")
    {
        return Ok(());
    }
    // For running KeepAlive jobs bootout is authoritative; fallback to `stop`.
    if ffi::run_status("/bin/launchctl", &["stop", &target]) {
        Ok(())
    } else {
        Err(CoreError::Win32(
            out.status.code().unwrap_or(1).unsigned_abs() as u32,
        ))
    }
}

pub fn restart_service(name: &str) -> Result<(), CoreError> {
    let domain = find_service_plist(name)
        .map(|(_, d)| d)
        .unwrap_or_else(|| "system".to_owned());
    let target = format!("{domain}/{name}");
    if ffi::run_status("/bin/launchctl", &["kickstart", "-k", &target]) {
        return Ok(());
    }
    stop_service(name)?;
    std::thread::sleep(Duration::from_millis(200));
    start_service(name)
}

pub fn delete_service(name: &str) -> Result<(), CoreError> {
    let (path, domain) = find_service_plist(name).ok_or(CoreError::NotFound)?;
    if path.starts_with("/System/") {
        return Err(CoreError::AccessDenied);
    }
    let target = format!("{domain}/{name}");
    let _ = ffi::run_status("/bin/launchctl", &["bootout", &target]);
    if ffi::trash_file(&path) || std::fs::remove_file(&path).is_ok() {
        Ok(())
    } else {
        Err(CoreError::AccessDenied)
    }
}
