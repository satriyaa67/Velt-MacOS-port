//! Embedded `VeltService` for Velt+ on macOS.
//!
//! The same `Velt` executable serves two roles:
//! - normal launch (no `--service` flag) → desktop UI;
//! - `--service` (spawned by a `launchd` `LaunchDaemon`) or `--service-console` →
//!   hosts both Unix domain socket RPC endpoints via `PlusPipeServer`:
//!   - `/var/run/velt-plus-admin.sock`: root / admin-group full-control endpoint.
//!   - `/var/run/velt-plus-readonly.sock`: read-only policy-filtered endpoint.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use velt_core::plus::{
    PLUS_PIPE_NAME, PLUS_READONLY_PIPE_NAME, PlusClient, PlusPipeServer, PlusRequest, PlusResponse,
    capture_service_build_fingerprint, current_executable_fingerprint, stop_etw_diag,
};

const SERVICE_LABEL: &str = "com.velt.service";
const SERVICE_NAME_STR: &str = "VeltService";
const SERVICE_PLIST_PATH: &str = "/Library/LaunchDaemons/com.velt.service.plist";
const SERVICE_RUN_FLAG: &str = "--service";
const SERVICE_CONSOLE_FLAG: &str = "--service-console";
const SERVICE_INSTALL_FLAG: &str = "--service-install";
const SERVICE_UNINSTALL_FLAG: &str = "--service-uninstall";
const SERVICE_STATUS_FLAG: &str = "--service-status";
const SERVICE_HELP_FLAG: &str = "--service-help";
const SERVICE_DISPLAY_NAME_STR: &str = "Velt+ Privileged System Service";

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliAction {
    RunAsService,
    Console,
    Install { start: bool },
    Uninstall,
    Status,
    Help,
}

fn parse_cli_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let Some(first) = items.first() else {
        return Ok(CliAction::RunAsService);
    };

    match first.as_str() {
        SERVICE_RUN_FLAG => Ok(CliAction::RunAsService),
        SERVICE_CONSOLE_FLAG => Ok(CliAction::Console),
        SERVICE_INSTALL_FLAG => {
            let start = items.iter().skip(1).any(|a| a == "--start");
            Ok(CliAction::Install { start })
        }
        SERVICE_UNINSTALL_FLAG => Ok(CliAction::Uninstall),
        SERVICE_STATUS_FLAG => Ok(CliAction::Status),
        SERVICE_HELP_FLAG => Ok(CliAction::Help),
        other => Err(format!("Unknown service argument: {other}")),
    }
}

/// Intercepts embedded-service CLI flags before GUI startup.
/// Returns `None` for normal desktop launches.
pub(crate) fn dispatch_cli(args: &[std::ffi::OsString]) -> Option<ExitCode> {
    let first = args.first()?;
    let first = first.to_str()?;
    if !first.starts_with("--service") {
        return None;
    }
    let action = match parse_cli_args(args.iter().map(|a| a.to_string_lossy())) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            print_help();
            return Some(ExitCode::from(2));
        }
    };
    let res = match action {
        CliAction::RunAsService => run_as_service(),
        CliAction::Console => run_console(),
        CliAction::Install { start } => install_service(start),
        CliAction::Uninstall => uninstall_service(),
        CliAction::Status => query_status(),
        CliAction::Help => {
            print_help();
            Ok(())
        }
    };
    match res {
        Ok(()) => Some(ExitCode::SUCCESS),
        Err(err) => {
            eprintln!("Error: {err}");
            Some(ExitCode::FAILURE)
        }
    }
}

fn print_help() {
    println!("Velt — embedded {SERVICE_DISPLAY_NAME_STR} for macOS");
    println!("  Admin socket:     {PLUS_PIPE_NAME}");
    println!("  Read-only socket: {PLUS_READONLY_PIPE_NAME}");
    println!("Usage:");
    println!(
        "  Velt {SERVICE_RUN_FLAG}                      Run as launchd daemon (invoked by launchd)"
    );
    println!("  Velt {SERVICE_CONSOLE_FLAG}            Run socket servers in foreground");
    println!(
        "  Velt {SERVICE_INSTALL_FLAG} [--start]  Install/update LaunchDaemon (requires root)"
    );
    println!(
        "  Velt {SERVICE_UNINSTALL_FLAG}          Stop and remove LaunchDaemon (requires root)"
    );
    println!("  Velt {SERVICE_STATUS_FLAG}             Query VeltService launchd status");
}

