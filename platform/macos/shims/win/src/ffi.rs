//! Raw bindings to native macOS frameworks (CoreFoundation, CoreGraphics, CoreText, AppKit).

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code)]

use std::ffi::{CStr, c_char, c_double, c_int, c_long, c_uint, c_ulong, c_void};
use windows_core::PCWSTR;

pub type id = *mut c_void;
pub type SEL = *const c_void;
pub type CFTypeRef = *const c_void;
pub type CFAllocatorRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFMutableArrayRef = *mut c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFNumberRef = *const c_void;
pub type CFDataRef = *const c_void;
pub type CFAttributedStringRef = *const c_void;
pub type CFMutableAttributedStringRef = *mut c_void;
pub type CFRange = CFRangeSt;
pub type CGContextRef = *mut c_void;
pub type CGImageRef = *mut c_void;
pub type CGColorSpaceRef = *mut c_void;
pub type CGColorRef = *const c_void;
pub type CGPathRef = *const c_void;
pub type CGMutablePathRef = *mut c_void;
pub type CGGradientRef = *mut c_void;
pub type CTFontRef = *const c_void;
pub type CTLineRef = *const c_void;
pub type CTParagraphStyleRef = *const c_void;
pub type CTFramesetterRef = *const c_void;
pub type CTFrameRef = *const c_void;
pub type CTTypesetterRef = *const c_void;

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
#[derive(Clone, Copy, Debug, Default)]
pub struct CGAffineTransform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CFRangeSt {
    pub location: isize,
    pub length: isize,
}

#[repr(C)]
pub struct CTParagraphStyleSetting {
    pub spec: u32,
    pub valueSize: usize,
    pub value: *const c_void,
}

pub const kCGImageAlphaPremultipliedFirst: u32 = 2;
pub const kCGBitmapByteOrder32Little: u32 = 2 << 12;
pub const BITMAP_INFO: u32 = kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little;

pub const kCGPathStroke: c_uint = 0;
pub const kCGPathFill: c_uint = 1;
pub const kCGPathEOFill: c_uint = 3;

pub const kCGGradientDrawsBeforeStartLocation: u32 = 1 << 0;
pub const kCGGradientDrawsAfterEndLocation: u32 = 1 << 1;

pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> id;
    pub fn sel_registerName(name: *const c_char) -> SEL;
    pub fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    pub fn objc_msgSend_stret();
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFAllocatorDefault: CFAllocatorRef;
    pub static kCFTypeDictionaryKeyCallBacks: u8;
    pub static kCFTypeDictionaryValueCallBacks: u8;
    pub static kCFStringTransformMandarinLatin: CFStringRef;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFStringCreateWithCharacters(
        alloc: CFAllocatorRef,
        chars: *const u16,
        numChars: isize,
    ) -> CFStringRef;
    pub fn CFStringCreateWithCString(
        alloc: CFAllocatorRef,
        cStr: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    pub fn CFStringCreateMutableCopy(
        alloc: CFAllocatorRef,
        maxLength: isize,
        theString: CFStringRef,
    ) -> CFMutableStringRef;
    pub fn CFStringGetLength(theString: CFStringRef) -> isize;
    pub fn CFStringGetCharacters(theString: CFStringRef, range: CFRange, buffer: *mut u16);
    pub fn CFStringTransform(
        string: CFMutableStringRef,
        range: *const CFRange,
        transform: CFStringRef,
        reverse: bool,
    ) -> bool;

    pub fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        numValues: isize,
        keyCallBacks: *const c_void,
        valueCallBacks: *const c_void,
    ) -> CFDictionaryRef;
    pub fn CFDictionaryGetValue(theDict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    pub fn CFArrayGetCount(theArray: CFArrayRef) -> isize;
    pub fn CFArrayGetValueAtIndex(theArray: CFArrayRef, idx: isize) -> *const c_void;

    pub fn CFAttributedStringCreate(
        alloc: CFAllocatorRef,
        str: CFStringRef,
        attributes: CFDictionaryRef,
    ) -> CFAttributedStringRef;

    pub fn CFNumberCreate(
        allocator: CFAllocatorRef,
        theType: c_uint,
        valuePtr: *const c_void,
    ) -> CFNumberRef;
}

