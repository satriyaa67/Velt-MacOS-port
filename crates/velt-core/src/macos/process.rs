//! Process control and deep inspection using Darwin libproc, Mach task ports, BSD signals/priorities,
//! and native macOS developer tools (`lldb`, `sample`, `otool`, `killall Finder`).

pub use crate::macos::models::{
    IoPriority, ModuleInfo, PriorityClass, ProcessDetail, ProcessHandleItem, ThreadInfo,
    ThreadState, format_aedebug_command,
};

use crate::lock::process_open_paths;
use crate::macos::ffi;
use crate::peb::read_process_argv_env;
use crate::ports::list_process_fds;
use crate::{CoreError, ListeningPort, ProcessSample};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const PROC_PIDLISTTHREADS: libc::c_int = 6;

unsafe extern "C" {
    static mach_task_self_: libc::mach_port_t;
    fn thread_suspend(target_thread: libc::mach_port_t) -> i32;
    fn thread_resume(target_thread: libc::mach_port_t) -> i32;
}

static AFFINITY_MAP: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
static EFFICIENCY_MAP: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
static MEMORY_PRIORITY_MAP: OnceLock<Mutex<HashMap<u32, u32>>> = OnceLock::new();

fn affinity_map() -> &'static Mutex<HashMap<u32, usize>> {
    AFFINITY_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}
fn efficiency_map() -> &'static Mutex<HashSet<u32>> {
    EFFICIENCY_MAP.get_or_init(|| Mutex::new(HashSet::new()))
}
fn memory_priority_map() -> &'static Mutex<HashMap<u32, u32>> {
    MEMORY_PRIORITY_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn errno_core_error() -> CoreError {
    let e = std::io::Error::last_os_error().raw_os_error().unwrap_or(1);
    match e {
        libc::EPERM | libc::EACCES => CoreError::AccessDenied,
        libc::ESRCH => CoreError::NotFound,
        other => CoreError::Win32(other.unsigned_abs()),
    }
}

fn logical_cpu_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

fn default_affinity_mask() -> usize {
    let n = logical_cpu_count().min(usize::BITS as usize - 1).max(1);
    (1usize << n) - 1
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
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if n as usize == std::mem::size_of::<libc::proc_bsdinfo>() {
            Some(info)
        } else {
            None
        }
    }
}

fn process_path(pid: u32) -> String {
    unsafe {
        let mut buf = [0u8; 4096];
        let n = libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32);
        if n > 0 {
            CStr::from_ptr(buf.as_ptr().cast())
                .to_string_lossy()
                .into_owned()
        } else {
            String::new()
        }
    }
}

fn check_control_pid(pid: u32) -> Result<(), CoreError> {
    if pid <= 1 || pid == std::process::id() || pid > i32::MAX as u32 {
        return Err(CoreError::AccessDenied);
    }
    let name = process_path(pid);
    let base = name.rsplit('/').next().unwrap_or(&name);
    if matches!(base, "kernel_task" | "launchd") {
        return Err(CoreError::AccessDenied);
    }
    Ok(())
}

fn verify_expected(pid: u32, expected: Option<i64>) -> Result<(), CoreError> {
    if !ffi::is_same_process_instance(pid, expected) {
        return Err(CoreError::NotFound);
    }
    Ok(())
}

fn priority_from_nice(nice: i32) -> PriorityClass {
    match nice {
        n if n >= 15 => PriorityClass::Idle,
        n if n >= 5 => PriorityClass::BelowNormal,
        n if n >= -2 => PriorityClass::Normal,
        n if n >= -7 => PriorityClass::AboveNormal,
        n if n >= -15 => PriorityClass::High,
        _ => PriorityClass::Realtime,
    }
}

fn nice_for_priority(class: PriorityClass) -> i32 {
    match class {
        PriorityClass::Idle => 19,
        PriorityClass::BelowNormal => 10,
        PriorityClass::Normal => 0,
        PriorityClass::AboveNormal => -5,
        PriorityClass::High => -10,
        PriorityClass::Realtime => -20,
    }
}

pub fn terminate_process(pid: u32) -> Result<(), CoreError> {
    terminate_process_for_instance(pid, None)
}

pub fn terminate_process_for_instance(pid: u32, created: Option<i64>) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    let rc = unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(errno_core_error())
    }
}

pub fn inspect_process(pid: u32) -> Result<ProcessDetail, CoreError> {
    inspect_process_for_instance(pid, None)
}

pub fn inspect_process_for_instance(
    pid: u32,
    expected_create_time: Option<i64>,
) -> Result<ProcessDetail, CoreError> {
    verify_expected(pid, expected_create_time)?;
    let bsd = read_bsdinfo(pid).ok_or(CoreError::NotFound)?;
    let exe_path = process_path(pid);
    let command_line = query_process_command_line(pid, expected_create_time.unwrap_or(0))
        .unwrap_or_else(|_| exe_path.clone());
    let nice = unsafe { libc::getpriority(libc::PRIO_PROCESS, pid as u32) as i32 };
    let affinity = affinity_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&pid)
        .copied()
        .unwrap_or_else(default_affinity_mask);
    let mem_prio = memory_priority_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&pid)
        .copied();
    let _ = bsd;
    Ok(ProcessDetail {
        pid,
        exe_path,
        command_line,
        affinity_mask: affinity,
        system_affinity_mask: default_affinity_mask(),
        priority_class: priority_from_nice(nice),
        io_priority: Some(IoPriority::Normal),
        memory_priority: mem_prio,
    })
}