static SIG_STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_stop_signal(_sig: libc::c_int) {
    SIG_STOP.store(true, Ordering::Release);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(
            libc::SIGTERM,
            on_stop_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            on_stop_signal as *const () as libc::sighandler_t,
        );
    }
}

fn run_dual_servers() -> Result<(), String> {
    capture_service_build_fingerprint();
    install_signal_handlers();
    SIG_STOP.store(false, Ordering::Release);

    let stop = Arc::new(AtomicBool::new(false));
    let admin = Arc::new(
        PlusPipeServer::new(Arc::clone(&stop))
            .map_err(|e| format!("Admin socket init failed: {e}"))?,
    );
    let readonly = Arc::new(
        PlusPipeServer::new_read_only(Arc::clone(&stop))
            .map_err(|e| format!("Read-only socket init failed: {e}"))?,
    );

    let a_bg = Arc::clone(&admin);
    let admin_handle = thread::Builder::new()
        .name("velt-service-admin-sock".to_owned())
        .spawn(move || a_bg.run())
        .map_err(|e| format!("Failed to spawn admin socket thread: {e}"))?;
    let r_bg = Arc::clone(&readonly);
    let readonly_handle = thread::Builder::new()
        .name("velt-service-readonly-sock".to_owned())
        .spawn(move || r_bg.run())
        .map_err(|e| format!("Failed to spawn read-only socket thread: {e}"))?;

    while !SIG_STOP.load(Ordering::Acquire) {
        if admin_handle.is_finished() || readonly_handle.is_finished() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    stop.store(true, Ordering::Release);
    admin.signal_stop();
    readonly.signal_stop();
    let r1 = admin_handle.join();
    let r2 = readonly_handle.join();
    stop_etw_diag();

    let clean = matches!(r1, Ok(Ok(()))) && matches!(r2, Ok(Ok(())));
    if clean {
        Ok(())
    } else {
        Err("One or more RPC servers exited unexpectedly".to_owned())
    }
}

fn run_as_service() -> Result<(), String> {
    run_dual_servers()
}

fn run_console() -> Result<(), String> {
    run_dual_servers()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_plist_xml(exe: &Path, start_now: bool) -> String {
    let run_tag = if start_now { "<true/>" } else { "<false/>" };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
<key>Label</key>\n<string>{label}</string>\n\
<key>ProgramArguments</key>\n<array>\n<string>{exe}</string>\n<string>{flag}</string>\n</array>\n\
<key>RunAtLoad</key>\n{run_tag}\n\
<key>ProcessType</key>\n<string>Background</string>\n\
</dict>\n</plist>\n",
        label = xml_escape(SERVICE_LABEL),
        exe = xml_escape(&exe.to_string_lossy()),
        flag = SERVICE_RUN_FLAG,
    )
}

fn run_launchctl(args: &[&str]) -> (bool, String) {
    match Command::new("/bin/launchctl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) => {
            let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
            s.push_str(&String::from_utf8_lossy(&out.stderr));
            (out.status.success(), s)
        }
        Err(e) => (false, format!("failed to execute launchctl: {e}")),
    }
}

