//! Native macOS system telemetry collector (`SystemCollector`) using Mach host APIs,
//! libproc (`proc_pidinfo` / `proc_pid_rusage` / `proc_pidpath`), IOKit storage/accelerator
//! counters, Metal device properties, `getifaddrs`, and a background `nettop` sampler.

use crate::macos::models::CpuSource;
use crate::macos::ffi;
use crate::memory;
use crate::{
    CoreError, DiskSample, EXTRA_COL_ALL_MASK, EXTRA_COL_COMMAND_LINE, GpuAdapterSample,
    NetworkAdapterSample, ProcessCategory, ProcessGroup, ProcessKey, ProcessSample, SampleStatus,
    SystemSnapshot, SystemSummary,
};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::{BufRead, BufReader};
use std::os::unix::io::FromRawFd;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const PROCESSOR_CPU_LOAD_INFO: libc::c_int = 2;
const CPU_STATE_USER: usize = 0;
const CPU_STATE_SYSTEM: usize = 1;
const CPU_STATE_IDLE: usize = 2;
const CPU_STATE_NICE: usize = 3;

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut c_void;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(main_port: u32, matching: *const c_void, iter: *mut u32) -> i32;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IOObjectRelease(obj: u32) -> i32;
    fn IORegistryEntryCreateCFProperties(
        entry: u32,
        properties: *mut *mut c_void,
        allocator: *const c_void,
        options: u32,
    ) -> i32;
    fn IORegistryEntryGetChildIterator(
        entry: u32,
        plane: *const c_char,
        iter: *mut u32,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFCopyDescription(cf: *const c_void) -> *const c_void;
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, idx: isize) -> *const c_void;
    fn CFRelease(cf: *const c_void);
    fn CFNumberGetValue(num: *const c_void, theType: u32, valuePtr: *mut c_void) -> bool;
}

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCNetworkInterfaceCopyAll() -> *const c_void;
    fn SCNetworkInterfaceGetBSDName(interface: *const c_void) -> *const c_void;
    fn SCNetworkInterfaceGetLocalizedDisplayName(interface: *const c_void) -> *const c_void;
}

unsafe extern "C" {
    static mach_task_self_: u32;
    fn posix_openpt(flags: c_int) -> c_int;
    fn grantpt(fd: c_int) -> c_int;
    fn unlockpt(fd: c_int) -> c_int;
    fn ptsname(fd: c_int) -> *mut c_char;
    fn objc_msgSend();
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *const c_void;
}

fn monotonic_ms() -> u64 {
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct TimebaseInfo {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
    }
    static TIMEBASE: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    let &(numer, denom) = TIMEBASE.get_or_init(|| unsafe {
        let mut tb = TimebaseInfo::default();
        mach_timebase_info(&mut tb);
        (tb.numer as u64, (tb.denom as u64).max(1))
    });
    unsafe { (mach_absolute_time().saturating_mul(numer) / denom) / 1_000_000 }
}

fn array_object_at(arr: *const c_void, idx: isize) -> *mut c_void {
    unsafe {
        let f: unsafe extern "C" fn(*const c_void, *const c_void, isize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            arr,
            sel_registerName(b"objectAtIndex:\0".as_ptr().cast()),
            idx,
        )
    }
}

fn cf_dict_value(dict: *const c_void, key: &str) -> *const c_void {
    if dict.is_null() {
        return std::ptr::null();
    }
    unsafe {
        let k = ffi::cfstring_from_str(key);
        if k.is_null() {
            return std::ptr::null();
        }
        let v = CFDictionaryGetValue(dict, k as *const c_void);
        CFRelease(k);
        v
    }
}

unsafe fn cf_type_is_number(v: *const c_void) -> bool {
    if v.is_null() {
        return false;
    }
    unsafe {
        let desc = CFCopyDescription(v);
        if desc.is_null() {
            return false;
        }
        CFRelease(desc);
    }
    true
}

unsafe fn cf_number_f64(v: *const c_void) -> Option<f64> {
    if v.is_null() {
        return None;
    }
    unsafe {
        let mut out: f64 = 0.0;
        if CFNumberGetValue(v, 13, (&mut out as *mut f64).cast()) && out.is_finite() {
            Some(out)
        } else {
            None
        }
    }
}

struct GpuStatic {
    name: String,
    vendor_id: u32,
    vram_total_bytes: u64,
}

fn probe_gpu_static() -> GpuStatic {
    unsafe {
        let dev = MTLCreateSystemDefaultDevice();
        if dev.is_null() {
            return GpuStatic {
                name: String::new(),
                vendor_id: 0,
                vram_total_bytes: 0,
            };
        }
        let name_obj = ffi::msg_id0(dev, b"name\0");
        let name = ffi::string_from_nsstring(name_obj);
        // recommendedMaxWorkingSetSize -> NSUInteger/u64.
        let f: unsafe extern "C" fn(*mut c_void, *const c_void) -> u64 =
            std::mem::transmute(objc_msgSend as *const ());
        let vram = f(
            dev,
            sel_registerName(b"recommendedMaxWorkingSetSize\0".as_ptr().cast()),
        );
        ffi::msg_void0(dev, b"release\0");
        let lower = name.to_ascii_lowercase();
        let vendor_id = if lower.contains("apple") {
            0x106b
        } else if lower.contains("intel") {
            0x8086
        } else if lower.contains("amd") || lower.contains("radeon") {
            0x1002
        } else if lower.contains("nvidia") {
            0x10de
        } else {
            0
        };
        GpuStatic {
            name,
            vendor_id,
            vram_total_bytes: vram,
        }
    }
}

#[derive(Clone)]
#[derive(Debug)]
struct GpuLive {
    utilization: f32,
    engine_3d: f32,
    engine_copy: f32,
    encode: f32,
    decode: f32,
    vram_used: u64,
    measured: bool,
}

fn read_gpu_live() -> GpuLive {
    let mut live = GpuLive {
        utilization: 0.0,
        engine_3d: 0.0,
        engine_copy: 0.0,
        encode: 0.0,
        decode: 0.0,
        vram_used: 0,
        measured: false,
    };
    unsafe {
        let class_name = std::ffi::CString::new("IOAccelerator").unwrap();
        let matching = IOServiceMatching(class_name.as_ptr());
        if matching.is_null() { return live; }
        let mut iter: u32 = 0;
        let mkr = IOServiceGetMatchingServices(0, matching, &mut iter);
        if mkr != 0 || iter == 0 { return live; }
        loop {
            let entry = IOIteratorNext(iter);
            if entry == 0 {
                break;
            }
            let mut props: *mut c_void = std::ptr::null_mut();
            if IORegistryEntryCreateCFProperties(
                entry,
                &mut props,
                ffi::kCFAllocatorDefault,
                0,
            ) == 0
                && !props.is_null()
            {
                let stats = cf_dict_value(props as *const c_void, "PerformanceStatistics");
                let du = if !stats.is_null() { cf_dict_value(stats, "Device Utilization %") } else { std::ptr::null() };
                if !stats.is_null() {
                    if let Some(u) = cf_number_f64(cf_dict_value(stats, "Device Utilization %")) {
                        live.utilization = u.clamp(0.0, 100.0) as f32;
                        live.measured = true;
                    }
                    live.engine_3d = cf_number_f64(cf_dict_value(
                        stats,
                        "Renderer Utilization %",
                    ))
                    .unwrap_or(live.utilization as f64)
                    .clamp(0.0, 100.0) as f32;
                    live.encode = cf_number_f64(cf_dict_value(
                        stats,
                        "Video Encode Utilization %",
                    ))
                    .unwrap_or(0.0)
                    .clamp(0.0, 100.0) as f32;
                    live.decode = cf_number_f64(cf_dict_value(
                        stats,
                        "Video Decode Utilization %",
                    ))
                    .unwrap_or(0.0)
                    .clamp(0.0, 100.0) as f32;
                    live.vram_used = cf_number_f64(cf_dict_value(
                        stats,
                        "In use system memory",
                    ))
                    .unwrap_or(0.0)
                    .max(0.0) as u64;
                }
                CFRelease(props as *const c_void);
            }
            IOObjectRelease(entry);
            if live.measured {
                break;
            }
        }
        IOObjectRelease(iter);
    }
    live
}