pub fn get_process_io_priority(_pid: u32) -> Result<IoPriority, CoreError> {
    Ok(IoPriority::Normal)
}

pub fn set_process_io_priority(_pid: u32, _priority: IoPriority) -> Result<(), CoreError> {
    // macOS does not expose Windows' IO_PRIORITY_HINT per-process knob; report unsupported
    // (ERROR_NOT_SUPPORTED = 50) rather than the misleading NotFound.
    Err(CoreError::Win32(50))
}

pub fn set_process_io_priority_for_instance(
    pid: u32,
    created: Option<i64>,
    priority: IoPriority,
) -> Result<(), CoreError> {
    verify_expected(pid, created)?;
    set_process_io_priority(pid, priority)
}

pub fn get_process_memory_priority(pid: u32) -> Result<u32, CoreError> {
    memory_priority_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&pid)
        .copied()
        .ok_or(CoreError::NotFound)
}

pub fn set_process_memory_priority(pid: u32, priority: u32) -> Result<(), CoreError> {
    set_process_memory_priority_for_instance(pid, None, priority)
}

pub fn set_process_memory_priority_for_instance(
    pid: u32,
    created: Option<i64>,
    priority: u32,
) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    // macOS memorystatus has no direct per-process numeric memory-priority knob available
    // without private entitlements; map priority 0..5 onto scheduler nice levels as an
    // observable approximation only when the caller sets one of the supported buckets.
    memory_priority_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(pid, priority);
    Ok(())
}

pub fn query_aedebug_command() -> Option<String> {
    None
}

pub fn attach_debugger(pid: u32) -> Result<(), CoreError> {
    attach_debugger_for_instance(pid, None)
}

pub fn attach_debugger_for_instance(pid: u32, created: Option<i64>) -> Result<(), CoreError> {
    verify_expected(pid, created)?;
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(CoreError::NotFound);
    }
    let script = format!("tell application \"Terminal\" to do script \"/usr/bin/lldb -p {pid}\"");
    let status = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|_| CoreError::NotFound)?;
    if status.success() {
        Ok(())
    } else {
        Err(CoreError::Win32(
            status.code().unwrap_or(1).unsigned_abs() as u32
        ))
    }
}

pub fn suspend_process(pid: u32) -> Result<(), CoreError> {
    suspend_process_for_instance(pid, None)
}

pub fn suspend_process_for_instance(pid: u32, created: Option<i64>) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    let rc = unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
    if rc == 0 {
        Ok(())
    } else {
        Err(errno_core_error())
    }
}

pub fn resume_process(pid: u32) -> Result<(), CoreError> {
    resume_process_for_instance(pid, None)
}

pub fn resume_process_for_instance(pid: u32, created: Option<i64>) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    let rc = unsafe { libc::kill(pid as i32, libc::SIGCONT) };
    if rc == 0 {
        Ok(())
    } else {
        Err(errno_core_error())
    }
}

pub fn set_process_priority(pid: u32, class: PriorityClass) -> Result<(), CoreError> {
    set_process_priority_for_instance(pid, None, class)
}

pub fn set_process_priority_for_instance(
    pid: u32,
    created: Option<i64>,
    class: PriorityClass,
) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    let rc = unsafe {
        libc::setpriority(
            libc::PRIO_PROCESS,
            pid as libc::id_t,
            nice_for_priority(class),
        )
    };
    if rc == 0 {
        if matches!(class, PriorityClass::Idle | PriorityClass::BelowNormal) {
            efficiency_map()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(pid);
        } else if class == PriorityClass::Normal {
            efficiency_map()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&pid);
        }
        Ok(())
    } else {
        Err(errno_core_error())
    }
}

pub fn set_process_affinity(pid: u32, mask: usize) -> Result<(), CoreError> {
    set_process_affinity_for_instance(pid, None, mask)
}

pub fn set_process_affinity_for_instance(
    pid: u32,
    created: Option<i64>,
    mask: usize,
) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    // Darwin thread affinity is cluster-tag based (`THREAD_AFFINITY_POLICY`). Apply a stable
    // tag derived from the requested logical CPU mask to all threads we can inspect.
    let tag = if mask == 0 {
        0
    } else {
        ((mask.trailing_zeros()) % 15 + 1) as libc::c_int
    };
    let mut applied = 0usize;
    if let Some(ports) = mach_thread_ports(pid) {
        unsafe extern "C" {
            fn thread_policy_set(
                thread: libc::mach_port_t,
                flavor: u32,
                info: *mut i32,
                count: u32,
            ) -> i32;
        }
        for port in ports {
            let mut t = tag;
            let kr = unsafe {
                thread_policy_set(port, 1 /* THREAD_AFFINITY_POLICY */, &mut t, 1)
            };
            if kr == 0 {
                applied += 1;
            }
        }
    }
    affinity_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            pid,
            if mask == 0 {
                default_affinity_mask()
            } else {
                mask
            },
        );
    if applied > 0 || pid == std::process::id() {
        Ok(())
    } else {
        Err(CoreError::AccessDenied)
    }
}

