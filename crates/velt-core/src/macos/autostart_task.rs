//! Privileged automatic start (Windows Task Scheduler analog) mapped to a native
//! launchd system LaunchDaemon (`com.velt.elevated.plist`).

pub use crate::macos::models::{
    RemoveOutcome, TaskQueryError, TaskQueryStage, TaskResult, TaskStatus,
};
use crate::macos::models::HRESULT;
use crate::macos::ffi;
use std::path::{Path, PathBuf};

const DAEMON_LABEL: &str = "com.velt.elevated";
const DAEMON_PLIST: &str = "/Library/LaunchDaemons/com.velt.elevated.plist";

fn err(stage: TaskQueryStage, code: i32) -> TaskQueryError {
    TaskQueryError { stage, code: HRESULT(code) }
}

fn inspect_daemon(exe: &Path) -> TaskResult<TaskStatus> {
    let path = PathBuf::from(DAEMON_PLIST);
    if !path.is_file() {
        return Ok(TaskStatus::Missing);
    }
    let Some(plist) = ffi::read_plist(&path) else {
        return Ok(TaskStatus::InvalidConfiguration);
    };
    let label = plist.get("Label").and_then(|v| v.as_str()).unwrap_or("");
    if label != DAEMON_LABEL {
        return Ok(TaskStatus::Foreign);
    }
    let expected = exe.to_string_lossy();
    let matches_exe = plist
        .get("ProgramArguments")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| arr.iter().any(|x| x.as_str() == Some(expected.as_ref())))
        || plist
            .get("Program")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s == expected);
    if !matches_exe {
        return Ok(TaskStatus::Foreign);
    }
    let disabled = plist.get("Disabled").and_then(|v| v.as_bool()).unwrap_or(false);
    Ok(if disabled { TaskStatus::Disabled } else { TaskStatus::Enabled })
}

pub fn query(exe: &Path) -> TaskResult<TaskStatus> {
    inspect_daemon(exe)
}

fn write_daemon(exe: &Path, enabled: bool) -> TaskResult<()> {
    if !exe.is_absolute() || !exe.is_file() {
        return Err(err(TaskQueryStage::ValidatePath, -1));
    }
    let tmp = std::env::temp_dir().join(format!("velt-elevated-{}.plist", std::process::id()));
    let args = if let Some(bundle) = ffi::app_bundle_for_exe(&exe.to_string_lossy()) {
        serde_json::json!(["/usr/bin/open", "-g", "-a", bundle.to_string_lossy().to_string(), "--args", "--minimized"])
    } else {
        serde_json::json!([exe.to_string_lossy().to_string(), "--minimized"])
    };
    let plist = serde_json::json!({
        "Label": DAEMON_LABEL,
        "ProgramArguments": args,
        "RunAtLoad": enabled,
        "Disabled": !enabled,
    });
    std::fs::write(&tmp, ffi::plist_json_to_xml(&plist))
        .map_err(|_| err(TaskQueryStage::WriteDefinition, -1))?;
    let tmp_s = tmp.to_string_lossy().replace('\'', "'\\''");
    let script = if unsafe { libc::geteuid() } == 0 {
        format!("mkdir -p /Library/LaunchDaemons && cp '{tmp_s}' '{DAEMON_PLIST}' && chown root:wheel '{DAEMON_PLIST}' && chmod 644 '{DAEMON_PLIST}'")
    } else {
        format!("cp '{tmp_s}' '{DAEMON_PLIST}' && chown root:wheel '{DAEMON_PLIST}' && chmod 644 '{DAEMON_PLIST}'")
    };
    let script_full = format!(
        "{script} && launchctl bootout system/{DAEMON_LABEL} >/dev/null 2>&1 || true; launchctl bootstrap system '{DAEMON_PLIST}'"
    );
    let ok = if unsafe { libc::geteuid() } == 0 {
        ffi::run_status("/bin/zsh", &["-c", &script_full])
    } else {
        ffi::run_admin_shell(&script_full)
    };
    let _ = std::fs::remove_file(&tmp);
    if ok {
        Ok(())
    } else {
        Err(err(TaskQueryStage::RegisterTask, -1))
    }
}

pub fn repair_security(exe: &Path) -> TaskResult<TaskStatus> {
    let status = query(exe)?;
    if status == TaskStatus::Missing {
        return Ok(TaskStatus::Missing);
    }
    write_daemon(exe, status == TaskStatus::Enabled)?;
    query(exe)
}

pub fn enable(exe: &Path) -> TaskResult<()> {
    write_daemon(exe, true)
}

pub fn remove(_exe: &Path) -> TaskResult<RemoveOutcome> {
    let path = PathBuf::from(DAEMON_PLIST);
    if !path.is_file() {
        return Ok(RemoveOutcome::Missing);
    }
    let script = format!(
        "launchctl bootout system/{DAEMON_LABEL} >/dev/null 2>&1 || true; rm -f '{DAEMON_PLIST}'"
    );
    let ok = if unsafe { libc::geteuid() } == 0 {
        ffi::run_status("/bin/zsh", &["-c", &script])
    } else {
        ffi::run_admin_shell(&script)
    };
    if ok {
        Ok(RemoveOutcome::Removed)
    } else {
        Err(err(TaskQueryStage::RemoveTask, -1))
    }
}
