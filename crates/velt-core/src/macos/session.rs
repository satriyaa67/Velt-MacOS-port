//! User session enumeration and session actions mapped to macOS console/TMP login sessions.

pub use crate::macos::models::{SessionState, UserSession};

use crate::CoreError;
use crate::macos::ffi;
use std::collections::BTreeMap;

const EPOCH_DIFF_SECS: u64 = 11_644_473_600;

fn filetime_now() -> i64 {
    ((crate::now_unix_secs() + EPOCH_DIFF_SECS) * 10_000_000) as i64
}

pub fn current_session_id() -> Option<u32> {
    Some(unsafe { libc::geteuid() })
}

pub fn list_user_sessions() -> Result<Vec<UserSession>, CoreError> {
    let mut sessions: BTreeMap<u32, UserSession> = BTreeMap::new();
    // Parse `/usr/bin/who` native login records (`user tty date ...`).
    if let Ok(out) = ffi::run_output("/usr/bin/who", &[]) {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() < 2 {
                    continue;
                }
                let username = cols[0].to_owned();
                let tty = cols[1].to_owned();
                // Resolve username -> uid.
                let uid = std::ffi::CString::new(username.clone())
                    .ok()
                    .and_then(|c| unsafe {
                        let pw = libc::getpwnam(c.as_ptr());
                        if pw.is_null() {
                            None
                        } else {
                            Some((*pw).pw_uid)
                        }
                    });
                let session_id = uid.unwrap_or_else(|| {
                    // Stable hash for unusual session names.
                    tty.bytes().fold(1000u32, |acc, b| {
                        acc.wrapping_mul(31).wrapping_add(b as u32)
                    })
                });
                let is_console = tty == "console" || tty.starts_with("console");
                sessions.entry(session_id).or_insert_with(|| UserSession {
                    session_id,
                    username: username.clone(),
                    domain: local_host_name(),
                    session_name: tty.clone(),
                    state: if is_console {
                        SessionState::Active
                    } else {
                        SessionState::Connected
                    },
                    logon_time: filetime_now(),
                });
            }
        }
    }
    if sessions.is_empty() {
        let uid = unsafe { libc::geteuid() };
        sessions.insert(
            uid,
            UserSession {
                session_id: uid,
                username: ffi::current_username(uid),
                domain: local_host_name(),
                session_name: "console".to_owned(),
                state: SessionState::Active,
                logon_time: filetime_now(),
            },
        );
    }
    Ok(sessions.into_values().collect())
}

fn local_host_name() -> String {
    ffi::sysctl_string("kern.hostname").unwrap_or_default()
}

fn find_session(session_id: u32) -> Result<UserSession, CoreError> {
    list_user_sessions()?
        .into_iter()
        .find(|s| s.session_id == session_id)
        .ok_or(CoreError::NotFound)
}

pub fn disconnect_session(session_id: u32) -> Result<(), CoreError> {
    // macOS has no non-destructive Windows-style "disconnect session" primitive.
    // Never run `pkill -HUP -u <uid>` here: it signals *all* processes of that user
    // (GUI apps, daemons, other TTY sessions) and causes irreversible data loss.
    let uid = session_id as libc::uid_t;
    if uid == unsafe { libc::geteuid() } {
        // Never implicitly log out the active user's desktop on a "disconnect" request.
        return Err(CoreError::AccessDenied);
    }
    Err(CoreError::AccessDenied)
}

pub fn disconnect_session_for_instance(expected: &UserSession) -> Result<(), CoreError> {
    let current = find_session(expected.session_id)?;
    if !current.same_login(expected) {
        return Err(CoreError::NotFound);
    }
    disconnect_session(expected.session_id)
}

pub fn logoff_session_for_instance(expected: &UserSession) -> Result<(), CoreError> {
    let current = find_session(expected.session_id)?;
    if !current.same_login(expected) {
        return Err(CoreError::NotFound);
    }
    logoff_session(expected.session_id)
}

pub fn logoff_session(session_id: u32) -> Result<(), CoreError> {
    let current_uid = unsafe { libc::geteuid() } as u32;
    if session_id == current_uid {
        let script = "tell application \"System Events\" to log out";
        let ok = ffi::run_status("/usr/bin/osascript", &["-e", script]);
        return if ok {
            Ok(())
        } else {
            Err(CoreError::AccessDenied)
        };
    }
    disconnect_session(session_id)
}