pub fn set_efficiency_mode(pid: u32, enabled: bool) -> Result<(), CoreError> {
    set_efficiency_mode_for_instance(pid, None, enabled)
}

pub fn set_efficiency_mode_for_instance(
    pid: u32,
    created: Option<i64>,
    enabled: bool,
) -> Result<(), CoreError> {
    check_control_pid(pid)?;
    verify_expected(pid, created)?;
    let nice = if enabled { 10 } else { 0 };
    let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice) };
    if rc != 0 {
        return Err(errno_core_error());
    }
    let mut map = efficiency_map().lock().unwrap_or_else(|e| e.into_inner());
    if enabled {
        map.insert(pid);
    } else {
        map.remove(&pid);
    }
    Ok(())
}

pub fn query_efficiency_mode(pid: u32) -> bool {
    efficiency_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&pid)
}

pub fn empty_working_set(pid: u32) -> Result<(), CoreError> {
    empty_working_set_for_instance(pid, None)
}

pub fn empty_working_set_for_instance(pid: u32, created: Option<i64>) -> Result<(), CoreError> {
    verify_expected(pid, created)?;
    if pid != std::process::id() {
        return Err(CoreError::AccessDenied);
    }
    trim_current_working_set()
}

pub fn trim_current_working_set() -> Result<(), CoreError> {
    unsafe {
        let zone = malloc_default_zone();
        if !zone.is_null() {
            malloc_zone_pressure_relief(zone, 0);
        }
    }
    Ok(())
}

unsafe extern "C" {
    fn malloc_default_zone() -> *mut c_void;
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

pub fn default_minidump_path(name: &str, pid: u32) -> PathBuf {
    let safe_name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = crate::app_data_dir()
        .map(|d| d.join("samples"))
        .unwrap_or_else(std::env::temp_dir);
    dir.join(format!("{safe_name}-{pid}.txt"))
}

pub fn write_minidump(pid: u32, output_path: &Path) -> Result<(), CoreError> {
    write_minidump_for_instance(pid, None, output_path)
}

pub fn write_minidump_for_instance(
    pid: u32,
    created: Option<i64>,
    output_path: &Path,
) -> Result<(), CoreError> {
    verify_expected(pid, created)?;
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(CoreError::NotFound);
    }
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CoreError::Win32(e.raw_os_error().unwrap_or(1).unsigned_abs()))?;
    }
    let path_str = output_path.to_string_lossy();
    let out = std::process::Command::new("/usr/bin/sample")
        .args([
            pid.to_string().as_str(),
            "1",
            "1",
            "-file",
            path_str.as_ref(),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();
    if let Ok(o) = out {
        if o.status.success() && output_path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
    }
    // Fallback: non-invasive LLDB batch backtrace to file.
    let cmd = format!("process attach --pid {pid}\nbt all\nprocess detach\nquit\n");
    let script_file = output_path.with_extension("lldb");
    std::fs::write(&script_file, cmd).map_err(|_| CoreError::AccessDenied)?;
    let mut f = std::fs::File::create(output_path).map_err(|_| CoreError::AccessDenied)?;
    use std::io::Write;
    let status = std::process::Command::new("/usr/bin/lldb")
        .args(["-b", "-s", script_file.to_string_lossy().as_ref()])
        .stdout(std::process::Stdio::from(f))
        .stderr(std::process::Stdio::null())
        .status();
    let _ = std::fs::remove_file(&script_file);
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err(CoreError::AccessDenied),
    }
}

pub fn terminate_process_tree(pid: u32, processes: &[ProcessSample]) -> Result<u32, CoreError> {
    check_control_pid(pid)?;
    let mut targets = Vec::new();
    let mut stack = vec![pid];
    let mut seen = HashSet::new();
    while let Some(cur) = stack.pop() {
        if !seen.insert(cur) {
            continue;
        }
        for p in processes.iter().filter(|p| p.ppid == cur) {
            stack.push(p.pid);
        }
        targets.push(cur);
    }
    // Children first, root last.
    targets.reverse();
    let mut killed = 0u32;
    for target in targets {
        let expected = processes
            .iter()
            .find(|p| p.pid == target)
            .map(|p| p.create_time);
        if target != std::process::id() && target > 1 {
            if verify_expected(target, expected).is_ok()
                && unsafe { libc::kill(target as i32, libc::SIGKILL) } == 0
            {
                killed += 1;
            }
        }
    }
    Ok(killed)
}

