//! Minimal Objective-C / AppKit / CoreFoundation runtime bridge for Velt's native macOS shell.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code, improper_ctypes)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};

pub type id = *mut c_void;
pub type SEL = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NSRange {
    pub location: usize,
    pub length: usize,
}

pub const NS_WINDOW_BORDERLESS: usize = 0;
pub const NS_WINDOW_TITLED: usize = 1 << 0;
pub const NS_WINDOW_CLOSABLE: usize = 1 << 1;
pub const NS_WINDOW_MINIATURIZABLE: usize = 1 << 2;
pub const NS_WINDOW_RESIZABLE: usize = 1 << 3;
pub const NS_BACKING_BUFFERED: usize = 2;

pub const NS_FLOATING_WINDOW_LEVEL: isize = 3;
pub const NS_STATUS_WINDOW_LEVEL: isize = 25;
pub const NS_POPUP_MENU_WINDOW_LEVEL: isize = 101;
pub const NS_MAIN_MENU_WINDOW_LEVEL: isize = 24;

pub const NS_COLLECTION_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
pub const NS_COLLECTION_FULLSCREEN_AUXILIARY: usize = 1 << 8;

pub const NS_MODAL_RESPONSE_OK: isize = 1;

pub const NS_MOD_SHIFT: usize = 1 << 17;
pub const NS_MOD_CONTROL: usize = 1 << 18;
pub const NS_MOD_OPTION: usize = 1 << 19;
pub const NS_MOD_COMMAND: usize = 1 << 20;

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> id;
    pub fn objc_allocateClassPair(superclass: id, name: *const c_char, extraBytes: usize) -> id;
    pub fn objc_registerClassPair(cls: id);
    pub fn class_addMethod(cls: id, name: SEL, imp: *const c_void, types: *const c_char) -> bool;
    pub fn sel_registerName(name: *const c_char) -> SEL;
    pub fn object_getClass(obj: id) -> id;
    pub fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    pub fn objc_msgSend_stret();
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFAllocatorDefault: *const c_void;
    pub fn CFRelease(cf: *const c_void);
    pub fn CFRetain(cf: *const c_void) -> *const c_void;
    pub fn CFStringCreateWithCString(
        alloc: *const c_void,
        s: *const c_char,
        encoding: u32,
    ) -> *const c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGMainDisplayID() -> u32;
    pub fn CGDisplayPixelsWide(d: u32) -> usize;
    pub fn CGDisplayPixelsHigh(d: u32) -> usize;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    pub static NSWindowDidResizeNotification: *const c_void;
    pub static NSWindowWillCloseNotification: *const c_void;
    pub static NSPasteboardTypeString: *mut c_void;
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {}

#[link(name = "System")]
unsafe extern "C" {
    pub static _dispatch_main_q: u8;
    pub fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

extern "C" fn dispatch_closure_trampoline(ctx: *mut c_void) {
    // SAFETY: context was created by Box::into_raw of Box<Box<dyn FnOnce()>>.
    unsafe {
        let outer = Box::from_raw(ctx as *mut Box<dyn FnOnce()>);
        outer();
    }
}

/// Runs `f` on the macOS main dispatch queue (thread-safe from worker threads).
pub fn dispatch_main<F: FnOnce() + 'static>(f: F) {
    let boxed: Box<Box<dyn FnOnce()>> = Box::new(Box::new(f));
    let ptr = Box::into_raw(boxed) as *mut c_void;
    unsafe {
        dispatch_async_f(
            (&raw const _dispatch_main_q).cast(),
            ptr,
            dispatch_closure_trampoline,
        );
    }
}

pub fn cls(name: &str) -> id {
    let c = CString::new(name).unwrap();
    unsafe { objc_getClass(c.as_ptr()) }
}

pub fn sel(name: &str) -> SEL {
    let c = CString::new(name).unwrap();
    unsafe { sel_registerName(c.as_ptr()) }
}

pub unsafe fn send_id0(obj: id, name: &str) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_isize0(obj: id, name: &str) -> isize {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> isize = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_usize0(obj: id, name: &str) -> usize {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> usize = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_u16_0(obj: id, name: &str) -> u16 {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> u16 = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_f64_0(obj: id, name: &str) -> f64 {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> f64 = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_bool0(obj: id, name: &str) -> bool {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> bool = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_void0(obj: id, name: &str) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name));
    }
}

pub unsafe fn send_void1_id(obj: id, name: &str, a: id) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), a);
    }
}

pub unsafe fn send_id1_id(obj: id, name: &str, a: id) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), a)
    }
}

pub unsafe fn send_bool1_id(obj: id, name: &str, a: id) -> bool {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) -> bool = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), a)
    }
}

pub unsafe fn send_bool1_bool(obj: id, name: &str, a: bool) -> bool {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, bool) -> bool = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), a)
    }
}

pub unsafe fn send_void_bool(obj: id, name: &str, v: bool) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, bool) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), v);
    }
}

pub unsafe fn send_void_f64(obj: id, name: &str, v: f64) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, f64) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), v);
    }
}

pub unsafe fn send_void_isize(obj: id, name: &str, v: isize) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, isize) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), v);
    }
}

pub unsafe fn send_void_usize(obj: id, name: &str, v: usize) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, usize) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), v);
    }
}

pub unsafe fn send_rect0(obj: id, name: &str) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let f: unsafe extern "C" fn(*mut CGRect, id, SEL) =
            std::mem::transmute(objc_msgSend_stret as *const ());
        let mut out = CGRect::default();
        f(&mut out, obj, sel(name));
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> CGRect = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_point0(obj: id, name: &str) -> CGPoint {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> CGPoint = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name))
    }
}