fn query_service_registration() -> RegistrationQuery {
    let plist = Path::new(SERVICE_PLIST_PATH);
    if !plist.exists() {
        return RegistrationQuery::Missing;
    }
    let Ok(xml) = std::fs::read_to_string(plist) else {
        return RegistrationQuery::Unavailable;
    };
    let configured_exe = parse_program_exe_from_plist(&xml).unwrap_or_default();
    let (ok, text) = run_launchctl(&["print", &format!("system/{SERVICE_LABEL}")]);
    let mut loaded = ok;
    let mut running = ok && (text.contains("state = running") || text.contains("pid = "));
    if !ok && unsafe { libc::geteuid() } != 0 {
        // Non-root `launchctl print system/...` is denied by launchd. The plist file on
        // disk still proves installation; verify liveness via libproc and the IPC socket.
        loaded = true;
        if !running {
            let by_path = find_running_daemon_by_exe(&configured_exe);
            running = by_path || PlusClient::read_only().is_service_available();
        }
    }
    let start_type_auto =
        xml.contains("<key>RunAtLoad</key>") && xml_after_key_is_true(&xml, "RunAtLoad");
    RegistrationQuery::Found(ServiceRegistration {
        configured_exe,
        loaded,
        running,
        start_type_auto,
        _xml_read: true,
    })
}

fn find_running_daemon_by_exe(exe: &Path) -> bool {
    if exe.as_os_str().is_empty() {
        return false;
    }
    let want = exe.to_string_lossy().into_owned();
    unsafe {
        // SAFETY: proc_listpids byte count query then bounded buffer fill; proc_pidpath per PID.
        let bytes = libc::proc_listpids(1, 0, std::ptr::null_mut(), 0);
        if bytes <= 0 {
            return false;
        }
        let mut pids = vec![0i32; (bytes as usize / 4) + 64];
        let got = libc::proc_listpids(1, 0, pids.as_mut_ptr().cast(), (pids.len() * 4) as i32);
        if got <= 0 {
            return false;
        }
        let count = (got as usize / 4).min(pids.len());
        for &pid in &pids[..count] {
            if pid <= 0 {
                continue;
            }
            let mut buf = [0u8; 4096];
            let n = libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32);
            if n > 0 && std::ffi::CStr::from_ptr(buf.as_ptr().cast()).to_string_lossy() == want {
                return true;
            }
        }
    }
    false
}

enum RegistrationQuery {
    Missing,
    Found(ServiceRegistration),
    Unavailable,
}

struct ServiceRegistration {
    configured_exe: PathBuf,
    loaded: bool,
    running: bool,
    start_type_auto: bool,
    _xml_read: bool,
}

fn xml_after_key_is_true(xml: &str, key: &str) -> bool {
    let marker = format!("<key>{key}</key>");
    let Some(pos) = xml.find(&marker) else {
        return false;
    };
    xml[pos + marker.len()..]
        .trim_start()
        .starts_with("<true/>")
}

fn parse_program_exe_from_plist(xml: &str) -> Option<PathBuf> {
    let key = "<key>ProgramArguments</key>";
    let pos = xml.find(key)?;
    let rest = &xml[pos + key.len()..];
    let s_start = rest.find("<string>")? + "<string>".len();
    let s_end = rest[s_start..].find("</string>")? + s_start;
    let raw = &rest[s_start..s_end];
    Some(PathBuf::from(xml_unescape(raw)))
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

fn same_executable_path(a: &Path, b: &Path) -> bool {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return false;
    }
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    a.to_string_lossy().trim().replace("//", "/") == b.to_string_lossy().trim().replace("//", "/")
}