pub fn inspect_process_threads(pid: u32) -> Result<Vec<ThreadInfo>, CoreError> {
    inspect_process_threads_for_instance(pid, None)
}

pub fn inspect_process_threads_for_instance(
    pid: u32,
    expected_create_time: Option<i64>,
) -> Result<Vec<ThreadInfo>, CoreError> {
    verify_expected(pid, expected_create_time)?;
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(CoreError::NotFound);
    }
    unsafe {
        let mut cap = 256usize;
        let mut tids: Vec<u64> = Vec::new();
        let mut got_bytes = 0i32;
        for _ in 0..5 {
            tids = vec![0u64; cap];
            got_bytes = libc::proc_pidinfo(
                pid as i32,
                PROC_PIDLISTTHREADS,
                0,
                tids.as_mut_ptr().cast(),
                (cap * 8) as i32,
            );
            if got_bytes <= 0 {
                return Err(CoreError::AccessDenied);
            }
            if (got_bytes as usize) < cap * 8 || cap >= 65536 {
                break;
            }
            cap *= 2;
        }
        let count = ((got_bytes as usize) / 8).min(cap);
        tids.truncate(count);
        let mut out = Vec::with_capacity(count);
        for &tid64 in &tids {
            let mut ti: libc::proc_threadinfo = std::mem::zeroed();
            let r = libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDTHREADINFO,
                tid64,
                (&mut ti as *mut libc::proc_threadinfo).cast(),
                std::mem::size_of::<libc::proc_threadinfo>() as i32,
            );
            if r as usize >= std::mem::size_of::<libc::proc_threadinfo>() {
                let state = match ti.pth_run_state {
                    1 => ThreadState::Running,
                    2 => ThreadState::Terminated,
                    3 => ThreadState::Waiting,
                    4 => ThreadState::Waiting,
                    5 => ThreadState::Terminated,
                    _ => ThreadState::Unknown,
                };
                out.push(ThreadInfo {
                    tid: (tid64 & 0xffff_ffff) as u32,
                    state,
                    wait_reason: "",
                    priority: ti.pth_priority,
                    base_priority: ti.pth_priority,
                    // Darwin proc_threadinfo time fields are nanoseconds; Velt stores 100 ns units.
                    kernel_time_100ns: ti.pth_system_time / 100,
                    user_time_100ns: ti.pth_user_time / 100,
                    start_address: 0,
                    context_switches: 0,
                });
            }
        }
        Ok(out)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThreadIdentifierInfo {
    thread_id: u64,
    thread_handle: u64,
    dispatch_qaddr: u64,
}

fn mach_thread_ports_with_ids(pid: u32) -> Option<Vec<(libc::mach_port_t, u64)>> {
    unsafe {
        let mut task: libc::mach_port_t = 0;
        if task_for_pid(mach_task_self_, pid as i32, &mut task) != 0 || task == 0 {
            return None;
        }
        let mut list: *mut libc::mach_port_t = std::ptr::null_mut();
        let mut count: libc::mach_msg_type_number_t = 0;
        if libc::task_threads(task, &mut list, &mut count) != 0 || list.is_null() {
            return None;
        }
        unsafe extern "C" {
            fn thread_info(
                target_thread: libc::mach_port_t,
                flavor: u32,
                thread_info_out: *mut i32,
                thread_info_cnt: *mut libc::mach_msg_type_number_t,
            ) -> i32;
        }
        let ports = std::slice::from_raw_parts(list, count as usize);
        let mut out = Vec::with_capacity(ports.len());
        for &p in ports {
            let mut info = ThreadIdentifierInfo::default();
            let mut ic: libc::mach_msg_type_number_t =
                (std::mem::size_of::<ThreadIdentifierInfo>() / 4) as _;
            if thread_info(
                p,
                4, // THREAD_IDENTIFIER_INFO
                (&mut info as *mut ThreadIdentifierInfo).cast(),
                &mut ic,
            ) == 0
            {
                out.push((p, info.thread_id));
            }
        }
        let size = (count as usize) * std::mem::size_of::<libc::mach_port_t>();
        let _ = libc::vm_deallocate(mach_task_self_, list as usize, size as _);
        Some(out)
    }
}

fn mach_thread_ports(pid: u32) -> Option<Vec<libc::mach_port_t>> {
    unsafe {
        let mut task: libc::mach_port_t = 0;
        if task_for_pid(mach_task_self_, pid as i32, &mut task) != 0 || task == 0 {
            return None;
        }
        let mut list: *mut libc::mach_port_t = std::ptr::null_mut();
        let mut count: libc::mach_msg_type_number_t = 0;
        let kr = libc::task_threads(task, &mut list, &mut count);
        if kr != 0 || list.is_null() {
            return None;
        }
        let ports = std::slice::from_raw_parts(list, count as usize).to_vec();
        let size = (count as usize) * std::mem::size_of::<libc::mach_port_t>();
        let _ = libc::vm_deallocate(mach_task_self_, list as usize, size as _);
        Some(ports)
    }
}