#[derive(Clone, Copy, Default)]
struct DiskIoTotals {
    read_bytes: u64,
    write_bytes: u64,
    total_time_ns: u64,
    has_time: bool,
}

fn read_disk_io_by_bsd_number() -> HashMap<u32, DiskIoTotals> {
    let mut out = HashMap::new();
    unsafe {
        let class_name = std::ffi::CString::new("IOBlockStorageDriver").unwrap();
        let matching = IOServiceMatching(class_name.as_ptr());
        if matching.is_null() {
            return out;
        }
        let mut iter: u32 = 0;
        if IOServiceGetMatchingServices(0, matching, &mut iter) != 0 || iter == 0 {
            return out;
        }
        let plane = std::ffi::CString::new("IOService").unwrap();
        loop {
            let entry = IOIteratorNext(iter);
            if entry == 0 {
                break;
            }
            // Find whole disk BSD name from child IOMedia entries.
            let mut bsd_whole: Option<String> = None;
            let mut child_iter: u32 = 0;
            if IORegistryEntryGetChildIterator(entry, plane.as_ptr(), &mut child_iter) == 0
                && child_iter != 0
            {
                loop {
                    let child = IOIteratorNext(child_iter);
                    if child == 0 {
                        break;
                    }
                    let mut cprops: *mut c_void = std::ptr::null_mut();
                    if IORegistryEntryCreateCFProperties(
                        child,
                        &mut cprops,
                        ffi::kCFAllocatorDefault,
                        0,
                    ) == 0
                        && !cprops.is_null()
                    {

                        if let Some(s) = cf_str_prop(cprops as *const c_void, "BSD Name") {
                            if let Some(num_str) = s.strip_prefix("disk") {
                                let digits: String =
                                    num_str.chars().take_while(|c| c.is_ascii_digit()).collect();
                                if !digits.is_empty() {
                                    bsd_whole = Some(digits);
                                }
                            }
                        }
                        CFRelease(cprops as *const c_void);
                    }
                    IOObjectRelease(child);
                    if bsd_whole.is_some() {
                        break;
                    }
                }
                IOObjectRelease(child_iter);
            }

            let mut props: *mut c_void = std::ptr::null_mut();
            if IORegistryEntryCreateCFProperties(
                entry,
                &mut props,
                ffi::kCFAllocatorDefault,
                0,
            ) == 0
                && !props.is_null()
            {
                let stats = cf_dict_value(props as *const c_void, "Statistics");
                if let (Some(dev_num), false) = (bsd_whole.as_ref().and_then(|d| d.parse::<u32>().ok()), stats.is_null()) {
                    let rb = cf_number_f64(cf_dict_value(stats, "Bytes (Read)")).unwrap_or(0.0).max(0.0) as u64;
                    let wb = cf_number_f64(cf_dict_value(stats, "Bytes (Write)")).unwrap_or(0.0).max(0.0) as u64;
                    let tt_val = cf_dict_value(stats, "Total Time (Read)");
                    let tw_val = cf_dict_value(stats, "Total Time (Write)");
                    let has_time = !tt_val.is_null() && !tw_val.is_null();
                    let tt = (cf_number_f64(tt_val).unwrap_or(0.0).max(0.0)
                        + cf_number_f64(tw_val).unwrap_or(0.0).max(0.0)) as u64;
                    out.insert(
                        dev_num,
                        DiskIoTotals {
                            read_bytes: rb,
                            write_bytes: wb,
                            total_time_ns: tt,
                            has_time,
                        },
                    );
                }
                CFRelease(props as *const c_void);
            }
            IOObjectRelease(entry);
        }
        IOObjectRelease(iter);
    }
    out
}

unsafe fn cf_str_prop(dict: *const c_void, key: &str) -> Option<String> {
    let v = cf_dict_value(dict, key);
    if v.is_null() {
        None
    } else {
        Some(ffi::string_from_cfstring(v))
    }
}

// Avoid name collision with ffi helper in inline block above.


fn network_service_names() -> HashMap<String, String> {
    let mut map = HashMap::new();
    unsafe {
        let arr = SCNetworkInterfaceCopyAll();
        if arr.is_null() {
            return map;
        }
        let n = CFArrayGetCount(arr).max(0);
        for i in 0..n {
            let iface = CFArrayGetValueAtIndex(arr, i);
            if iface.is_null() {
                continue;
            }
            let bsd_ref = SCNetworkInterfaceGetBSDName(iface);
            if bsd_ref.is_null() {
                continue;
            }
            let bsd = ffi::string_from_cfstring(bsd_ref);
            let label_ref = SCNetworkInterfaceGetLocalizedDisplayName(iface);
            if !label_ref.is_null() {
                let label = ffi::string_from_cfstring(label_ref);
                if !bsd.is_empty() && !label.is_empty() {
                    map.insert(bsd, label);
                }
            }
        }
        CFRelease(arr);
    }
    map
}

#[derive(Default)]
struct RawIfStats {
    ibytes: u32,
    obytes: u32,
    baudrate: u32,
    flags: u32,
    ip_v4: Option<std::net::Ipv4Addr>,
}

fn read_interface_stats() -> HashMap<String, RawIfStats> {
    let mut out = HashMap::new();
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 || head.is_null() {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let entry = &*cur;
            if !entry.ifa_name.is_null() {
                let name = CStr::from_ptr(entry.ifa_name).to_string_lossy().into_owned();
                let e = out.entry(name.clone()).or_insert_with(RawIfStats::default);
                e.flags = entry.ifa_flags as u32;
                if !entry.ifa_addr.is_null() {
                    let fam = (*entry.ifa_addr).sa_family as c_int;
                    if fam == libc::AF_LINK && !entry.ifa_data.is_null() {
                        // Darwin struct if_data verified offsets:
                        // ifi_baudrate u32 @16, ifi_ibytes u32 @40, ifi_obytes u32 @44.
                        let p = entry.ifa_data as *const u8;
                        e.baudrate = std::ptr::read_unaligned(p.add(16) as *const u32);
                        e.ibytes = std::ptr::read_unaligned(p.add(40) as *const u32);
                        e.obytes = std::ptr::read_unaligned(p.add(44) as *const u32);
                    } else if fam == libc::AF_INET {
                        let sa = entry.ifa_addr as *const libc::sockaddr_in;
                        let ip_u32 = (*sa).sin_addr.s_addr;
                        e.ip_v4 = Some(std::net::Ipv4Addr::from(u32::from_be(ip_u32)));
                    }
                }
            }
            cur = entry.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

fn default_egress_interface(stats: &HashMap<String, RawIfStats>) -> Option<String> {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return None;
        }
        let dest = libc::sockaddr_in {
            sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
            sin_family: libc::AF_INET as u8,
            sin_port: u16::to_be(53),
            sin_addr: libc::in_addr {
                s_addr: u32::from_ne_bytes([8, 8, 8, 8]),
            },
            sin_zero: [0; 8],
        };
        let r = libc::connect(
            fd,
            (&dest as *const libc::sockaddr_in).cast(),
            std::mem::size_of::<libc::sockaddr_in>() as u32,
        );
        let mut local: libc::sockaddr_in = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::sockaddr_in>() as u32;
        let gr = if r == 0 {
            libc::getsockname(fd, (&mut local as *mut libc::sockaddr_in).cast(), &mut len)
        } else {
            -1
        };
        libc::close(fd);
        if r != 0 || gr != 0 {
            return None;
        }
        let ip = std::net::Ipv4Addr::from(u32::from_be(local.sin_addr.s_addr));
        for (name, s) in stats {
            if s.ip_v4 == Some(ip) {
                return Some(name.clone());
            }
        }
        None
    }
}