pub type CFMutableStringRef = *mut c_void;
pub const kCFNumberCGFloatType: c_uint = 6;
pub const kCFNumberIntType: c_uint = 3;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    pub fn CGColorSpaceRelease(space: CGColorSpaceRef);
    pub fn CGColorCreate(space: CGColorSpaceRef, components: *const f64) -> CGColorRef;
    pub fn CGColorRelease(color: CGColorRef);

    pub fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bitsPerComponent: usize,
        bytesPerRow: usize,
        space: CGColorSpaceRef,
        bitmapInfo: u32,
    ) -> CGContextRef;
    pub fn CGBitmapContextCreateImage(context: CGContextRef) -> CGImageRef;
    pub fn CGBitmapContextGetData(context: CGContextRef) -> *mut c_void;

    pub fn CGContextRetain(context: CGContextRef) -> CGContextRef;
    pub fn CGContextRelease(context: CGContextRef);
    pub fn CGContextFlush(context: CGContextRef);
    pub fn CGContextSaveGState(context: CGContextRef);
    pub fn CGContextRestoreGState(context: CGContextRef);
    pub fn CGContextGetCTM(context: CGContextRef) -> CGAffineTransform;
    pub fn CGContextConcatCTM(context: CGContextRef, t: CGAffineTransform);
    pub fn CGContextTranslateCTM(context: CGContextRef, tx: f64, ty: f64);
    pub fn CGContextScaleCTM(context: CGContextRef, sx: f64, sy: f64);
    pub fn CGContextRotateCTM(context: CGContextRef, angle: f64);
    pub fn CGContextSetCTM(context: CGContextRef, t: CGAffineTransform);
    pub fn CGContextSetAlpha(context: CGContextRef, alpha: f64);
    pub fn CGContextSetShouldAntialias(context: CGContextRef, shouldAntialias: bool);
    pub fn CGContextSetShouldSmoothFonts(context: CGContextRef, shouldSmoothFonts: bool);
    pub fn CGContextSetInterpolationQuality(context: CGContextRef, quality: c_uint);

    pub fn CGContextSetRGBFillColor(context: CGContextRef, r: f64, g: f64, b: f64, a: f64);
    pub fn CGContextSetRGBStrokeColor(context: CGContextRef, r: f64, g: f64, b: f64, a: f64);
    pub fn CGContextSetLineWidth(context: CGContextRef, width: f64);
    pub fn CGContextSetLineCap(context: CGContextRef, cap: c_uint);
    pub fn CGContextSetLineJoin(context: CGContextRef, join: c_uint);
    pub fn CGContextSetMiterLimit(context: CGContextRef, limit: f64);
    pub fn CGContextSetLineDash(
        context: CGContextRef,
        phase: f64,
        lengths: *const f64,
        count: usize,
    );

    pub fn CGContextAddRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextAddPath(context: CGContextRef, path: CGPathRef);
    pub fn CGContextClearRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextFillRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextStrokeRectWithWidth(context: CGContextRef, rect: CGRect, width: f64);
    pub fn CGContextClipToRect(context: CGContextRef, rect: CGRect);
    pub fn CGContextClip(context: CGContextRef);
    pub fn CGContextMoveToPoint(context: CGContextRef, x: f64, y: f64);
    pub fn CGContextAddLineToPoint(context: CGContextRef, x: f64, y: f64);
    pub fn CGContextAddCurveToPoint(
        context: CGContextRef,
        cp1x: f64,
        cp1y: f64,
        cp2x: f64,
        cp2y: f64,
        x: f64,
        y: f64,
    );
    pub fn CGContextAddEllipseInRect(context: CGContextRef, ellipse: CGRect);
    pub fn CGContextAddArc(
        context: CGContextRef,
        x: f64,
        y: f64,
        radius: f64,
        startAngle: f64,
        endAngle: f64,
        clockwise: c_int,
    );
    pub fn CGContextClosePath(context: CGContextRef);
    pub fn CGContextFillPath(context: CGContextRef);
    pub fn CGContextEOFillPath(context: CGContextRef);
    pub fn CGContextStrokePath(context: CGContextRef);
    pub fn CGContextDrawPath(context: CGContextRef, mode: c_uint);

    pub fn CGContextDrawLinearGradient(
        context: CGContextRef,
        gradient: CGGradientRef,
        startPoint: CGPoint,
        endPoint: CGPoint,
        options: u32,
    );
    pub fn CGContextDrawRadialGradient(
        context: CGContextRef,
        gradient: CGGradientRef,
        startCenter: CGPoint,
        startRadius: f64,
        endCenter: CGPoint,
        endRadius: f64,
        options: u32,
    );
    pub fn CGGradientCreateWithColorComponents(
        space: CGColorSpaceRef,
        components: *const f64,
        locations: *const f64,
        count: usize,
    ) -> CGGradientRef;
    pub fn CGGradientRelease(gradient: CGGradientRef);

    pub fn CGContextDrawImage(context: CGContextRef, rect: CGRect, image: CGImageRef);
    pub fn CGImageRelease(image: CGImageRef);
    pub fn CGImageGetWidth(image: CGImageRef) -> usize;
    pub fn CGImageGetHeight(image: CGImageRef) -> usize;

    pub fn CGPathCreateMutable() -> CGMutablePathRef;
    pub fn CGPathCreateWithRect(rect: CGRect, transform: *const CGAffineTransform) -> CGPathRef;
    pub fn CGPathRelease(path: CGPathRef);
    pub fn CGPathMoveToPoint(path: CGMutablePathRef, m: *const CGAffineTransform, x: f64, y: f64);
    pub fn CGPathAddLineToPoint(path: CGMutablePathRef, m: *const CGAffineTransform, x: f64, y: f64);
    pub fn CGPathAddCurveToPoint(
        path: CGMutablePathRef,
        m: *const CGAffineTransform,
        cp1x: f64,
        cp1y: f64,
        cp2x: f64,
        cp2y: f64,
        x: f64,
        y: f64,
    );
    pub fn CGPathCloseSubpath(path: CGMutablePathRef);

    pub fn CGContextSetTextPosition(context: CGContextRef, x: f64, y: f64);
    pub fn CGContextSetTextMatrix(context: CGContextRef, t: CGAffineTransform);

    pub fn CGWindowListCopyWindowInfo(option: u32, relativeToWindow: u32) -> CFArrayRef;
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    pub static kCTFontAttributeName: CFStringRef;
    pub static kCTForegroundColorAttributeName: CFStringRef;
    pub static kCTParagraphStyleAttributeName: CFStringRef;

    pub fn CTFontCreateWithName(name: CFStringRef, size: f64, matrix: *const CGAffineTransform)
        -> CTFontRef;
    pub fn CTFontGetAscent(font: CTFontRef) -> f64;
    pub fn CTFontGetDescent(font: CTFontRef) -> f64;
    pub fn CTFontGetLeading(font: CTFontRef) -> f64;

    pub fn CTParagraphStyleCreate(
        settings: *const CTParagraphStyleSetting,
        count: usize,
    ) -> CTParagraphStyleRef;

    pub fn CTLineCreateWithAttributedString(attrString: CFAttributedStringRef) -> CTLineRef;
    pub fn CTLineCreateTruncatedLine(
        line: CTLineRef,
        width: f64,
        truncationType: u32,
        truncationToken: CTLineRef,
    ) -> CTLineRef;
    pub fn CTLineDraw(line: CTLineRef, context: CGContextRef);
    pub fn CTLineGetTypographicBounds(
        line: CTLineRef,
        ascent: *mut f64,
        descent: *mut f64,
        leading: *mut f64,
    ) -> f64;
    pub fn CTLineGetStringIndexForPosition(line: CTLineRef, position: CGPoint) -> isize;
    pub fn CTLineGetStringRange(line: CTLineRef) -> CFRange;
    pub fn CTLineGetOffsetForStringIndex(line: CTLineRef, charIndex: isize, secondaryOffset: *mut f64)
        -> f64;

    pub fn CTFramesetterCreateWithAttributedString(
        string: CFAttributedStringRef,
    ) -> CTFramesetterRef;
    pub fn CTFramesetterCreateFrame(
        framesetter: CTFramesetterRef,
        stringRange: CFRange,
        path: CGPathRef,
        frameAttributes: CFDictionaryRef,
    ) -> CTFrameRef;
    pub fn CTFrameGetLines(frame: CTFrameRef) -> CFArrayRef;
    pub fn CTFrameGetLineOrigins(frame: CTFrameRef, range: CFRange, originsBuffer: *mut CGPoint);
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    pub static kCATransactionDisableActions: *const c_void;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