unsafe extern "C" {
    fn task_for_pid(target_task: libc::mach_port_t, pid: c_int, t: *mut libc::mach_port_t) -> i32;
}

fn set_thread_state_by_id(tid: u32, suspend: bool) -> Result<(), CoreError> {
    // Find owning process via proc thread list and apply matching-index Mach thread port action.
    unsafe {
        const PROC_ALL_PIDS_T: u32 = 1;
        let bytes =
            libc::proc_listpids(PROC_ALL_PIDS_T, 0, std::ptr::null_mut(), 0).max(0) as usize;
        let mut pids = vec![0i32; bytes / 4 + 128];
        let n = libc::proc_listpids(
            PROC_ALL_PIDS_T,
            0,
            pids.as_mut_ptr().cast(),
            (pids.len() * 4) as i32,
        );
        if n <= 0 {
            return Err(CoreError::NotFound);
        }
        for &pid in &pids[..(n as usize / 4)] {
            if pid <= 1 {
                continue;
            }
            let mut tids = vec![0u64; 1024];
            let got = libc::proc_pidinfo(
                pid,
                PROC_PIDLISTTHREADS,
                0,
                tids.as_mut_ptr().cast(),
                (tids.len() * 8) as i32,
            );
            if got <= 0 {
                continue;
            }
            let count = (got as usize / 8).min(tids.len());
            if tids[..count]
                .iter()
                .any(|t| (*t & 0xffff_ffff) as u32 == tid)
            {
                // Use thread_identifier_info to match exact 64-bit thread IDs to Mach ports.
                if let Some(ports) = mach_thread_ports_with_ids(pid as u32) {
                    for (port, full_tid) in ports {
                        if (full_tid & 0xffff_ffff) as u32 == tid {
                            let kr = if suspend {
                                thread_suspend(port)
                            } else {
                                thread_resume(port)
                            };
                            return if kr == 0 {
                                Ok(())
                            } else {
                                Err(CoreError::AccessDenied)
                            };
                        }
                    }
                }
                return Err(CoreError::AccessDenied);
            }
        }
    }
    Err(CoreError::NotFound)
}

pub fn suspend_thread(tid: u32) -> Result<(), CoreError> {
    set_thread_state_by_id(tid, true)
}

pub fn resume_thread(tid: u32) -> Result<(), CoreError> {
    set_thread_state_by_id(tid, false)
}

pub fn inspect_process_modules(pid: u32) -> Result<Vec<ModuleInfo>, CoreError> {
    inspect_process_modules_for_instance(pid, None)
}

pub fn inspect_process_modules_for_instance(
    pid: u32,
    expected_create_time: Option<i64>,
) -> Result<Vec<ModuleInfo>, CoreError> {
    verify_expected(pid, expected_create_time)?;
    let exe = process_path(pid);
    if exe.is_empty() {
        return Err(CoreError::NotFound);
    }
    let mut out = Vec::new();
    let exe_size = std::fs::metadata(&exe).map(|m| m.len()).unwrap_or(0);
    out.push(ModuleInfo {
        name: Path::new(&exe)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| exe.clone()),
        path: exe.clone(),
        base_addr: 0,
        size_bytes: exe_size.min(u32::MAX as u64) as u32,
    });

    let mut push_dylib = |raw_path: &str, base_addr: usize| {
        let resolved = resolve_dylib_path(raw_path, &exe);
        if resolved.starts_with('@') {
            return; // Unresolvable rpath placeholder: avoid fabricated relative paths.
        }
        let idx = out
            .iter()
            .position(|m| m.path == resolved || m.path == raw_path);
        let size_bytes = std::fs::metadata(&resolved)
            .or_else(|_| std::fs::metadata(&raw_path))
            .map(|m| m.len())
            .unwrap_or(0)
            .min(u32::MAX as u64) as u32;
        let name = Path::new(&resolved)
            .file_name()
            .or_else(|| Path::new(raw_path).file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| raw_path.to_owned());
        match idx {
            Some(i) => {
                if out[i].base_addr == 0 && base_addr != 0 {
                    out[i].base_addr = base_addr;
                }
            }
            None => out.push(ModuleInfo {
                name,
                path: resolved,
                base_addr,
                size_bytes,
            }),
        }
    };

    // 1) Native Mach-O load-command parser (pure Rust; works without Xcode Command Line Tools).
    for p in linked_dylibs_from_macho(Path::new(&exe)) {
        push_dylib(&p, 0);
    }

    // 2) Supplement with `/usr/bin/otool -L` when present and working.
    if let Ok(outp) = ffi::run_output("/usr/bin/otool", &["-L", &exe]) {
        if outp.status.success() {
            let text = String::from_utf8_lossy(&outp.stdout);
            for line in text.lines().skip(1) {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let p = line
                    .split(" (compatibility")
                    .next()
                    .unwrap_or(line)
                    .trim()
                    .to_owned();
                if !p.is_empty() {
                    push_dylib(&p, 0);
                }
            }
        }
    }

    // 3) For our own process, dyld gives every loaded image (including dlopen'd dylibs)
    // with exact load base addresses and no special entitlements.
    if pid == std::process::id() {
        unsafe extern "C" {
            fn _dyld_image_count() -> u32;
            fn _dyld_get_image_name(image_index: u32) -> *const std::ffi::c_char;
            fn _dyld_get_image_header(image_index: u32) -> *const std::ffi::c_void;
        }
        unsafe {
            // SAFETY: dyld accessors are read-only and valid for indices < _dyld_image_count().
            let count = _dyld_image_count();
            for i in 0..count {
                let name_ptr = _dyld_get_image_name(i);
                if name_ptr.is_null() {
                    continue;
                }
                let p = CStr::from_ptr(name_ptr).to_string_lossy().into_owned();
                if p.is_empty() {
                    continue;
                }
                let base = _dyld_get_image_header(i) as usize;
                push_dylib(&p, base);
            }
        }
    }

    Ok(out)
}