fn install_service(start: bool) -> Result<(), String> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(
            "Administrator (root) privileges are required to install VeltService".to_owned(),
        );
    }
    let exe_path =
        std::env::current_exe().map_err(|e| format!("Cannot resolve executable path: {e}"))?;
    let exe_str = exe_path.to_string_lossy();

    // Stop existing daemon if loaded so plist/exe update happens cleanly.
    let domain_target = format!("system/{SERVICE_LABEL}");
    let _ = run_launchctl(&["bootout", &domain_target]);

    let plist_xml = build_plist_xml(&exe_path, start);
    std::fs::write(SERVICE_PLIST_PATH, plist_xml.as_bytes())
        .map_err(|e| format!("Failed to write {SERVICE_PLIST_PATH}: {e}"))?;
    // launchd requires daemon plists owned by root and not group/world writable.
    let cpath = std::ffi::CString::new(SERVICE_PLIST_PATH).unwrap_or_default();
    unsafe {
        libc::chown(cpath.as_ptr(), 0, 0);
    }
    std::fs::set_permissions(SERVICE_PLIST_PATH, std::fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("Failed to set plist permissions: {e}"))?;

    let (ok, msg) = run_launchctl(&["bootstrap", "system", SERVICE_PLIST_PATH]);
    if !ok {
        // Fall back to legacy load syntax on systems where bootstrap reports already-loaded.
        let (ok2, msg2) = run_launchctl(&["load", SERVICE_PLIST_PATH]);
        if !ok2 && !msg.contains("already") && !msg2.contains("already") {
            return Err(format!("launchctl bootstrap failed: {msg}{msg2}"));
        }
    }
    if start {
        let _ = run_launchctl(&["enable", &domain_target]);
        let (ok_k, msg_k) = run_launchctl(&["kickstart", "-k", &domain_target]);
        if !ok_k {
            return Err(format!("launchctl kickstart failed: {msg_k}"));
        }
        println!("Started {SERVICE_LABEL} ({exe_str}).");
    }
    println!("Installed {SERVICE_LABEL} -> {exe_str}");
    Ok(())
}

use std::os::unix::fs::PermissionsExt;

fn uninstall_service() -> Result<(), String> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(
            "Administrator (root) privileges are required to remove VeltService".to_owned(),
        );
    }
    let domain_target = format!("system/{SERVICE_LABEL}");
    let _ = run_launchctl(&["bootout", &domain_target]);
    let _ = run_launchctl(&["unload", SERVICE_PLIST_PATH]);
    let _ = std::fs::remove_file(SERVICE_PLIST_PATH);
    // Give our daemon up to 2s to exit cleanly on SIGTERM and remove its sockets.
    let ro = PlusClient::read_only();
    let priv_c = PlusClient::new();
    for _ in 0..20 {
        if !ro.is_service_available() && !priv_c.is_service_available() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(PLUS_PIPE_NAME);
    let _ = std::fs::remove_file(PLUS_READONLY_PIPE_NAME);
    println!("Removed {SERVICE_LABEL}.");
    Ok(())
}

fn query_status() -> Result<(), String> {
    match query_service_registration() {
        RegistrationQuery::Missing => {
            println!("{SERVICE_NAME_STR}: not installed");
            Ok(())
        }
        RegistrationQuery::Unavailable => {
            println!("{SERVICE_NAME_STR}: unavailable");
            Ok(())
        }
        RegistrationQuery::Found(reg) => {
            if reg.running {
                println!("{SERVICE_NAME_STR}: running");
            } else if reg.loaded {
                println!("{SERVICE_NAME_STR}: stopped");
            } else {
                // Plist file exists on disk (RegistrationQuery::Found), so this daemon is
                // installed even when launchctl cannot inspect system domain as non-root.
                println!("{SERVICE_NAME_STR}: stopped (not loaded)");
            }
            Ok(())
        }
    }
}

/// Result of checking whether the installed `VeltService` matches the running app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceUpdateStatus {
    NotInstalled,
    UpToDate,
    Stale {
        /// Whether the service should be started again after re-registering it.
        start_service: bool,
    },
    /// launchd / socket state could not be read reliably; do not prompt the user.
    Unknown,
}

enum ServiceBuildProbe {
    Fingerprint(u64),
    Unsupported,
    Unavailable,
}

fn probe_running_service_fingerprint() -> ServiceBuildProbe {
    let client = PlusClient::read_only();
    for attempt in 0..10 {
        match client.request(&PlusRequest::QueryServiceBuild) {
            Ok(PlusResponse::ServiceBuild { fingerprint }) => {
                return ServiceBuildProbe::Fingerprint(fingerprint);
            }
            Ok(_) => return ServiceBuildProbe::Unsupported,
            Err(_) if attempt + 1 < 10 => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return ServiceBuildProbe::Unavailable,
        }
    }
    ServiceBuildProbe::Unavailable
}

