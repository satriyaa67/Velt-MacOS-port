//! Window geometry and topmost helpers using macOS Accessibility (AX) and CoreGraphics.

use crate::CoreError;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, OnceLock};

#[link(name = "ApplicationServices", kind = "framework")]
#[link(name = "Carbon", kind = "framework")]
#[link(name = "CoreGraphics", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *mut *const c_void,
    ) -> i32;
    fn AXUIElementSetAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *const c_void,
    ) -> i32;
    fn AXUIElementPerformAction(element: *const c_void, action: *const c_void) -> i32;
    // In modern macOS SDKs these four AX constants are `CFSTR(...)` macros rather than
    // exported link-time symbols; use identical CFStrings cached for process lifetime.

    fn AXValueCreate(value_type: u32, value_ptr: *const c_void) -> *const c_void;
    fn AXValueGetValue(value: *const c_void, value_type: u32, value_ptr: *mut c_void) -> bool;

    fn CFRelease(cf: *const c_void);
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, idx: isize) -> *const c_void;
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        numBytes: isize,
        encoding: u32,
        isExternalRepresentation: bool,
    ) -> *const c_void;
    fn CFStringGetLength(s: *const c_void) -> isize;
    fn CFStringGetCharacters(s: *const c_void, range: CFRange, buf: *mut u16);

    fn CGWindowListCopyWindowInfo(option: u32, relativeToWindow: u32) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, theType: u32, valuePtr: *mut c_void) -> bool;

    static kCGWindowOwnerPID: *const c_void;
    static kCGWindowLayer: *const c_void;
    static kCGWindowNumber: *const c_void;
    static kCGWindowName: *const c_void;
    static kCGWindowBounds: *const c_void;
    static kCFAllocatorDefault: *const c_void;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CFRange {
    location: isize,
    length: isize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

unsafe extern "C" {
    fn CGRectMakeWithDictionaryRepresentation(dict: *const c_void, rect: *mut CGRect) -> bool;
}

const AX_VALUE_CGPOINT_TYPE: u32 = 1;
const AX_VALUE_CGSIZE_TYPE: u32 = 2;
const K_CF_NUMBER_INT_TYPE: u32 = 3;
const K_CF_NUMBER_LONG_LONG_TYPE: u32 = 10;

fn cfstr(s: &str) -> *const c_void {
    unsafe {
        CFStringCreateWithBytes(
            kCFAllocatorDefault,
            s.as_ptr(),
            s.len() as isize,
            0x0800_0100,
            false,
        )
    }
}

fn ax_window_for_pid(pid: u32) -> Option<*mut c_void> {
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    unsafe {
        let app = AXUIElementCreateApplication(pid as i32);
        if app.is_null() {
            return None;
        }
        let mut val: *const c_void = std::ptr::null();
        let status = AXUIElementCopyAttributeValue(app, cfstr("AXWindows"), &mut val);
        CFRelease(app);
        if status != 0 || val.is_null() {
            return None;
        }
        let count = CFArrayGetCount(val);
        if count <= 0 {
            CFRelease(val);
            return None;
        }
        let win = CFArrayGetValueAtIndex(val, 0);
        if win.is_null() {
            CFRelease(val);
            return None;
        }
        let kept = win as *mut c_void;
        CFRetain_from_cfr(val, kept);
        CFRelease(val);
        Some(kept)
    }
}

unsafe extern "C" {
    fn CFRetain(cf: *const c_void) -> *const c_void;
}
unsafe fn CFRetain_from_cfr(_owner: *const c_void, item: *mut c_void) -> *const c_void {
    unsafe { CFRetain(item) }
}

fn cg_windows_for_pid(pid: u32) -> Vec<(u32, Option<String>, CGRect)> {
    let mut out = Vec::new();
    unsafe {
        // kCGWindowListOptionOnScreenOnly = 1
        let list = CGWindowListCopyWindowInfo(1, 0);
        if list.is_null() {
            return out;
        }
        let count = CFArrayGetCount(list);
        let pid_key = cfstr("PID_PLACEHOLDER");
        CFRelease(pid_key);
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(list, i) as *const c_void;
            if dict.is_null() {
                continue;
            }
            let mut owner_pid: i32 = 0;
            if kCGWindowOwnerPID.is_null() || !CFNumberGetValue(
                CFDictionaryGetValue(dict, kCGWindowOwnerPID),
                K_CF_NUMBER_INT_TYPE,
                (&mut owner_pid as *mut i32).cast(),
            ) || owner_pid != pid as i32 {
                continue;
            }
            let mut layer: i32 = 1;
            let _ = CFNumberGetValue(
                CFDictionaryGetValue(dict, kCGWindowLayer),
                K_CF_NUMBER_INT_TYPE,
                (&mut layer as *mut i32).cast(),
            );
            if layer != 0 {
                continue;
            }
            let mut win_num: i64 = 0;
            let _ = CFNumberGetValue(
                CFDictionaryGetValue(dict, kCGWindowNumber),
                K_CF_NUMBER_LONG_LONG_TYPE,
                (&mut win_num as *mut i64).cast(),
            );
            let mut rect = CGRect::default();
            let bounds_dict = CFDictionaryGetValue(dict, kCGWindowBounds);
            if bounds_dict.is_null()
                || !CGRectMakeWithDictionaryRepresentation(bounds_dict, &mut rect)
            {
                continue;
            }
            let name_ref = CFDictionaryGetValue(dict, kCGWindowName);
            let name = if name_ref.is_null() {
                None
            } else {
                let len = CFStringGetLength(name_ref).max(0) as usize;
                let mut units = vec![0u16; len];
                CFStringGetCharacters(
                    name_ref,
                    CFRange { location: 0, length: len as isize },
                    units.as_mut_ptr(),
                );
                Some(String::from_utf16_lossy(&units))
            };
            out.push((win_num as u32, name, rect));
        }
        CFRelease(list);
    }
    out
}