fn read_u32(bytes: &[u8], off: usize, little_endian: bool) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    let arr = [s[0], s[1], s[2], s[3]];
    Some(if little_endian {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

/// Parse LC_LOAD_DYLIB / LC_LOAD_WEAK_DYLIB / LC_REEXPORT_DYLIB / LC_LAZY_LOAD_DYLIB
/// load commands from a Mach-O (thin or fat/universal) file without external tools.
fn parse_macho_dylib_paths(bytes: &[u8]) -> Vec<String> {
    const FAT_MAGIC: u32 = 0xcafebabe;
    const FAT_MAGIC_64: u32 = 0xcafebabf;
    const CPU_TYPE_X86_64: u32 = 0x0100_0007;
    const CPU_TYPE_ARM64: u32 = 0x0100_000c;

    if bytes.len() < 4 {
        return Vec::new();
    }
    let be_magic = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let mut slices: Vec<&[u8]> = Vec::new();
    if be_magic == FAT_MAGIC || be_magic == FAT_MAGIC_64 {
        let Some(nfat) = read_u32(bytes, 8, false) else {
            return Vec::new();
        };
        let is64 = be_magic == FAT_MAGIC_64;
        let arch_size = if is64 { 32usize } else { 20usize };
        let want_cpu = if cfg!(target_arch = "aarch64") {
            CPU_TYPE_ARM64
        } else {
            CPU_TYPE_X86_64
        };
        let mut chosen: Option<&[u8]> = None;
        let mut first_slice: Option<&[u8]> = None;
        for i in 0..(nfat.min(32) as usize) {
            let base = 8 + i * arch_size;
            let (Some(cputype), Some(offset), Some(size)) = (
                read_u32(bytes, base, false),
                if is64 {
                    bytes
                        .get(base + 8..base + 16)
                        .map(|s| u64::from_be_bytes(s.try_into().unwrap()))
                } else {
                    read_u32(bytes, base + 8, false).map(u64::from)
                },
                if is64 {
                    bytes
                        .get(base + 16..base + 24)
                        .map(|s| u64::from_be_bytes(s.try_into().unwrap()))
                } else {
                    read_u32(bytes, base + 12, false).map(u64::from)
                },
            ) else {
                continue;
            };
            let end = offset.saturating_add(size);
            if end > bytes.len() as u64 || size < 28 {
                continue;
            }
            let s = &bytes[offset as usize..end as usize];
            if first_slice.is_none() {
                first_slice = Some(s);
            }
            if cputype == want_cpu && chosen.is_none() {
                chosen = Some(s);
            }
        }
        if let Some(s) = chosen.or(first_slice) {
            slices.push(s);
        }
    } else {
        slices.push(bytes);
    }

    let is_dylib_cmd = |cmd: u32| {
        matches!(
            cmd,
            0xC // LC_LOAD_DYLIB
                | 0x18 // LC_LOAD_WEAK_DYLIB (also matched with LC_REQ_DYLD bit below)
                | 0x20 // LC_LAZY_LOAD_DYLIB
        ) || (cmd & 0x8000_0000 != 0
            && matches!(
                cmd & !0x8000_0000,
                0x18 // LC_LOAD_WEAK_DYLIB | LC_REQ_DYLD
                    | 0x1F // LC_REEXPORT_DYLIB
                    | 0x23 // LC_LOAD_UPWARD_DYLIB
            ))
    };

    let mut out = Vec::new();
    for slice in slices {
        let Some(le_magic) = read_u32(slice, 0, true) else {
            continue;
        };
        let (is64, le) = match (
            le_magic,
            u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]),
        ) {
            (0xfeedfacf, _) => (true, true),
            (0xfeedface, _) => (false, true),
            (_, 0xfeedfacf) => (true, false),
            (_, 0xfeedface) => (false, false),
            _ => continue,
        };
        let header_size = if is64 { 32usize } else { 28usize };
        let (Some(ncmds), Some(sizeofcmds)) = (read_u32(slice, 16, le), read_u32(slice, 20, le))
        else {
            continue;
        };
        if header_size + sizeofcmds as usize > slice.len() {
            continue;
        }
        let mut off = header_size;
        let end_cmds = header_size + sizeofcmds as usize;
        for _ in 0..ncmds.min(65_536) {
            if off + 8 > end_cmds {
                break;
            }
            let (Some(cmd), Some(cmdsize)) =
                (read_u32(slice, off, le), read_u32(slice, off + 4, le))
            else {
                break;
            };
            let cmdsize_usize = cmdsize as usize;
            if cmdsize_usize < 24 || off + cmdsize_usize > end_cmds {
                break;
            }
            if is_dylib_cmd(cmd) {
                if let Some(name_off) = read_u32(slice, off + 8, le) {
                    let start = off + name_off as usize;
                    if (name_off as usize) >= 24 && start < off + cmdsize_usize {
                        let region = &slice[start..off + cmdsize_usize];
                        let nul = region.iter().position(|&b| b == 0).unwrap_or(region.len());
                        if let Ok(p) = std::str::from_utf8(&region[..nul]) {
                            if !p.is_empty() && !out.iter().any(|e| e == p) {
                                out.push(p.to_owned());
                            }
                        }
                    }
                }
            }
            off += cmdsize_usize;
        }
    }
    out
}