pub unsafe fn msg0_ret(obj: id, sel_name: &[u8]) -> id {
    // SAFETY: Objective-C message send to a selector taking no extra arguments.
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg0_void(obj: id, sel_name: &[u8]) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()));
    }
}

pub unsafe fn msg0_f64(obj: id, sel_name: &[u8]) -> f64 {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> f64 =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg0_bool(obj: id, sel_name: &[u8]) -> bool {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg_bool_arg(obj: id, sel_name: &[u8], v: bool) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, bool) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), v);
    }
}

pub unsafe fn msg_f64_arg(obj: id, sel_name: &[u8], v: f64) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, f64) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), v);
    }
}

pub unsafe fn msg_id_arg(obj: id, sel_name: &[u8], v: id) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), v);
    }
}

pub unsafe fn msg_isize_arg(obj: id, sel_name: &[u8], v: isize) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, isize) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), v);
    }
}

pub unsafe fn msg_rect_ret(obj: id, sel_name: &[u8]) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let f: unsafe extern "C" fn(*mut CGRect, id, SEL) =
            std::mem::transmute(objc_msgSend_stret as *const ());
        let mut out = CGRect::default();
        f(&mut out, obj, sel_registerName(sel_name.as_ptr().cast()));
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> CGRect =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg_set_frame(obj: id, rect: CGRect) {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(b"setFrame:\0".as_ptr().cast()), rect);
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(b"setFrame:\0".as_ptr().cast()), rect);
    }
}