struct ProcPrev {
    create_time: i64,
    user_ns: u64,
    sys_ns: u64,
    read_bytes: u64,
    write_bytes: u64,
    pageins: u64,
}

#[derive(Default)]
struct NettopShared {
    rates: HashMap<u32, (u64, u64)>,
    primed: bool,
}

struct NettopSession {
    child: Option<Child>,
    shared: Arc<Mutex<NettopShared>>,
    stop: Arc<AtomicBool>,
}

impl NettopSession {
    fn start() -> Option<Self> {
        // `-L 0` selects nettop's CSV logging mode (no curses), while a PTY on stdout
        // makes libc's stdio line-buffered so CSV sample blocks stream in real time.
        unsafe extern "C" {
            fn posix_openpt(oflag: libc::c_int) -> libc::c_int;
            fn grantpt(fd: libc::c_int) -> libc::c_int;
            fn unlockpt(fd: libc::c_int) -> libc::c_int;
            fn ptsname(fd: libc::c_int) -> *mut libc::c_char;
        }
        use std::os::fd::FromRawFd;
        unsafe {
            let master_fd = posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            if master_fd < 0 { return None; }
            if grantpt(master_fd) != 0 || unlockpt(master_fd) != 0 {
                libc::close(master_fd);
                return None;
            }
            let name_ptr = ptsname(master_fd);
            if name_ptr.is_null() {
                libc::close(master_fd);
                return None;
            }
            let cpath = std::ffi::CString::new(CStr::from_ptr(name_ptr).to_bytes()).ok()?;
            let slave_fd = libc::open(cpath.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
            if slave_fd < 0 {
                libc::close(master_fd);
                return None;
            }
            let mut tio: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(slave_fd, &mut tio) == 0 {
                libc::cfmakeraw(&mut tio);
                libc::tcsetattr(slave_fd, libc::TCSANOW, &tio);
            }
            let master_file = std::fs::File::from_raw_fd(master_fd);
            let slave_file = std::fs::File::from_raw_fd(slave_fd);
            let spawned = Command::new("/usr/bin/nettop")
                .args(["-L", "0", "-P", "-s", "1", "-J", "bytes_in,bytes_out"])
                .stdin(Stdio::null())
                .stdout(Stdio::from(slave_file))
                .stderr(Stdio::null())
                .spawn();
            let child = match spawned {
                Ok(c) => c,
                Err(_) => return None,
            };
            let shared = Arc::new(Mutex::new(NettopShared::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let shared_thread = Arc::clone(&shared);
            let stop_thread = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("velt-nettop-reader".to_owned())
                .spawn(move || {
                    let reader = BufReader::new(master_file);
                    let mut current: HashMap<u32, (u64, u64)> = HashMap::new();
                    let mut prev: Option<(HashMap<u32, (u64, u64)>, Instant)> = None;
                    for line in reader.lines() {
                        if stop_thread.load(Ordering::Acquire) {
                            break;
                        }
                        let Ok(line) = line else { break };
                        let line = line.trim_end_matches(['\r', '\n']);
                        if line.is_empty() {
                            continue;
                        }
                        // Sample header block (`,bytes_in,bytes_out,`) delimits sample batches.
                        if line.starts_with(',') {
                            let now = Instant::now();
                            if !current.is_empty() {
                                if let Some((prev_map, prev_at)) = &prev {
                                    let dt = now.duration_since(*prev_at).as_secs_f64();
                                    if dt >= 0.3 {
                                        let mut rates = HashMap::with_capacity(current.len());
                                        for (pid, (rx, tx)) in &current {
                                            let (prx, ptx) = prev_map.get(pid).copied().unwrap_or((0, 0));
                                            let rx_bps = (rx.saturating_sub(prx) as f64 / dt).max(0.0) as u64;
                                            let tx_bps = (tx.saturating_sub(ptx) as f64 / dt).max(0.0) as u64;
                                            rates.insert(*pid, (rx_bps, tx_bps));
                                        }
                                        let mut sh = shared_thread.lock().unwrap_or_else(|e| e.into_inner());
                                        sh.rates = rates;
                                        sh.primed = true;
                                    }
                                }
                                prev = Some((std::mem::take(&mut current), now));
                            }
                            continue;
                        }
                        let mut cols = line.split(',');
                        let Some(name_pid) = cols.next() else { continue };
                        let Some(in_s) = cols.next() else { continue };
                        let Some(out_s) = cols.next() else { continue };
                        let Some(dot) = name_pid.rfind('.') else { continue };
                        let Ok(pid) = name_pid[dot + 1..].parse::<u32>() else { continue };
                        let Ok(rx) = in_s.trim().parse::<u64>() else { continue };
                        let Ok(tx) = out_s.trim().parse::<u64>() else { continue };
                        current.insert(pid, (rx, tx));
                    }
                    let mut sh = shared_thread.lock().unwrap_or_else(|e| e.into_inner());
                    sh.rates.clear();
                })
                .ok()?;
            Some(Self {
                child: Some(child),
                shared,
                stop,
            })
        }
    }
}

impl Drop for NettopSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Clone)]
struct RunningAppInfo {
    localized_name: String,
    is_gui: bool,
    is_hidden: bool,
}

fn collect_running_apps() -> HashMap<u32, RunningAppInfo> {
    let mut map = HashMap::new();
    unsafe {
        let pool = ffi::msg_id0(
            ffi::msg_id0(
                objc_getClass(b"NSAutoreleasePool\0".as_ptr().cast()),
                b"alloc\0",
            ),
            b"init\0",
        );
        let ws = ffi::msg_id0(
            objc_getClass(b"NSWorkspace\0".as_ptr().cast()),
            b"sharedWorkspace\0",
        );
        let apps = if ws.is_null() {
            std::ptr::null_mut()
        } else {
            ffi::msg_id0(ws, b"runningApplications\0")
        };
        if !apps.is_null() {
            let f_cnt: unsafe extern "C" fn(*mut c_void, *const c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let n = f_cnt(
                apps,
                sel_registerName(b"count\0".as_ptr().cast()),
            )
            .max(0);
            for i in 0..n {
                let app = array_object_at(apps as *const c_void, i);
                if app.is_null() {
                    continue;
                }
                let f_pid: unsafe extern "C" fn(*mut c_void, *const c_void) -> i32 =
                    std::mem::transmute(objc_msgSend as *const ());
                let pid = f_pid(
                    app,
                    sel_registerName(b"processIdentifier\0".as_ptr().cast()),
                );
                if pid <= 0 {
                    continue;
                }
                let policy = ffi::msg_isize0(app, b"activationPolicy\0");
                let is_hidden = ffi::msg_bool0(app, b"isHidden\0");
                let name_obj = ffi::msg_id0(app, b"localizedName\0");
                let localized_name = ffi::string_from_nsstring(name_obj);
                map.insert(
                    pid as u32,
                    RunningAppInfo {
                        localized_name,
                        is_gui: policy == 0, // NSApplicationActivationPolicyRegular
                        is_hidden,
                    },
                );
            }
        }
        ffi::msg_void0(pool, b"drain\0");
    }
    map
}

struct ProcArchInfo {
    cpu_type: i32,
    cpu_subtype: i32,
}

fn process_arch(pid: u32) -> String {
    const PROC_PIDARCHINFO: libc::c_int = 19;
    unsafe {
        let mut a = ProcArchInfo {
            cpu_type: 0,
            cpu_subtype: 0,
        };
        let n = libc::proc_pidinfo(
            pid as i32,
            PROC_PIDARCHINFO,
            0,
            (&mut a as *mut ProcArchInfo).cast(),
            8,
        );
        if n as usize == 8 {
            if a.cpu_type == 0x0100_000c {
                "arm64".to_owned()
            } else if a.cpu_type == 0x0100_0007 {
                "x64".to_owned()
            } else {
                "arm64".to_owned()
            }
        } else if cfg!(target_arch = "aarch64") {
            "arm64".to_owned()
        } else {
            "x64".to_owned()
        }
    }
}

fn read_rusage_v4(pid: u32) -> Option<libc::rusage_info_v4> {
    unsafe {
        let mut ru: libc::rusage_info_v4 = std::mem::zeroed();
        let rc = libc::proc_pid_rusage(
            pid as i32,
            4, // RUSAGE_INFO_V4
            (&mut ru as *mut libc::rusage_info_v4).cast(),
        );
        if rc == 0 { Some(ru) } else { None }
    }
}

fn base_sample(pid: u32, name: String) -> ProcessSample {
    ProcessSample {
        pid,
        ppid: 0,
        name,
        group: ProcessGroup::Background,
        cpu_percent: 0.0,
        private_working_set: 0,
        working_set_size: 0,
        disk_bytes_per_sec: 0,
        net_bps: 0,
        threads: 0,
        handles: 0,
        priority_base: 0,
        is_suspended: false,
        session_id: 0,
        commit_bytes: 0,
        kernel_percent: 0.0,
        user_percent: 0.0,
        read_total_bytes: 0,
        write_total_bytes: 0,
        create_time: 0,
        exe_path: Arc::from(""),
        file_description: Arc::from(""),
        window_title: String::new(),
        subprocess_role: None,
        semantic_tag: crate::SemanticTag::None,
        user: Arc::from(""),
        arch: String::new(),
        integrity: String::new(),
        is_efficiency_mode: false,
        is_hung: false,
        has_visible_window: false,
        category: ProcessCategory::Background,
        gpu_percent: 0.0,
        context_switches: 0,
        hard_faults: 0,
        paged_pool_bytes: 0,
        non_paged_pool_bytes: 0,
        gpu_dedicated_bytes: 0,
        gpu_shared_bytes: 0,
        command_line: Arc::from(""),
        file_version: Arc::from(""),
        webview_host_name: Arc::from(""),
        webview_host_exe_path: Arc::from(""),
    }
}

pub struct SystemCollector {
    logical_cpus: u32,
    cpu_name: String,
    cpu_mhz: u32,
    cpu_mhz_is_live: bool,
    cpu_use_utility: bool,
    selected_net_adapter: Option<u64>,
    extra_cols_mask: u32,
    stop_flag: Arc<AtomicBool>,
    last_sample: Option<Instant>,
    prev_cores: Vec<[u64; 4]>,
    prev_net: HashMap<u64, (u32, u32)>,
    prev_proc: HashMap<u32, ProcPrev>,
    prev_disk: HashMap<u32, DiskIoTotals>,
    last_valid_gpu_util: f32,
    disk_catalog: Option<Arc<crate::DiskCatalog>>,
    last_catalog_probe: Option<Instant>,
    uid_names: HashMap<u32, Arc<str>>,
    desc_cache: HashMap<String, Arc<str>>,
    ver_cache: HashMap<String, Arc<str>>,
    cmd_cache: HashMap<u32, (i64, Arc<str>)>,
    net_service_names: HashMap<String, String>,
    gpu_static: GpuStatic,
    nettop: Option<NettopSession>,
    telemetry_ready: bool,
}

impl SystemCollector {
    pub fn new() -> Result<Self, CoreError> {
        let mut c = Self::new_fast()?;
        c.init_telemetry();
        Ok(c)
    }

    pub fn new_fast() -> Result<Self, CoreError> {
        let logical_cpus = ffi::sysctl_u64("hw.logicalcpu")
            .map(|n| n as u32)
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get() as u32)
                    .unwrap_or(1)
            })
            .max(1);
        let cpu_name = ffi::sysctl_string("machdep.cpu.brand_string")
            .or_else(|| ffi::sysctl_string("hw.model"))
            .unwrap_or_else(|| "Apple Silicon".to_owned());
        let hz = ffi::sysctl_u64("hw.cpufrequency")
            .or_else(|| ffi::sysctl_u64("hw.cpufrequency_max"))
            .unwrap_or(0);
        Ok(Self {
            logical_cpus,
            cpu_name,
            cpu_mhz: (hz / 1_000_000) as u32,
            cpu_mhz_is_live: false,
            cpu_use_utility: false,
            selected_net_adapter: None,
            extra_cols_mask: 0,
            stop_flag: Arc::new(AtomicBool::new(false)),
            last_sample: None,
            prev_cores: Vec::new(),
            prev_net: HashMap::new(),
            prev_proc: HashMap::new(),
            prev_disk: HashMap::new(),
            last_valid_gpu_util: 0.0,
            disk_catalog: None,
            last_catalog_probe: None,
            uid_names: HashMap::new(),
            desc_cache: HashMap::new(),
            ver_cache: HashMap::new(),
            cmd_cache: HashMap::new(),
            net_service_names: network_service_names(),
            gpu_static: probe_gpu_static(),
            nettop: None,
            telemetry_ready: false,
        })
    }

    pub fn set_stop_flag(&mut self, flag: Arc<AtomicBool>) {
        self.stop_flag = flag;
    }

    fn check_stop(&self) -> Result<(), CoreError> {
        if self.stop_flag.load(Ordering::Acquire) {
            Err(CoreError::Win32(1223)) // ERROR_CANCELLED numeric code, matching existing app handling
        } else {
            Ok(())
        }
    }

    pub fn init_telemetry(&mut self) {
        if self.telemetry_ready || self.check_stop().is_err() {
            return;
        }
        if self.disk_catalog.is_none() {
            self.disk_catalog = Some(Arc::new(crate::disk_info::probe_disk_catalog()));
            self.last_catalog_probe = Some(Instant::now());
        }
        if self.nettop.is_none() {
            self.nettop = NettopSession::start();
        }
        self.telemetry_ready = true;
    }

    pub fn set_net_adapter(&mut self, luid: Option<u64>) {
        self.selected_net_adapter = luid;
    }

    pub fn set_cpu_use_utility(&mut self, use_utility: bool) {
        self.cpu_use_utility = use_utility;
    }

    pub fn set_extra_cols_mask(&mut self, mask: u32) {
        self.extra_cols_mask = mask & EXTRA_COL_ALL_MASK;
    }

    pub fn collect_fast_initial(&mut self) -> Result<SystemSnapshot, CoreError> {
        self.collect_inner(false, Some(16), true)
    }

    pub fn collect(&mut self) -> Result<SystemSnapshot, CoreError> {
        self.collect_with_ports(true)
    }

    pub fn collect_with_ports(&mut self, include_ports: bool) -> Result<SystemSnapshot, CoreError> {
        self.collect_with_ports_batched(include_ports, Some(64))
    }

    pub fn collect_with_ports_batched(
        &mut self,
        include_ports: bool,
        meta_batch_limit: Option<usize>,
    ) -> Result<SystemSnapshot, CoreError> {
        if !self.telemetry_ready {
            self.init_telemetry();
        }
        self.collect_inner(include_ports, meta_batch_limit, false)
    }

    fn read_cpu_ticks(&self) -> Option<Vec<[u64; 4]>> {
        unsafe {
            let mut cpu_count: libc::natural_t = 0;
            let mut raw_info: *mut libc::c_int = std::ptr::null_mut();
            let mut info_cnt: libc::mach_msg_type_number_t = 0;
            let kr = libc::host_processor_info(
                libc::mach_host_self(),
                PROCESSOR_CPU_LOAD_INFO,
                &mut cpu_count,
                (&mut raw_info as *mut *mut libc::c_int).cast(),
                &mut info_cnt,
            );
            if kr != 0 || raw_info.is_null() || cpu_count == 0 {
                return None;
            }
            let count = cpu_count as usize;
            let items = std::slice::from_raw_parts(
                raw_info as *const libc::processor_cpu_load_info,
                count,
            );
            let out: Vec<[u64; 4]> = items
                .iter()
                .map(|c| {
                    [
                        c.cpu_ticks[CPU_STATE_USER] as u64,
                        c.cpu_ticks[CPU_STATE_SYSTEM] as u64,
                        c.cpu_ticks[CPU_STATE_IDLE] as u64,
                        c.cpu_ticks[CPU_STATE_NICE] as u64,
                    ]
                })
                .collect();
            let bytes = (info_cnt as usize) * std::mem::size_of::<libc::c_int>();
            let _ = libc::vm_deallocate(mach_task_self_, raw_info as usize, bytes as _);
            Some(out)
        }
    }

    fn collect_inner(
        &mut self,
        include_ports: bool,
        meta_batch_limit: Option<usize>,
        fast_initial: bool,
    ) -> Result<SystemSnapshot, CoreError> {
        self.check_stop()?;
        let sample_now = Instant::now();
        let dt = self
            .last_sample
            .map(|t| sample_now.duration_since(t).as_secs_f64())
            .unwrap_or(1.0);
        let has_baseline = self.last_sample.is_some() && dt >= 0.05;

        // 1. CPU ticks per logical processor.
        let cur_cores = self.read_cpu_ticks().unwrap_or_default();
        let mut per_core_cpu = vec![0.0f32; self.logical_cpus as usize];
        let (mut total_cpu_pct, mut kernel_pct_sum, mut user_pct_sum) = (0.0f32, 0.0f32, 0.0f32);
        let mut any_cpu_delta = false;
        if cur_cores.len() == self.prev_cores.len() && !cur_cores.is_empty() {
            let mut sum_busy = 0.0f64;
            let mut sum_sys = 0.0f64;
            let mut sum_user = 0.0f64;
            let mut sum_tot = 0.0f64;
            for (i, (c, p)) in cur_cores.iter().zip(self.prev_cores.iter()).enumerate() {
                let du = c[CPU_STATE_USER].saturating_sub(p[CPU_STATE_USER]) as f64;
                let ds = c[CPU_STATE_SYSTEM].saturating_sub(p[CPU_STATE_SYSTEM]) as f64;
                let di = c[CPU_STATE_IDLE].saturating_sub(p[CPU_STATE_IDLE]) as f64;
                let dn = c[CPU_STATE_NICE].saturating_sub(p[CPU_STATE_NICE]) as f64;
                let tot = du + ds + di + dn;
                let busy = du + ds + dn;
                if let Some(slot) = per_core_cpu.get_mut(i) {
                    *slot = if tot > 0.0 { (busy / tot * 100.0) as f32 } else { 0.0 };
                }
                sum_busy += busy;
                sum_sys += ds;
                sum_user += du + dn;
                sum_tot += tot;
            }
            if sum_tot > 0.0 {
                total_cpu_pct = (sum_busy / sum_tot * 100.0).clamp(0.0, 100.0) as f32;
                kernel_pct_sum = (sum_sys / sum_tot * 100.0) as f32;
                user_pct_sum = (sum_user / sum_tot * 100.0) as f32;
                any_cpu_delta = true;
            }
        }
        self.prev_cores = cur_cores;

        // 2. Memory from Mach host_statistics64 (one snapshot).
        let overview = memory::query_memory_overview();

        // 3. Network interfaces from getifaddrs.
        let raw_if = read_interface_stats();
        let _default_if = default_egress_interface(&raw_if);
        let mut net_adapters = Vec::new();
        let mut next_prev_net = HashMap::new();
        let mut net_pending_luids = Vec::new();
        for (ifname, st) in &raw_if {
            // Skip pure loopback virtual interfaces from adapter list or mark non-hardware.
            let is_loopback = (st.flags & libc::IFF_LOOPBACK as u32) != 0;
            if is_loopback || ifname.starts_with("lo") {
                continue;
            }
            let is_virtual_prefix = ["utun", "bridge", "awdl", "llw", "gif", "stf", "p2p"]
                .iter()
                .any(|p| ifname.starts_with(p));
            let is_hardware = !is_virtual_prefix
                && (ifname.starts_with("en") || ifname.starts_with("eth") || ifname.starts_with("wl"));
            // Include virtual adapters with non-zero traffic or hardware ones (task manager shows physical/active NICs).
            if !is_hardware && st.ibytes == 0 && st.obytes == 0 {
                continue;
            }
            let luid = unsafe { libc::if_nametoindex(std::ffi::CString::new(ifname.as_str()).unwrap().as_ptr()) } as u64;
            if luid == 0 {
                continue;
            }
            next_prev_net.insert(luid, (st.ibytes, st.obytes));
            let (rx_rate, tx_rate) = if let Some((prx, ptx)) = self.prev_net.get(&luid) {
                if has_baseline {
                    (
                        (st.ibytes.wrapping_sub(*prx) as f64 / dt.max(0.05)) as u64,
                        (st.obytes.wrapping_sub(*ptx) as f64 / dt.max(0.05)) as u64,
                    )
                } else {
                    net_pending_luids.push(luid);
                    (0, 0)
                }
            } else {
                net_pending_luids.push(luid);
                (0, 0)
            };
            let label = self
                .net_service_names
                .get(ifname)
                .cloned()
                .unwrap_or_else(|| ifname.clone());
            net_adapters.push(NetworkAdapterSample {
                luid,
                name: label,
                description: ifname.clone(),
                is_hardware,
                is_default_egress: false,
                rx_bytes_per_sec: rx_rate,
                tx_bytes_per_sec: tx_rate,
                link_speed_bps: st.baudrate as u64,
            });
        }
        let default_egress_idx = default_egress_interface(&raw_if).and_then(|name| {
            net_adapters.iter().position(|a| a.description == name)
        });
        if let Some(i) = default_egress_idx {
            net_adapters[i].is_default_egress = true;
        }
        let network_status = if net_adapters.is_empty() {
            SampleStatus::Unavailable
        } else {
            SampleStatus::Ready
        };
        net_adapters.sort_by(|a, b| b.is_hardware.cmp(&a.is_hardware).then(a.name.cmp(&b.name)));
        let (net_rx, net_tx, net_label, net_link) =
            crate::select_network_summary(&net_adapters, self.selected_net_adapter);
        self.prev_net = next_prev_net;

        // 4. Disk IO counters from IOKit + catalog.
        let catalog_dirty = self
            .last_catalog_probe
            .is_none_or(|t| t.elapsed().as_secs() >= 60);
        if self.disk_catalog.is_none() || catalog_dirty {
            self.disk_catalog = Some(Arc::new(crate::disk_info::probe_disk_catalog()));
            self.last_catalog_probe = Some(Instant::now());
        }
        let disk_io = read_disk_io_by_bsd_number();
        let mut next_prev_disk = HashMap::new();
        let mut disks = Vec::new();
        if let Some(cat) = &self.disk_catalog {
            for d in cat.disks.iter() {
                let stats = disk_io.get(&d.device_number).copied().unwrap_or_default();
                next_prev_disk.insert(d.device_number, stats);
                let (mut read_bps, mut write_bps, mut active_pct, mut throughput_ok) = (0u64, 0u64, 0.0f32, false);
                if let Some(prev) = self.prev_disk.get(&d.device_number).filter(|_| has_baseline) {
                    throughput_ok = true;
                    read_bps = (stats.read_bytes.saturating_sub(prev.read_bytes) as f64 / dt) as u64;
                    write_bps = (stats.write_bytes.saturating_sub(prev.write_bytes) as f64 / dt) as u64;
                    if stats.has_time && prev.has_time {
                        let busy_ns = stats.total_time_ns.saturating_sub(prev.total_time_ns) as f64;
                        active_pct = (busy_ns / (dt * 1_000_000_000.0) * 100.0).clamp(0.0, 100.0) as f32;
                    }
                }
                let instance = format!("{} {}", d.device_number, d.model);
                disks.push(DiskSample {
                    instance,
                    device_number: Some(d.device_number),
                    drive_letters: d.drive_letters,
                    active_available: stats.has_time && throughput_ok,
                    throughput_available: throughput_ok,
                    active_percent: active_pct,
                    read_bytes_per_sec: read_bps,
                    write_bytes_per_sec: write_bps,
                    queue_length: None,
                    avg_latency_ms: None,
                });
            }
        }
        // If catalog was empty (e.g. sandbox restriction), fall back to IOKit entries.
        if disks.is_empty() {
            for (dev, cur) in &disk_io {
                let mut r_bps = 0;
                let mut w_bps = 0;
                if let Some(p) = self.prev_disk.get(dev).filter(|_| has_baseline) {
                    r_bps = (cur.read_bytes.saturating_sub(p.read_bytes) as f64 / dt) as u64;
                    w_bps = (cur.write_bytes.saturating_sub(p.write_bytes) as f64 / dt) as u64;
                }
                disks.push(DiskSample {
                    instance: format!("{dev}"),
                    device_number: Some(*dev),
                    drive_letters: 0,
                    active_available: false,
                    throughput_available: has_baseline,
                    active_percent: 0.0,
                    read_bytes_per_sec: r_bps,
                    write_bytes_per_sec: w_bps,
                    queue_length: None,
                    avg_latency_ms: None,
                });
                next_prev_disk.insert(*dev, *cur);
            }
        }
        self.prev_disk = next_prev_disk;
        let valid_active: Vec<f32> = disks
            .iter()
            .filter(|d| d.active_available)
            .map(|d| d.active_percent)
            .collect();
        let disk_active_percent = if valid_active.is_empty() {
            0.0
        } else {
            valid_active.iter().sum::<f32>() / valid_active.len() as f32
        };
        let disk_max_active_percent = disks
            .iter()
            .filter(|d| d.active_available)
            .map(|d| d.active_percent)
            .fold(0.0f32, f32::max);
        let disk_total_bps: u64 = disks.iter().map(|d| d.read_bytes_per_sec + d.write_bytes_per_sec).sum();

        // 5. GPU live stats from IOAccelerator + Metal static device.
        let gpu_live = read_gpu_live();
        if gpu_live.measured {
            self.last_valid_gpu_util = gpu_live.utilization;
        }
        let gpu_util = if gpu_live.measured {
            gpu_live.utilization
        } else {
            self.last_valid_gpu_util
        };
        let gpus = if self.gpu_static.name.is_empty() {
            Vec::new()
        } else {
            vec![GpuAdapterSample {
                luid: 1,
                name: self.gpu_static.name.clone(),
                vendor_id: self.gpu_static.vendor_id,
                pci_bus: None,
                pci_device: None,
                pci_function: None,
                utilization_percent: gpu_util,
                vram_used_bytes: gpu_live.vram_used,
                vram_total_bytes: self.gpu_static.vram_total_bytes,
                shared_vram_used_bytes: gpu_live.vram_used,
                shared_vram_total_bytes: 0,
                engine_3d: gpu_live.engine_3d,
                engine_copy: gpu_live.engine_copy,
                engine_video_encode: gpu_live.encode,
                engine_video_decode: gpu_live.decode,
                temp_celsius: crate::macos::thermal::silicon_temperature_celsius()
                    .map(|t| t.round().clamp(0.0, 150.0) as u32),
                power_watts: crate::macos::plus_power_watts::current_cpu_gpu_power_watts(),
                core_clock_mhz: None,
                memory_clock_mhz: None,
                power_limit_watts: None,
                max_temp_celsius: None,
                max_core_clock_mhz: None,
                driver_version: ffi::sysctl_string("kern.osproductversion"),
                driver_date: None,
                directx_version: Some("Metal".to_owned()),
                engine_count: 3,
            }]
        };

        // 6. Processes.
        self.check_stop()?;
        let app_info = collect_running_apps();
        
        let mut pids: Vec<i32> = unsafe {
            let needed = libc::proc_listpids(1, 0, std::ptr::null_mut(), 0).max(0) as usize;
            let mut buf = vec![0i32; needed / 4 + 256];
            let n = libc::proc_listpids(
                1,
                0,
                buf.as_mut_ptr().cast(),
                (buf.len() * 4) as i32,
            );
            if n > 0 {
                buf.truncate((n as usize / 4).min(buf.len()));
                buf
            } else {
                Vec::new()
            }
        };
        pids.sort_unstable();
        pids.dedup();

        let mut processes = Vec::with_capacity(pids.len());
        let mut next_prev_proc = HashMap::with_capacity(pids.len());
        let mut pid_rates_pending = Vec::new();
        let (mut thread_count, mut handle_count) = (0u32, 0u32);
        let cores_i18n = crate::i18n::strings().core;
        let mut cmd_budget = meta_batch_limit.unwrap_or(64);
        let net_snapshot = self
            .nettop
            .as_ref()
            .map(|n| {
                let sh = n.shared.lock().unwrap_or_else(|e| e.into_inner());
                (sh.primed, sh.rates.clone())
            })
            .unwrap_or((false, HashMap::new()));
        let process_net_pending = !net_snapshot.0;

        for pid_i in pids {
            if pid_i <= 0 {
                continue;
            }
            let pid = pid_i as u32;
            self.check_stop()?;
            let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
            let got_bsd = unsafe {
                libc::proc_pidinfo(
                    pid_i,
                    libc::PROC_PIDTBSDINFO,
                    0,
                    (&mut bsd as *mut libc::proc_bsdinfo).cast(),
                    std::mem::size_of::<libc::proc_bsdinfo>() as i32,
                )
            };
            if got_bsd as usize != std::mem::size_of::<libc::proc_bsdinfo>() {
                continue;
            }
            let create_time = (((bsd.pbi_start_tvsec + 11_644_473_600) * 10_000_000)
                + bsd.pbi_start_tvusec * 10) as i64;

            let mut ti: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
            let got_ti = unsafe {
                libc::proc_pidinfo(
                    pid_i,
                    libc::PROC_PIDTASKINFO,
                    0,
                    (&mut ti as *mut libc::proc_taskinfo).cast(),
                    std::mem::size_of::<libc::proc_taskinfo>() as i32,
                )
            };
            let has_ti = got_ti as usize == std::mem::size_of::<libc::proc_taskinfo>();
            let ru = read_rusage_v4(pid);
            let user_ns = ru.map(|r| r.ri_user_time).unwrap_or(if has_ti { ti.pti_total_user } else { 0 });
            let sys_ns = ru.map(|r| r.ri_system_time).unwrap_or(if has_ti { ti.pti_total_system } else { 0 });
            let read_total = ru.map(|r| r.ri_diskio_bytesread).unwrap_or(0);
            let write_total = ru.map(|r| r.ri_diskio_byteswritten).unwrap_or(0);
            let pageins = ru.map(|r| r.ri_pageins).unwrap_or(if has_ti { ti.pti_pageins.max(0) as u64 } else { 0 });

            let mut cpu_pct = 0.0f32;
            let mut k_pct = 0.0f32;
            let mut u_pct = 0.0f32;
            let mut disk_bps = 0u64;
            let mut hard_fault_delta = 0u32;
            let mut instance_baseline = false;
            if has_baseline {
                if let Some(prev) = self.prev_proc.get(&pid).filter(|p| p.create_time == create_time) {
                    instance_baseline = true;
                    let denom = (dt * 1_000_000_000.0 * self.logical_cpus as f64).max(1.0);
                    k_pct = (sys_ns.saturating_sub(prev.sys_ns) as f64 / denom * 100.0).clamp(0.0, 100.0) as f32;
                    u_pct = (user_ns.saturating_sub(prev.user_ns) as f64 / denom * 100.0).clamp(0.0, 100.0) as f32;
                    cpu_pct = (k_pct + u_pct).min(100.0);
                    let d_io = read_total
                        .saturating_sub(prev.read_bytes)
                        .saturating_add(write_total.saturating_sub(prev.write_bytes));
                    disk_bps = (d_io as f64 / dt.max(0.05)).min(u64::MAX as f64) as u64;
                    hard_fault_delta = pageins.saturating_sub(prev.pageins).min(u32::MAX as u64) as u32;
                }
            }
            if !instance_baseline {
                pid_rates_pending.push(ProcessKey::new(pid, create_time));
            }
            next_prev_proc.insert(
                pid,
                ProcPrev {
                    create_time,
                    user_ns,
                    sys_ns,
                    read_bytes: read_total,
                    write_bytes: write_total,
                    pageins,
                },
            );

            let exe_path = unsafe {
                let mut b = [0u8; 4096];
                let n = libc::proc_pidpath(pid_i, b.as_mut_ptr().cast(), b.len() as u32);
                if n > 0 {
                    CStr::from_ptr(b.as_ptr().cast()).to_string_lossy().into_owned()
                } else {
                    String::new()
                }
            };
            let bsd_name = unsafe {
                CStr::from_ptr(bsd.pbi_name.as_ptr()).to_string_lossy().into_owned()
            };
            let name_init = if exe_path.is_empty() {
                bsd_name.clone()
            } else {
                std::path::Path::new(&exe_path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| bsd_name_from_comm(&bsd))
            };
            let name = if name_init.is_empty() { format!("PID {pid}") } else { name_init };

            let app = app_info.get(&pid);
            let has_visible_window = app.is_some_and(|a| a.is_gui && !a.is_hidden);
            let window_title = app
                .filter(|a| !a.localized_name.is_empty())
                .map(|a| a.localized_name.clone())
                .unwrap_or_default();
            let category = crate::classify_process_category(
                pid,
                &name,
                &exe_path,
                has_visible_window,
            );
            let group = match category {
                ProcessCategory::App => ProcessGroup::App,
                ProcessCategory::Background => ProcessGroup::Background,
                ProcessCategory::Windows => ProcessGroup::System,
            };

            // Command line: cached per process instance so steady-state ticks do not re-read sysctl.
            let is_helper = {
                let low = name.to_ascii_lowercase();
                low.contains("helper")
                    || low.contains("chrome")
                    || low.contains("chromium")
                    || low.contains("electron")
                    || low.contains("webview")
                    || low.contains("renderer")
            };
            let want_cmd = (self.extra_cols_mask & EXTRA_COL_COMMAND_LINE) != 0 || is_helper;
            let cached_cmd = self
                .cmd_cache
                .get(&pid)
                .filter(|(ct, _)| *ct == create_time)
                .map(|(_, s)| Arc::clone(s));
            let command_line: Arc<str> = if let Some(c) = cached_cmd {
                c
            } else if want_cmd && cmd_budget > 0 {
                cmd_budget -= 1;
                if let Some((argv, _)) = crate::peb::read_process_argv_env(pid) {
                    if !argv.is_empty() {
                        let s: Arc<str> = Arc::from(argv.join(" "));
                        self.cmd_cache.insert(pid, (create_time, Arc::clone(&s)));
                        s
                    } else {
                        Arc::from("")
                    }
                } else {
                    Arc::from("")
                }
            } else {
                Arc::from("")
            };

            let description = if !exe_path.is_empty() {
                if let Some(c) = self.desc_cache.get(&exe_path) {
                    Arc::clone(c)
                } else {
                    let d = crate::macos::ffi::bundle_info_value(
                        &exe_path,
                        &["CFBundleDisplayName", "CFBundleName"],
                    )
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| name.clone());
                    let arc: Arc<str> = Arc::from(d);
                    self.desc_cache.insert(exe_path.clone(), Arc::clone(&arc));
                    arc
                }
            } else {
                Arc::from(name.as_str())
            };
            let file_version: Arc<str> = if !exe_path.is_empty() {
                if let Some(c) = self.ver_cache.get(&exe_path) {
                    Arc::clone(c)
                } else {
                    let v = crate::macos::ffi::bundle_info_value(
                        &exe_path,
                        &["CFBundleShortVersionString", "CFBundleVersion"],
                    )
                    .unwrap_or_default();
                    let arc: Arc<str> = Arc::from(v);
                    self.ver_cache.insert(exe_path.clone(), Arc::clone(&arc));
                    arc
                }
            } else {
                Arc::from("")
            };

            let uid = bsd.pbi_uid;
            let user = self
                .uid_names
                .entry(uid)
                .or_insert_with(|| Arc::from(ffi::current_username(uid)))
                .clone();
            let integrity = if pid == 1 || bsd_name == "kernel_task" || (bsd.pbi_uid == 0 && exe_path.starts_with("/System/")) {
                cores_i18n.integrity_system.to_owned()
            } else if bsd.pbi_uid == 0 {
                cores_i18n.integrity_high.to_owned()
            } else {
                cores_i18n.integrity_medium.to_owned()
            };

            let threads = if has_ti { ti.pti_threadnum.max(0) as u32 } else { 0 };
            let handles = bsd.pbi_nfiles;
            thread_count = thread_count.saturating_add(threads);
            handle_count = handle_count.saturating_add(handles);
            let phys_footprint = ru.map(|r| r.ri_phys_footprint).filter(|v| *v > 0).unwrap_or_else(|| if has_ti { ti.pti_resident_size } else { 0 });
            let working_set = if has_ti && ti.pti_resident_size > 0 { ti.pti_resident_size } else { phys_footprint };
            let net_bps = net_snapshot
                .1
                .get(&pid)
                .map(|(rx, tx)| rx.saturating_add(*tx))
                .unwrap_or(0);
            let semantic_tag = crate::semantic::classify_semantic_tag(
                &name,
                if command_line.is_empty() { None } else { Some(command_line.as_ref()) },
                None,
            );
            let subprocess_role = if command_line.is_empty() {
                None
            } else {
                crate::process::classify_subprocess_role_kind(command_line.as_ref())
            };
            let arch = process_arch(pid);
            let is_efficiency = crate::process::query_efficiency_mode(pid) || bsd.pbi_nice >= 10;

            let mut sample = base_sample(pid, name);
            sample.ppid = bsd.pbi_ppid;
            sample.group = group;
            sample.cpu_percent = cpu_pct;
            sample.private_working_set = phys_footprint;
            sample.working_set_size = working_set;
            sample.disk_bytes_per_sec = disk_bps;
            sample.net_bps = net_bps;
            sample.threads = threads;
            sample.handles = handles;
            sample.priority_base = bsd.pbi_nice;
            sample.is_suspended = bsd.pbi_status == 4; // SSTOP
            sample.session_id = bsd.pbi_uid;
            sample.commit_bytes = phys_footprint;
            sample.kernel_percent = k_pct;
            sample.user_percent = u_pct;
            sample.read_total_bytes = read_total;
            sample.write_total_bytes = write_total;
            sample.create_time = create_time;
            sample.exe_path = Arc::from(exe_path.as_str());
            sample.file_description = description;
            sample.window_title = window_title;
            sample.subprocess_role = subprocess_role;
            sample.semantic_tag = semantic_tag;
            sample.user = user;
            sample.arch = arch;
            sample.integrity = integrity;
            sample.is_efficiency_mode = is_efficiency;
            sample.has_visible_window = has_visible_window;
            sample.category = category;
            sample.context_switches = if has_ti { ti.pti_csw.max(0) as u64 } else { 0 };
            sample.hard_faults = hard_fault_delta;
            sample.command_line = command_line;
            sample.file_version = file_version;
            processes.push(sample);
        }

        self.prev_proc = next_prev_proc;
        let live_keys: HashSet<(u32, i64)> = processes.iter().map(|p| (p.pid, p.create_time)).collect();
        self.cmd_cache.retain(|pid, (ct, _)| live_keys.contains(&(*pid, *ct)));
        let live_paths: HashSet<String> = processes.iter().map(|p| p.exe_path.to_string()).collect();
        self.desc_cache.retain(|k, _| live_paths.contains(k));
        self.ver_cache.retain(|k, _| live_paths.contains(k));

        // WebView2 host attribution (pure grouping logic from webview.rs).
        {
            let cmd_cache = &self.cmd_cache;
            crate::webview::resolve_webview_hosts_with_cmdlines(
                &mut processes,
                |pid, _create_time| cmd_cache.get(&pid).map(|(_, s)| s.as_ref()),
            );
        }

        self.last_sample = Some(sample_now);
        let self_private = processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .map(|p| p.private_working_set)
            .unwrap_or(0);

        let (ports, port_status) = if include_ports {
            let mut buf = Vec::new();
            (crate::ports::collect(&mut buf, &processes).unwrap_or_default(), SampleStatus::Ready)
        } else {
            (Vec::new(), SampleStatus::NotRequested)
        };

        let disk_active_available = disks.iter().any(|d| d.active_available);
        let disk_throughput_available = !disks.is_empty() && disks.iter().all(|d| d.throughput_available);
        let timestamp_ms = monotonic_ms();

        let summary = SystemSummary {
            network_status,
            net_pending_luids,
            cpu_pending: !any_cpu_delta,
            cpu_source: if any_cpu_delta { CpuSource::NtFallback } else { CpuSource::Pending },
            gpu_pending: !gpu_live.measured,
            port_status,
            pid_rates_pending,
            total_cpu_percent: total_cpu_pct,
            cpu_time_percent: if any_cpu_delta { Some(total_cpu_pct) } else { None },
            memory_used_bytes: overview.phys_used_bytes,
            memory_total_bytes: overview.phys_total_bytes,
            memory_committed_bytes: overview.commit_total_bytes,
            memory_commit_limit_bytes: overview.commit_limit_bytes,
            memory_compressed_bytes: overview.compressed_bytes,
            memory_compression_status: overview
                .compressed_bytes
                .map(crate::MemoryCompressionStatus::Measured)
                .unwrap_or(crate::MemoryCompressionStatus::Unavailable),
            disk_active_available,
            disk_throughput_available,
            disk_active_percent,
            disk_max_active_percent,
            disk_total_bytes_per_sec: disk_total_bps,
            disks,
            disk_catalog: self.disk_catalog.clone(),
            net_rx_bytes_per_sec: net_rx,
            net_tx_bytes_per_sec: net_tx,
            cpu_name: self.cpu_name.clone(),
            cpu_mhz: self.cpu_mhz,
            cpu_mhz_is_live: self.cpu_mhz_is_live,
            net_adapter_name: net_label,
            net_adapters,
            active_net_adapter_luid: self.selected_net_adapter,
            net_link_speed_bps: net_link,
            process_net_access_denied: false,
            process_net_pending,
            process_count: processes.len() as u32,
            thread_count,
            handle_count,
            logical_cpus: self.logical_cpus,
            per_core_cpu,
            gpu_name: self.gpu_static.name.clone(),
            gpu_vram_total_bytes: self.gpu_static.vram_total_bytes,
            gpu_vram_used_bytes: gpu_live.vram_used,
            gpu_shared_vram_used_bytes: gpu_live.vram_used,
            gpu_utilization_percent: gpu_util,
            gpus,
            gpu_process_engines: Vec::new(),
            npus: Vec::new(),
            self_private_bytes: self_private,
            uptime_secs: timestamp_ms / 1000,
            telemetry_pending: fast_initial,
        };

        Ok(SystemSnapshot {
            timestamp_ms,
            summary,
            processes,
            ports,
        })
    }
}

