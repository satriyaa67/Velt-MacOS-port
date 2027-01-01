//! Window geometry and topmost helpers using macOS Accessibility (AX) and CoreGraphics.

use crate::CoreError;
use std::ffi::c_void;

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
        let attr = cfstr("AXWindows");
        let status = AXUIElementCopyAttributeValue(app, attr, &mut val);
        if !attr.is_null() {
            CFRelease(attr);
        }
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
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(list, i) as *const c_void;
            if dict.is_null() {
                continue;
            }
            let mut owner_pid: i32 = 0;
            if kCGWindowOwnerPID.is_null()
                || !CFNumberGetValue(
                    CFDictionaryGetValue(dict, kCGWindowOwnerPID),
                    K_CF_NUMBER_INT_TYPE,
                    (&mut owner_pid as *mut i32).cast(),
                )
                || owner_pid != pid as i32
            {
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
                    CFRange {
                        location: 0,
                        length: len as isize,
                    },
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

pub fn is_window_topmost(_pid: u32) -> bool {
    // Public AX/CG APIs do not expose NSWindow.level of other applications' windows,
    // so report honestly false rather than a fabricated preference flag.
    false
}

pub fn toggle_window_topmost(pid: u32) -> Result<bool, CoreError> {
    // Cross-application NSWindow level cannot be changed via public AX API. Do not claim
    // success via an in-memory PID set (which made UI show "always on top" when it was not).
    if pid == 0 || find_main_window_for_pid(pid).is_none() {
        return Err(CoreError::NotFound);
    }
    if let Some(w) = ax_window_for_pid(pid) {
        unsafe {
            let action = cfstr("AXRaise");
            AXUIElementPerformAction(w, action);
            if !action.is_null() {
                CFRelease(action);
            }
            CFRelease(w);
        }
    }
    // Own application window levels are managed via velt-win32 set_window_topmost; here
    // cross-process pinning is unsupported without a privileged helper/Accessibility override.
    Err(CoreError::AccessDenied)
}

pub fn center_process_window(pid: u32) -> Result<(), CoreError> {
    let wins = cg_windows_for_pid(pid);
    let size = wins.first().map(|w| w.2.size).unwrap_or(CGSize {
        width: 800.0,
        height: 600.0,
    });
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayBounds(display: u32) -> CGRect;
    }
    // CGDisplayBounds is in points, matching CGWindow bounds and AXPosition (unlike pixels).
    let screen = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    let screen_w = if screen.size.width > 0.0 {
        screen.size.width
    } else {
        1920.0
    };
    let screen_h = if screen.size.height > 0.0 {
        screen.size.height
    } else {
        1080.0
    };
    let pos = CGPoint {
        x: screen.origin.x + ((screen_w - size.width) * 0.5).max(0.0),
        y: screen.origin.y + ((screen_h - size.height) * 0.5).max(0.0),
    };
    if let Some(w) = ax_window_for_pid(pid) {
        unsafe {
            let val = AXValueCreate(AX_VALUE_CGPOINT_TYPE, (&raw const pos).cast());
            let attr = cfstr("AXPosition");
            let st = AXUIElementSetAttributeValue(w, attr, val);
            if !attr.is_null() {
                CFRelease(attr);
            }
            if !val.is_null() {
                CFRelease(val);
            }
            let raise = cfstr("AXRaise");
            AXUIElementPerformAction(w, raise);
            if !raise.is_null() {
                CFRelease(raise);
            }
            CFRelease(w);
            if st == 0 {
                return Ok(());
            }
            if st == -25211 {
                // kAXErrorAPIDisabled (-25211): Accessibility permission not granted.
                return Err(CoreError::AccessDenied);
            }
            return Err(CoreError::Win32((-st).unsigned_abs() as u32));
        }
    }
    Err(CoreError::NotFound)
}