pub unsafe fn send_void_rect(obj: id, name: &str, r: CGRect) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), r);
    }
}

pub unsafe fn send_rect_arg_rect_ret(obj: id, name: &str, r: CGRect) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let f: unsafe extern "C" fn(*mut CGRect, id, SEL, CGRect) =
            std::mem::transmute(objc_msgSend_stret as *const ());
        let mut out = CGRect::default();
        f(&mut out, obj, sel(name), r);
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect) -> CGRect =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), r)
    }
}

pub unsafe fn send_void_rect_bool(obj: id, name: &str, r: CGRect, display: bool) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), r, display);
    }
}

pub unsafe fn send_void_cgsize(obj: id, name: &str, s: CGSize) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGSize) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), s);
    }
}

pub unsafe fn send_init_window(obj: id, rect: CGRect, style: usize, backing: usize, defer: bool) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect, usize, usize, bool) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            obj,
            sel("initWithContentRect:styleMask:backing:defer:"),
            rect,
            style,
            backing,
            defer,
        )
    }
}

pub unsafe fn send_init_view(obj: id, rect: CGRect) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel("initWithFrame:"), rect)
    }
}

pub unsafe fn send_convert_point(obj: id, pt: CGPoint, from_view: id) -> CGPoint {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGPoint, id) -> CGPoint =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel("convertPoint:fromView:"), pt, from_view)
    }
}

pub unsafe fn send_tracking_init(obj: id, r: CGRect, options: usize, owner: id, user_info: id) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect, usize, id, id) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel("initWithRect:options:owner:userInfo:"), r, options, owner, user_info)
    }
}

pub fn nsstring(s: &str) -> id {
    nsstring_utf8(s)
}

pub fn nsstring_utf8(s: &str) -> id {
    unsafe {
        let c = CString::new(s.replace('\0', " ")).unwrap_or_default();
        let f: unsafe extern "C" fn(id, SEL, *const c_char) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            cls("NSString"),
            sel("stringWithUTF8String:"),
            c.as_ptr(),
        )
    }
}

pub fn string_from_nsstring(s: id) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let p = send_id0(s, "UTF8String") as *const c_char;
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

pub fn nsarray_of_strings(items: &[String]) -> id {
    unsafe {
        let arr = send_id0(cls("NSMutableArray"), "alloc");
        let mut mutable_arr = send_id0(arr, "init");
        for s in items {
            send_void1_id(mutable_arr, "addObject:", nsstring_utf8(s));
        }
        mutable_arr
    }
}

pub fn pool_new() -> id {
    unsafe { send_id0(send_id0(cls("NSAutoreleasePool"), "alloc"), "init") }
}

pub fn pool_drain(p: id) {
    unsafe {
        if !p.is_null() {
            send_void0(p, "drain");
        }
    }
}

pub fn color_clear() -> id {
    unsafe { send_id0(cls("NSColor"), "clearColor") }
}

pub fn ns_app() -> id {
    unsafe { send_id0(cls("NSApplication"), "sharedApplication") }
}

pub fn screen_dpi(win: id) -> u32 {
    unsafe {
        if !win.is_null() {
            let s = send_f64_0(win, "backingScaleFactor");
            if s.is_finite() && s >= 0.5 {
                return (s * 96.0).round() as u32;
            }
        }
        96
    }
}

pub fn scale_factor(win: id) -> f64 {
    let s = unsafe { send_f64_0(win, "backingScaleFactor") };
    if s.is_finite() && s >= 0.5 { s } else { 1.0 }
}

/// Primary screen height in Cocoa points (needed to convert bottom-left Cocoa screen Y to top-left screen Y).
pub fn primary_screen_height() -> f64 {
    unsafe {
        let screens = send_id0(cls("NSScreen"), "screens");
        if screens.is_null() {
            return 1080.0;
        }
        let f: unsafe extern "C" fn(id, SEL, usize) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        let first = f(
            screens,
            sel("objectAtIndex:"),
            0,
        );
        if first.is_null() {
            return 1080.0;
        }
        send_rect0(first, "frame").size.height
    }
}

/// Convert a top-left screen coordinate in DIP points to a Cocoa NSWindow frame origin
/// (bottom-left Cocoa points) given window content size `(w_pt, h_pt)`.
pub fn top_left_dip_to_cocoa_origin(x_dip: f64, y_dip: f64, w_pt: f64, h_pt: f64) -> CGPoint {
    CGPoint {
        x: x_dip,
        y: primary_screen_height() - y_dip - h_pt,
    }
}

/// Screen frame of window converted to top-left DIP points `(x, y, w, h)`.
pub fn window_frame_top_left_dip(win: id) -> (f64, f64, f64, f64) {
    if win.is_null() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    unsafe {
        let r = send_rect0(win, "frame");
        let top_dip = primary_screen_height() - (r.origin.y + r.size.height);
        (r.origin.x, top_dip, r.size.width, r.size.height)
    }
}

pub fn add_method(cls_ptr: id, name: &str, imp: *const c_void, types: &[u8]) -> bool {
    unsafe { class_addMethod(cls_ptr, sel(name), imp, types.as_ptr().cast()) }
}

pub fn register_class(name: &str, methods: Vec<(&str, *const c_void, &[u8])>) -> id {
    unsafe {
        let cname = CString::new(name).unwrap();
        let superclass = cls("NSView");
        let existing = objc_getClass(cname.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let sub = objc_allocateClassPair(superclass, cname.as_ptr(), 0);
        if sub.is_null() {
            return std::ptr::null_mut();
        }
        for (mname, imp, sig) in methods {
            add_method(sub, mname, imp, sig);
        }
        objc_registerClassPair(sub);
        sub
    }
}
