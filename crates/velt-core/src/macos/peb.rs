//! Process command line, working directory and environment inspection via native
//! `KERN_PROCARGS2` sysctl and libproc vnode information.

pub use crate::macos::models::ProcessEnvInfo;
use crate::CoreError;
use std::ffi::CStr;

pub(crate) fn read_process_argv_env(pid: u32) -> Option<(Vec<String>, Vec<String>)> {
    const CTL_KERN: libc::c_int = 1;
    const KERN_PROCARGS2: libc::c_int = 39;
    let mut mib = [CTL_KERN, KERN_PROCARGS2, pid as libc::c_int];
    let mut size = 256 * 1024usize;
    let mut buf = vec![0u8; size];
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) == 0
    };
    if !ok || size < 4 {
        return None;
    }
    buf.truncate(size);
    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]).max(0) as usize;
    let mut pos = 4usize;
    // Skip executable path string.
    while pos < buf.len() && buf[pos] != 0 {
        pos += 1;
    }
    while pos < buf.len() && buf[pos] == 0 {
        pos += 1;
    }
    let mut argv = Vec::with_capacity(argc.min(64));
    let mut guard = 0usize;
    while pos < buf.len() && argv.len() < argc && guard < 4096 {
        guard += 1;
        let start = pos;
        while pos < buf.len() && buf[pos] != 0 {
            pos += 1;
        }
        if pos == start && argv.len() >= argc {
            break;
        }
        if pos > start {
            argv.push(String::from_utf8_lossy(&buf[start..pos]).into_owned());
        }
        pos = pos.saturating_add(1);
    }
    // Skip remaining NUL separators after argv, then read envp strings.
    while pos < buf.len() && buf[pos] == 0 {
        pos += 1;
    }
    let mut env = Vec::new();
    let mut consecutive_empty = 0usize;
    while pos < buf.len() {
        let start = pos;
        while pos < buf.len() && buf[pos] != 0 {
            pos += 1;
        }
        if pos == start {
            consecutive_empty += 1;
            if consecutive_empty >= 2 {
                break;
            }
        } else {
            consecutive_empty = 0;
            if buf[start..pos].contains(&b'=') {
                env.push(String::from_utf8_lossy(&buf[start..pos]).into_owned());
            } else if env.len() > 0 {
                // Environment block ends at first non KEY=VALUE string or NUL run.
                break;
            }
        }
        pos = pos.saturating_add(1);
    }
    Some((argv, env))
}

pub fn inspect_process_env(pid: u32) -> Result<ProcessEnvInfo, CoreError> {
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(CoreError::NotFound);
    }
    let command_line = crate::process::query_process_command_line(pid, 0).unwrap_or_else(|_| {
        let mut b = [0u8; 4096];
        let n = unsafe { libc::proc_pidpath(pid as i32, b.as_mut_ptr().cast(), b.len() as u32) };
        if n > 0 {
            unsafe { CStr::from_ptr(b.as_ptr().cast()).to_string_lossy().into_owned() }
        } else {
            String::new()
        }
    });
    let mut current_directory = String::new();
    unsafe {
        let mut vp: libc::proc_vnodepathinfo = std::mem::zeroed();
        let n = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut vp as *mut libc::proc_vnodepathinfo).cast(),
            std::mem::size_of::<libc::proc_vnodepathinfo>() as i32,
        );
        if n as usize >= std::mem::size_of::<libc::proc_vnodepathinfo>() {
            let ptr = vp.pvi_cdir.vip_path.as_ptr() as *const std::ffi::c_char;
            current_directory = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        }
    }
    let (env_raw, note) = if unsafe { libc::geteuid() } == 0 || pid == std::process::id() {
        (read_process_argv_env(pid).map(|x| x.1), "")
    } else {
        // KERN_PROCARGS2 only returns another process's environment to its owner or root;
        // some hardened/system daemons restrict this even for the same uid.
        (read_process_argv_env(pid).map(|x| x.1), "")
    };
    let (env_vars, status_note) = match env_raw {
        Some(raw) => {
            let mut pairs = Vec::with_capacity(raw.len());
            for item in raw {
                if let Some((k, v)) = item.split_once('=') {
                    pairs.push((k.to_owned(), v.to_owned()));
                }
            }
            (pairs, note.to_owned())
        }
        None => (
            Vec::new(),
            crate::i18n::strings().core.lock_err_access_denied.to_owned(),
        ),
    };
    Ok(ProcessEnvInfo {
        command_line,
        current_directory,
        env_vars,
        status_note,
    })
}