pub unsafe fn msg_rect_rect_ret(obj: id, sel_name: &[u8], a: CGRect, b: CGRect) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let f: unsafe extern "C" fn(*mut CGRect, id, SEL, CGRect, CGRect) =
            std::mem::transmute(objc_msgSend_stret as *const ());
        let mut out = CGRect::default();
        f(
            &mut out,
            obj,
            sel_registerName(sel_name.as_ptr().cast()),
            a,
            b,
        );
        out
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect, CGRect) -> CGRect =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            obj,
            sel_registerName(sel_name.as_ptr().cast()),
            a,
            b,
        )
    }
}

pub unsafe fn msg_two_rects_void(obj: id, sel_name: &[u8], a: CGRect, b: CGRect) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGRect, CGRect) =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            obj,
            sel_registerName(sel_name.as_ptr().cast()),
            a,
            b,
        );
    }
}

pub fn nsstring(s: &str) -> id {
    // Convenience: create via NSString stringWithUTF8String (autoreleased, valid in current pool).
    unsafe {
        let cls = objc_getClass(b"NSString\0".as_ptr().cast());
        let c = CString_with_nul(s);
        let f: unsafe extern "C" fn(id, SEL, *const c_char) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            cls,
            sel_registerName(b"stringWithUTF8String:\0".as_ptr().cast()),
            c.as_ptr(),
        )
    }
}

pub struct CStringWithNul(Vec<u8>);
pub use CStringWithNul as CStringAlias;

#[allow(non_snake_case)]
pub fn CString_with_nul(s: &str) -> CStringWithNul {
    let mut v = s.as_bytes().to_vec();
    v.retain(|b| *b != 0);
    v.push(0);
    CStringWithNul(v)
}

impl CStringWithNul {
    pub fn as_ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
    }
}

pub fn string_from_nsstring(s: id) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let p = msg0_ret(s, b"UTF8String\0") as *const c_char;
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

pub fn cfstring_from_wide(wide: &[u16]) -> CFStringRef {
    unsafe { CFStringCreateWithCharacters(kCFAllocatorDefault, wide.as_ptr(), wide.len() as isize) }
}

pub fn cfstring_from_str(s: &str) -> CFStringRef {
    let wide: Vec<u16> = s.encode_utf16().collect();
    cfstring_from_wide(&wide)
}

pub fn string_from_cfstring(s: CFStringRef) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let len = CFStringGetLength(s).max(0) as usize;
        let mut buf = vec![0u16; len];
        CFStringGetCharacters(s, CFRange { location: 0, length: len as isize }, buf.as_mut_ptr());
        String::from_utf16_lossy(&buf)
    }
}

pub fn pcwstr_string(p: PCWSTR) -> String {
    if p.0.is_null() {
        return String::new();
    }
    unsafe { p.to_string().unwrap_or_default() }
}

pub fn color_space() -> CGColorSpaceRef {
    unsafe { CGColorSpaceCreateDeviceRGB() }
}

pub fn cg_color(r: f32, g: f32, b: f32, a: f32) -> CGColorRef {
    unsafe {
        let cs = color_space();
        let comps = [r as f64, g as f64, b as f64, a as f64];
        let c = CGColorCreate(cs, comps.as_ptr());
        CGColorSpaceRelease(cs);
        c
    }
}

pub fn autorelease_pool_new() -> id {
    unsafe {
        let cls = objc_getClass(b"NSAutoreleasePool\0".as_ptr().cast());
        msg0_ret(msg0_ret(cls, b"alloc\0"), b"init\0")
    }
}

pub fn autorelease_pool_drain(pool: id) {
    unsafe {
        if !pool.is_null() {
            msg0_void(pool, b"drain\0");
        }
    }
}