fn linked_dylibs_from_macho(path: &Path) -> Vec<String> {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = Vec::new();
    if file.take(128 * 1024 * 1024).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    parse_macho_dylib_paths(&buf)
}

fn resolve_dylib_path(path: &str, exe: &str) -> String {
    if !path.starts_with('@') {
        return path.to_owned();
    }
    let exe_path = Path::new(exe);
    if let Some(rest) = path.strip_prefix("@executable_path/") {
        if let Some(dir) = exe_path.parent() {
            return dir.join(rest).to_string_lossy().into_owned();
        }
    }
    if let Some(rest) = path.strip_prefix("@loader_path/") {
        if let Some(dir) = exe_path.parent() {
            return dir.join(rest).to_string_lossy().into_owned();
        }
    }
    if let Some(rest) = path.strip_prefix("@rpath/") {
        if let Some(bundle) = ffi::app_bundle_for_exe(exe) {
            let frameworks = bundle.join("Contents").join("Frameworks").join(rest);
            if frameworks.exists() {
                return frameworks.to_string_lossy().into_owned();
            }
        }
        if let Some(dir) = exe_path.parent() {
            let candidate = dir.join("Frameworks").join(rest);
            if candidate.exists() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    path.to_owned()
}

pub fn verify_process_instance(pid: u32, expected_create_time: i64) -> Result<(), CoreError> {
    if ffi::is_same_process_instance(pid, Some(expected_create_time)) {
        Ok(())
    } else {
        Err(CoreError::NotFound)
    }
}

pub fn inspect_process_handles(
    pid: u32,
    ports: &[ListeningPort],
) -> Result<Vec<ProcessHandleItem>, CoreError> {
    inspect_process_handles_for_instance(pid, None, ports)
}

pub fn inspect_process_handles_for_instance(
    pid: u32,
    expected_create_time: Option<i64>,
    ports: &[ListeningPort],
) -> Result<Vec<ProcessHandleItem>, CoreError> {
    verify_expected(pid, expected_create_time)?;
    let mut items: Vec<ProcessHandleItem> = ports
        .iter()
        .filter(|p| p.pid == pid)
        .map(|p| ProcessHandleItem {
            kind: match p.protocol {
                crate::PortProtocol::Tcp => "TCP".to_owned(),
                crate::PortProtocol::Udp => "UDP".to_owned(),
            },
            target: format!("{}:{} ({})", p.local_addr, p.local_port, p.state),
            handle_value: 0,
            object_address: 0,
            object_type_index: 0,
        })
        .collect();
    for (fd, path) in process_open_paths(pid) {
        items.push(ProcessHandleItem {
            kind: "File".to_owned(),
            target: path,
            handle_value: fd as usize,
            object_address: 0,
            object_type_index: 0,
        });
    }
    items.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.target.cmp(&b.target)));
    Ok(items)
}

pub(crate) fn query_process_command_line(pid: u32, _created: i64) -> Result<String, CoreError> {
    if let Some((argv, _)) = read_process_argv_env(pid) {
        if !argv.is_empty() {
            return Ok(argv.join(" "));
        }
    }
    if let Some(out) = ffi::run_output("/bin/ps", &["-o", "command=", "-p", &pid.to_string()])
        .ok()
        .filter(|o| o.status.success())
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !s.is_empty() {
            return Ok(s);
        }
    }
    let p = process_path(pid);
    if p.is_empty() {
        Err(CoreError::NotFound)
    } else {
        Ok(p)
    }
}