pub fn find_main_window_for_pid(pid: u32) -> Option<isize> {
    // Return a CGWindowID (non-zero) as stable token; callers that need moving use center_process_window(pid).
    let wins = cg_windows_for_pid(pid);
    wins.first().map(|w| w.0 as isize)
}

static TOPMOST: OnceLock<Mutex<std::collections::HashSet<u32>>> = OnceLock::new();

pub fn is_window_topmost(pid: u32) -> bool {
    TOPMOST
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
        .lock()
        .map(|s| s.contains(&pid))
        .unwrap_or(false)
}

pub fn toggle_window_topmost(pid: u32) -> Result<bool, CoreError> {
    // Cross-application NSWindow level cannot be changed via public AX API; own app windows are
    // controlled through velt-win32's set_window_topmost. Keep window raise + per-PID preference.
    let s = TOPMOST.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    let mut guard = s.lock().unwrap_or_else(|e| e.into_inner());
    let now_on = if guard.contains(&pid) {
        guard.remove(&pid);
        false
    } else {
        guard.insert(pid);
        true
    };
    drop(guard);
    if let Some(w) = ax_window_for_pid(pid) {
        unsafe {
            AXUIElementPerformAction(w, cfstr("AXRaise"));
            CFRelease(w);
        }
        Ok(now_on)
    } else {
        Err(CoreError::AccessDenied)
    }
}

pub fn center_process_window(pid: u32) -> Result<(), CoreError> {
    let wins = cg_windows_for_pid(pid);
    let size = wins
        .first()
        .map(|w| w.2.size)
        .unwrap_or(CGSize { width: 800.0, height: 600.0 });
    let mut screen_w = 1920.0;
    let mut screen_h = 1080.0;
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayPixelsWide(display: u32) -> usize;
        fn CGDisplayPixelsHigh(display: u32) -> usize;
    }
    unsafe {
        let d = CGMainDisplayID();
        screen_w = CGDisplayPixelsWide(d) as f64;
        screen_h = CGDisplayPixelsHigh(d) as f64;
    }
    let pos = CGPoint {
        x: ((screen_w - size.width) * 0.5).max(0.0),
        y: ((screen_h - size.height) * 0.5).max(0.0),
    };
    if let Some(w) = ax_window_for_pid(pid) {
        unsafe {
            let val = AXValueCreate(AX_VALUE_CGPOINT_TYPE, (&raw const pos).cast());
            let st = AXUIElementSetAttributeValue(w, cfstr("AXPosition"), val);
            if !val.is_null() {
                CFRelease(val);
            }
            AXUIElementPerformAction(w, cfstr("AXRaise"));
            CFRelease(w);
            if st == 0 {
                return Ok(());
            }
            if st == -25204 {
                // kAXErrorAPIDisabled (-25211) or error cannot complete; map APIDisabled -> AccessDenied
                return Err(CoreError::AccessDenied);
            }
            return Err(CoreError::Win32((-st).unsigned_abs() as u32));
        }
    }
    Err(CoreError::NotFound)
}