/// Determines whether the installed LaunchDaemon needs an update to match this binary.
/// Only an already-installed service is considered; optional first-time installation
/// stays in onboarding / Settings.
pub(crate) fn service_update_status() -> ServiceUpdateStatus {
    let Ok(current_exe) = std::env::current_exe() else {
        return ServiceUpdateStatus::Unknown;
    };
    let registration = match query_service_registration() {
        RegistrationQuery::Missing => return ServiceUpdateStatus::NotInstalled,
        RegistrationQuery::Unavailable => return ServiceUpdateStatus::Unknown,
        RegistrationQuery::Found(reg) => reg,
    };
    let start_service = registration.running || registration.start_type_auto;
    if !same_executable_path(&registration.configured_exe, &current_exe) {
        return ServiceUpdateStatus::Stale { start_service };
    }
    // Query running daemon build fingerprint over IPC independently of `launchctl`
    // privilege restrictions so non-root users still detect stale daemons.
    let Some(local_fp) = current_executable_fingerprint() else {
        return ServiceUpdateStatus::Unknown;
    };
    match probe_running_service_fingerprint() {
        ServiceBuildProbe::Fingerprint(remote_fp) if remote_fp == local_fp => {
            ServiceUpdateStatus::UpToDate
        }
        ServiceBuildProbe::Fingerprint(_) | ServiceBuildProbe::Unsupported => {
            ServiceUpdateStatus::Stale {
                start_service: true,
            }
        }
        ServiceBuildProbe::Unavailable => {
            if registration.running {
                ServiceUpdateStatus::Unknown
            } else {
                ServiceUpdateStatus::UpToDate
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_arg_parsing_covers_all_modes() {
        assert_eq!(
            parse_cli_args::<[&str; 0], _>([]),
            Ok(CliAction::RunAsService)
        );
        assert_eq!(
            parse_cli_args([SERVICE_RUN_FLAG]),
            Ok(CliAction::RunAsService)
        );
        assert_eq!(
            parse_cli_args([SERVICE_CONSOLE_FLAG]),
            Ok(CliAction::Console)
        );
        assert_eq!(
            parse_cli_args([SERVICE_INSTALL_FLAG]),
            Ok(CliAction::Install { start: false })
        );
        assert_eq!(
            parse_cli_args([SERVICE_INSTALL_FLAG, "--start"]),
            Ok(CliAction::Install { start: true })
        );
        assert_eq!(
            parse_cli_args([SERVICE_UNINSTALL_FLAG]),
            Ok(CliAction::Uninstall)
        );
        assert_eq!(parse_cli_args([SERVICE_STATUS_FLAG]), Ok(CliAction::Status));
        assert_eq!(parse_cli_args([SERVICE_HELP_FLAG]), Ok(CliAction::Help));
        assert!(parse_cli_args(["--service-bogus"]).is_err());
    }

    #[test]
    fn dispatch_cli_ignores_regular_desktop_launches() {
        assert!(dispatch_cli(&[]).is_none());
        assert!(dispatch_cli(&[std::ffi::OsString::from("--minimized")]).is_none());
        assert!(dispatch_cli(&[std::ffi::OsString::from("--apply-update")]).is_none());
    }

    #[test]
    fn status_query_succeeds_or_reports_not_installed() {
        let _ = query_status();
    }

    #[test]
    fn service_update_status_never_panics_or_prompts() {
        let _ = service_update_status();
    }

    #[test]
    fn plist_roundtrip_extracts_exact_executable_path() {
        let exe = Path::new("/Applications/Velt's App.app/Contents/MacOS/Velt");
        let xml = build_plist_xml(exe, true);
        assert_eq!(parse_program_exe_from_plist(&xml).unwrap(), exe);
        assert!(xml_after_key_is_true(&xml, "RunAtLoad"));
        assert!(same_executable_path(exe, exe));
        assert!(!same_executable_path(exe, Path::new("/usr/bin/true")));
    }
}