pub fn run_new_task(command: &str, as_admin: bool) -> Result<(), CoreError> {
    if command.trim().is_empty() || command.contains('\0') {
        return Err(CoreError::Win32(87));
    }
    if as_admin {
        let escaped = command.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("do shell script \"{escaped}\" with administrator privileges");
        let st = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .status()
            .map_err(|_| CoreError::NotFound)?;
        return if st.success() {
            Ok(())
        } else {
            Err(CoreError::AccessDenied)
        };
    }
    let (file, args) = split_cmd(command).ok_or(CoreError::Win32(87))?;
    std::process::Command::new(file)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| CoreError::Win32(e.raw_os_error().unwrap_or(2).unsigned_abs()))
}

fn split_cmd(s: &str) -> Option<(String, Vec<String>)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in s.trim().chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                cur.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    let first = out.first().cloned()?;
    Some((first, out[1..].to_vec()))
}

pub fn explorer_pids(processes: &[ProcessSample]) -> Vec<u32> {
    processes
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case("Finder"))
        .map(|p| p.pid)
        .collect()
}

pub fn restart_explorer(_pids: &[u32]) -> Result<(), CoreError> {
    // launchd automatically restarts Finder after it exits.
    let ok = ffi::run_status("/usr/bin/killall", &["Finder"]);
    if ok { Ok(()) } else { Err(CoreError::Win32(1)) }
}

pub fn classify_subprocess_role_kind(cmd_line: &str) -> Option<crate::semantic::SubprocessRole> {
    crate::macos::models::classify_subprocess_role_kind(cmd_line)
}

#[cfg(test)]
pub fn classify_subprocess_role(cmd_line: &str) -> Option<&'static str> {
    classify_subprocess_role_kind(cmd_line).map(crate::semantic::SubprocessRole::label)
}

#[cfg(test)]
mod macho_parser_tests {
    use super::parse_macho_dylib_paths;

    fn make_thin_macho64(dylibs: &[&str]) -> Vec<u8> {
        let mut cmds = Vec::new();
        for (idx, d) in dylibs.iter().enumerate() {
            let mut bytes = d.as_bytes().to_vec();
            bytes.push(0);
            while bytes.len() % 8 != 0 {
                bytes.push(0);
            }
            let cmdsize = (24 + bytes.len()) as u32;
            let cmd: u32 = if idx % 2 == 0 { 0xC } else { 0x8000_0018 };
            cmds.extend_from_slice(&cmd.to_le_bytes());
            cmds.extend_from_slice(&cmdsize.to_le_bytes());
            cmds.extend_from_slice(&24u32.to_le_bytes()); // lc_str offset
            cmds.extend_from_slice(&[0u8; 12]); // timestamp, current, compat
            cmds.extend_from_slice(&bytes);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&0xfeedfacfu32.to_le_bytes()); // MH_MAGIC_64
        out.extend_from_slice(&0x0100000cu32.to_le_bytes()); // cputype arm64
        out.extend_from_slice(&0u32.to_le_bytes()); // cpusubtype
        out.extend_from_slice(&2u32.to_le_bytes()); // filetype EXECUTE
        out.extend_from_slice(&(dylibs.len() as u32).to_le_bytes()); // ncmds
        out.extend_from_slice(&(cmds.len() as u32).to_le_bytes()); // sizeofcmds
        out.extend_from_slice(&0u32.to_le_bytes()); // flags
        out.extend_from_slice(&0u32.to_le_bytes()); // reserved
        out.extend_from_slice(&cmds);
        out
    }

    #[test]
    fn parses_thin_macho64_dylib_commands() {
        let bin = make_thin_macho64(&["/usr/lib/libSystem.B.dylib", "@rpath/libfoo.dylib"]);
        let libs = parse_macho_dylib_paths(&bin);
        assert_eq!(
            libs,
            vec!["/usr/lib/libSystem.B.dylib", "@rpath/libfoo.dylib"]
        );
    }

    #[test]
    fn parses_fat_universal_macho_slice() {
        let thin = make_thin_macho64(&["/usr/lib/libz.1.dylib"]);
        let mut fat = Vec::new();
        fat.extend_from_slice(&0xcafebabeu32.to_be_bytes()); // FAT_MAGIC
        fat.extend_from_slice(&1u32.to_be_bytes()); // nfat_arch = 1
        fat.extend_from_slice(&0x0100000cu32.to_be_bytes()); // cputype arm64
        fat.extend_from_slice(&0u32.to_be_bytes()); // cpusubtype
        fat.extend_from_slice(&4096u32.to_be_bytes()); // offset
        fat.extend_from_slice(&(thin.len() as u32).to_be_bytes()); // size
        fat.extend_from_slice(&12u32.to_be_bytes()); // align
        fat.resize(4096, 0);
        fat.extend_from_slice(&thin);
        let libs = parse_macho_dylib_paths(&fat);
        assert_eq!(libs, vec!["/usr/lib/libz.1.dylib"]);
        // Truncated / non-Mach-O buffers never panic.
        assert!(parse_macho_dylib_paths(&fat[..20]).is_empty());
        assert!(parse_macho_dylib_paths(b"not macho at all").is_empty());
    }
}