fn bsd_name_from_comm(bsd: &libc::proc_bsdinfo) -> String {
    unsafe { CStr::from_ptr(bsd.pbi_comm.as_ptr()).to_string_lossy().into_owned() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn nettop_session_primes_and_reports_real_per_process_rates() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};

        let session = super::NettopSession::start().expect("nettop PTY session starts");

        // Drive real loopback TCP traffic for ~3.5s so nettop observes this process.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let stop_traffic = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = std::sync::Arc::clone(&stop_traffic);
        let srv = std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = [0u8; 65536];
                while !stop_srv.load(std::sync::atomic::Ordering::Relaxed) {
                    match sock.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            }
        });
        let client = std::thread::spawn(move || {
            if let Ok(mut sock) = TcpStream::connect(addr) {
                let chunk = vec![7u8; 65536];
                for _ in 0..400 {
                    if sock.write_all(&chunk).is_err() { break; }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        });

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut saw_primed = false;
        let mut saw_rates = false;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if let Ok(sh) = session.shared.lock() {
                if sh.primed {
                    saw_primed = true;
                }
                if sh.primed && !sh.rates.is_empty() {
                    saw_rates = true;
                    break;
                }
            }
        }
        stop_traffic.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = client.join();
        drop(session);
        let _ = srv.join();
        assert!(saw_primed, "nettop CSV sampler must reach primed state");
        assert!(saw_rates, "nettop sampler must report non-empty per-PID rate table");
    }
    #[test]
    fn macos_collector_produces_real_system_and_process_samples() {
        let mut c = super::SystemCollector::new_fast().expect("new_fast");
        c.init_telemetry();
        let first = c.collect_fast_initial().expect("fast initial");
        assert!(first.summary.memory_total_bytes > 1 << 30, "memory total should be non-zero");
        assert!(!first.processes.is_empty(), "process list must not be empty");
        assert!(first.processes.iter().any(|p| p.pid == std::process::id()), "self PID must be listed");

        std::thread::sleep(std::time::Duration::from_millis(650));
        let snap = c.collect().expect("second collect");
        assert!(!snap.summary.telemetry_pending);
        assert!(!snap.summary.cpu_pending, "CPU rate baseline should be established");
        assert!(snap.summary.cpu_time_percent.is_some());
        assert!(snap.summary.network_status == crate::SampleStatus::Ready);
        assert!(snap.summary.per_core_cpu.len() == snap.summary.logical_cpus as usize);
        let self_p = snap.processes.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(self_p.private_working_set > 0, "process footprint should be non-zero");
        assert!(self_p.threads >= 1, "self thread count must be positive");
        assert!(snap.summary.uptime_secs > 0);
        eprintln!(
            "LIVE SUMMARY: cpu={:.1}% mem={}/{}B procs={} net_status={:?} rx={}B/s gpu={:?} name={:?} ports={}",
            snap.summary.total_cpu_percent,
            snap.summary.memory_used_bytes,
            snap.summary.memory_total_bytes,
            snap.summary.process_count,
            snap.summary.network_status,
            snap.summary.net_rx_bytes_per_sec,
            snap.summary.widget_gpu_rate(),
            snap.summary.gpu_name,
            snap.ports.len(),
        );
    }
}
