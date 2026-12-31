//! Shared native macOS C / Objective-C runtime helpers for telemetry and system integration.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code)]

use serde_json::{Map, Value};
use std::ffi::{CStr, c_char, c_int, c_long, c_void};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub type id = *mut c_void;
pub type SEL = *const c_void;
pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFDataRef = *const c_void;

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

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> id;
    pub fn sel_registerName(name: *const c_char) -> SEL;
    pub fn objc_msgSend();
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFAllocatorDefault: *const c_void;
    pub static kCFTypeDictionaryKeyCallBacks: u8;
    pub static kCFTypeDictionaryValueCallBacks: u8;
    pub static kCFStringTransformMandarinLatin: CFStringRef;
    pub static kCFStringTransformStripDiacritics: CFStringRef;

    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFGetTypeID(cf: CFTypeRef) -> usize;
    pub fn CFStringGetTypeID() -> usize;
    pub fn CFDictionaryGetTypeID() -> usize;
    pub fn CFArrayGetTypeID() -> usize;
    pub fn CFNumberGetTypeID() -> usize;
    pub fn CFBooleanGetTypeID() -> usize;
    pub fn CFDataGetTypeID() -> usize;
    pub fn CFBooleanGetValue(b: CFTypeRef) -> bool;
    pub fn CFNumberGetValue(num: CFTypeRef, theType: u32, valuePtr: *mut std::ffi::c_void) -> bool;
    pub fn CFCopyDescription(cf: CFTypeRef) -> CFStringRef;

    pub fn CFStringCreateWithCharacters(
        alloc: *const c_void,
        chars: *const u16,
        len: isize,
    ) -> CFStringRef;
    pub fn CFStringGetLength(s: CFStringRef) -> isize;
    pub fn CFStringGetCharacters(s: CFStringRef, range: CFRange, buf: *mut u16);
    pub fn CFStringTransform(
        string: *mut c_void,
        range: *const CFRange,
        transform: CFStringRef,
        reverse: bool,
    ) -> bool;

    pub fn CFDataCreate(alloc: *const c_void, bytes: *const u8, length: isize) -> CFDataRef;
    pub fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
    pub fn CFDataGetLength(data: CFDataRef) -> isize;

    pub fn CFPropertyListCreateWithData(
        allocator: *const c_void,
        data: CFDataRef,
        options: usize,
        format: *mut u32,
        errorString: *mut CFStringRef,
    ) -> CFTypeRef;

    pub fn CFDictionaryGetCount(d: CFDictionaryRef) -> isize;
    pub fn CFDictionaryGetKeysAndValues(
        d: CFDictionaryRef,
        keys: *mut *const c_void,
        values: *mut *const c_void,
    );
    pub fn CFDictionaryGetValue(d: CFDictionaryRef, key: *const c_void) -> *const c_void;
    pub fn CFArrayGetCount(a: CFArrayRef) -> isize;
    pub fn CFArrayGetValueAtIndex(a: CFArrayRef, idx: isize) -> *const c_void;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CFRange {
    pub location: isize,
    pub length: isize,
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    pub fn CC_SHA256(data: *const c_void, len: u32, out: *mut u8) -> *mut u8;
}

pub unsafe fn msg_id0(obj: id, sel_name: &[u8]) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg_id1_id(obj: id, sel_name: &[u8], a: id) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), a)
    }
}

pub unsafe fn msg_bool0(obj: id, sel_name: &[u8]) -> bool {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> bool = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg_isize0(obj: id, sel_name: &[u8]) -> isize {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> isize = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub unsafe fn msg_void0(obj: id, sel_name: &[u8]) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()));
    }
}

pub unsafe fn msg_void1_id(obj: id, sel_name: &[u8], a: id) {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), a);
    }
}

pub unsafe fn msg_rect0(obj: id, sel_name: &[u8]) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let f: unsafe extern "C" fn(*mut CGRect, id, SEL) =
            std::mem::transmute(objc_msgSend as *const ());
        let mut r = CGRect::default();
        f(
            &mut r,
            obj,
            sel_registerName(sel_name.as_ptr().cast()),
        );
        r
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe {
        let f: unsafe extern "C" fn(id, SEL) -> CGRect =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()))
    }
}

pub fn nsstring(s: &str) -> id {
    let c = cfstring_from_str(s);
    unsafe {
        let cls = objc_getClass(b"NSString\0".as_ptr().cast());
        // NSString is toll-free bridged with CFString; cast the retained CFString to an NSString
        // and release once so it behaves as an autoreleased NSString for callers.
        let ns = msg_id1_id(cls, b"stringWithString:\0", c as id);
        CFRelease(c);
        ns
    }
}

pub fn string_from_nsstring(s: id) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let p = msg_id0(s, b"UTF8String\0") as *const c_char;
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

pub fn cfstring_from_str(s: &str) -> CFStringRef {
    let wide: Vec<u16> = s.encode_utf16().collect();
    unsafe { CFStringCreateWithCharacters(kCFAllocatorDefault, wide.as_ptr(), wide.len() as isize) }
}

pub fn string_from_cfstring(s: CFStringRef) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let len = CFStringGetLength(s).max(0) as usize;
        let mut buf = vec![0u16; len];
        CFStringGetCharacters(
            s,
            CFRange {
                location: 0,
                length: len as isize,
            },
            buf.as_mut_ptr(),
        );
        String::from_utf16_lossy(&buf)
    }
}

pub fn user_default_string(key: &str) -> Option<String> {
    unsafe {
        let cls = objc_getClass(b"NSUserDefaults\0".as_ptr().cast());
        let defaults = msg_id0(cls, b"standardUserDefaults\0");
        let v = msg_id1_id(defaults, b"stringForKey:\0", nsstring(key));
        if v.is_null() {
            None
        } else {
            Some(string_from_nsstring(v))
        }
    }
}

pub fn system_is_dark_mode() -> Option<bool> {
    match user_default_string("AppleInterfaceStyle").as_deref() {
        Some(s) if s.eq_ignore_ascii_case("Dark") => Some(true),
        _ => Some(false),
    }
}

pub fn detect_language_zh() -> bool {
    unsafe {
        let cls = objc_getClass(b"NSLocale\0".as_ptr().cast());
        let loc = msg_id0(cls, b"preferredLanguages\0");
        if loc.is_null() {
            return false;
        }
        let f: unsafe extern "C" fn(id, SEL, isize) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        let first = f(
            loc,
            sel_registerName(b"objectAtIndex:\0".as_ptr().cast()),
            0,
        );
        let s = string_from_nsstring(first).to_ascii_lowercase();
        s.starts_with("zh")
    }
}

pub fn run_output(program: &str, args: &[&str]) -> std::io::Result<Output> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
}

pub fn run_status(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = [0u8; 32];
    unsafe {
        CC_SHA256(bytes.as_ptr().cast(), bytes.len() as u32, out.as_mut_ptr());
    }
    let mut s = String::with_capacity(64);
    for b in out {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn file_sha256(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(sha256_hex(&bytes))
}

pub fn app_bundle_for_exe(exe_path: &str) -> Option<PathBuf> {
    let p = Path::new(exe_path);
    for anc in p.ancestors() {
        if anc.extension().is_some_and(|e| e == "app") {
            return Some(anc.to_path_buf());
        }
    }
    None
}

pub fn bundle_info_value(exe_or_bundle: &str, keys: &[&str]) -> Option<String> {
    let bundle = if exe_or_bundle.ends_with(".app") {
        PathBuf::from(exe_or_bundle)
    } else {
        app_bundle_for_exe(exe_or_bundle)?
    };
    let pool = unsafe { msg_id0(msg_id0(objc_getClass(b"NSAutoreleasePool\0".as_ptr().cast()), b"alloc\0"), b"init\0") };
    let path_ns = nsstring(&bundle.to_string_lossy());
    let bundle_obj = unsafe {
        let cls = objc_getClass(b"NSBundle\0".as_ptr().cast());
        msg_id1_id(cls, b"bundleWithPath:\0", path_ns)
    };
    let mut result = None;
    if !bundle_obj.is_null() {
        unsafe {
            let info = msg_id0(bundle_obj, b"infoDictionary\0");
            if !info.is_null() {
                for key in keys {
                    let k_cf = cfstring_from_str(key);
                    let v = CFDictionaryGetValue(info as CFDictionaryRef, k_cf as *const c_void);
                    CFRelease(k_cf);
                    if !v.is_null() && CFGetTypeID(v) == CFStringGetTypeID() {
                        let s = string_from_cfstring(v as CFStringRef);
                        if !s.is_empty() {
                            result = Some(s);
                            break;
                        }
                    }
                }
            }
        }
    }
    unsafe { msg_void0(pool, b"drain\0") };
    result
}

pub fn plist_data_to_json(data: &[u8]) -> Option<Value> {
    unsafe {
        let cf_data = CFDataCreate(kCFAllocatorDefault, data.as_ptr(), data.len() as isize);
        if cf_data.is_null() {
            return None;
        }
        let plist = CFPropertyListCreateWithData(
            kCFAllocatorDefault,
            cf_data,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        CFRelease(cf_data);
        if plist.is_null() {
            return None;
        }
        let value = cf_plist_to_json(plist);
        CFRelease(plist);
        value
    }
}

pub fn read_plist(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    plist_data_to_json(&bytes)
}

unsafe fn cf_plist_to_json(v: CFTypeRef) -> Option<Value> {
    if v.is_null() {
        return None;
    }
    unsafe {
        let tid = CFGetTypeID(v);
        if tid == CFStringGetTypeID() {
            return Some(Value::String(string_from_cfstring(v as CFStringRef)));
        }
        if tid == CFBooleanGetTypeID() {
            return Some(Value::Bool(CFBooleanGetValue(v)));
        }
        if tid == CFNumberGetTypeID() {
            let mut d: f64 = 0.0;
            if CFNumberGetValue(v, 13, (&mut d as *mut f64).cast()) {
                if d.fract() == 0.0 && d >= i64::MIN as f64 && d <= i64::MAX as f64 {
                    return Some(Value::Number((d as i64).into()));
                }
                return serde_json::Number::from_f64(d).map(Value::Number);
            }
            return None;
        }
        if tid == CFArrayGetTypeID() {
            let n = CFArrayGetCount(v as CFArrayRef).max(0);
            let mut arr = Vec::with_capacity(n as usize);
            for i in 0..n {
                let item = CFArrayGetValueAtIndex(v as CFArrayRef, i);
                if let Some(j) = cf_plist_to_json(item) {
                    arr.push(j);
                }
            }
            return Some(Value::Array(arr));
        }
        if tid == CFDictionaryGetTypeID() {
            let n = CFDictionaryGetCount(v as CFDictionaryRef).max(0) as usize;
            let mut keys = vec![std::ptr::null(); n];
            let mut vals = vec![std::ptr::null(); n];
            CFDictionaryGetKeysAndValues(
                v as CFDictionaryRef,
                keys.as_mut_ptr(),
                vals.as_mut_ptr(),
            );
            let mut map = Map::new();
            for i in 0..n {
                if keys[i].is_null() {
                    continue;
                }
                let key = if CFGetTypeID(keys[i]) == CFStringGetTypeID() {
                    string_from_cfstring(keys[i] as CFStringRef)
                } else {
                    continue;
                };
                if let Some(j) = cf_plist_to_json(vals[i]) {
                    map.insert(key, j);
                }
            }
            return Some(Value::Object(map));
        }
        if tid == CFDataGetTypeID() {
            let len = CFDataGetLength(v as CFDataRef).max(0) as usize;
            let ptr = CFDataGetBytePtr(v as CFDataRef);
            let bytes = std::slice::from_raw_parts(ptr, len);
            return Some(Value::String(sha256_hex(bytes)));
        }
        None
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn write_xml_value(out: &mut String, v: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    match v {
        Value::Object(map) => {
            out.push_str(&format!("{pad}<dict>\n"));
            for (k, val) in map {
                out.push_str(&format!(
                    "{pad}  <key>{}</key>\n",
                    xml_escape(k)
                ));
                write_xml_value(out, val, indent + 1);
            }
            out.push_str(&format!("{pad}</dict>\n"));
        }
        Value::Array(arr) => {
            out.push_str(&format!("{pad}<array>\n"));
            for item in arr {
                write_xml_value(out, item, indent + 1);
            }
            out.push_str(&format!("{pad}</array>\n"));
        }
        Value::String(s) => out.push_str(&format!("{pad}<string>{}</string>\n", xml_escape(s))),
        Value::Bool(b) => {
            if *b {
                out.push_str(&format!("{pad}<true/>\n"));
            } else {
                out.push_str(&format!("{pad}<false/>\n"));
            }
        }
        Value::Number(n) => out.push_str(&format!("{pad}<integer>{n}</integer>\n")),
        Value::Null => out.push_str(&format!("{pad}<string></string>\n")),
    }
}

pub fn plist_json_to_xml(v: &Value) -> String {
    let mut body = String::new();
    write_xml_value(&mut body, v, 0);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n{body}</plist>\n"
    )
}

pub fn launchd_domain(user: bool) -> String {
    if user {
        format!("gui/{}", unsafe { libc::geteuid() })
    } else {
        "system".to_owned()
    }
}

pub fn trash_file(path: &Path) -> bool {
    unsafe {
        let pool = msg_id0(
            msg_id0(
                objc_getClass(b"NSAutoreleasePool\0".as_ptr().cast()),
                b"alloc\0",
            ),
            b"init\0",
        );
        let fm = msg_id0(
            objc_getClass(b"NSFileManager\0".as_ptr().cast()),
            b"defaultManager\0",
        );
        let url_cls = objc_getClass(b"NSURL\0".as_ptr().cast());
        let url = msg_id1_id(
            url_cls,
            b"fileURLWithPath:\0",
            nsstring(&path.to_string_lossy()),
        );
        let f: unsafe extern "C" fn(id, SEL, id, *mut id, *mut id) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        let mut resulting: id = std::ptr::null_mut();
        let mut err: id = std::ptr::null_mut();
        let ok = if !fm.is_null() && !url.is_null() {
            f(
                fm,
                sel_registerName(
                    b"trashItemAtURL:resultingItemURL:error:\0".as_ptr().cast(),
                ),
                url,
                &mut resulting,
                &mut err,
            )
        } else {
            false
        };
        msg_void0(pool, b"drain\0");
        ok
    }
}

pub fn run_admin_shell(script: &str) -> bool {
    let escaped = script.replace('\\', "\\\\").replace('"', "\\\"");
    let src = format!("do shell script \"{escaped}\" with administrator privileges");
    run_status("/usr/bin/osascript", &["-e", &src])
}

pub fn open_url(url: &str) -> bool {
    unsafe {
        let ws = msg_id0(
            objc_getClass(b"NSWorkspace\0".as_ptr().cast()),
            b"sharedWorkspace\0",
        );
        let ucls = objc_getClass(b"NSURL\0".as_ptr().cast());
        let u = msg_id1_id(ucls, b"URLWithString:\0", nsstring(url));
        if ws.is_null() || u.is_null() {
            return false;
        }
        msg_bool1_id(ws, b"openURL:\0", u)
    }
}

unsafe fn msg_bool1_id(obj: id, sel_name: &[u8], a: id) -> bool {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(sel_name.as_ptr().cast()), a)
    }
}

pub fn is_admin() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn current_username(uid: libc::uid_t) -> String {
    unsafe {
        let pw = libc::getpwuid(uid);
        if pw.is_null() || (*pw).pw_name.is_null() {
            return uid.to_string();
        }
        CStr::from_ptr((*pw).pw_name).to_string_lossy().into_owned()
    }
}

/// Windows FILETIME units (100 ns intervals since 1601-01-01 UTC), preserving Velt's
/// existing `ProcessSample::create_time` and `format_process_uptime` contract exactly.
pub fn process_create_time_ft(pid: u32) -> Option<i64> {
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let got = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if got as usize == std::mem::size_of::<libc::proc_bsdinfo>() {
            let unix_secs = info.pbi_start_tvsec.saturating_add(EPOCH_DIFF_SECS);
            Some((unix_secs.saturating_mul(10_000_000) + info.pbi_start_tvusec * 10) as i64)
        } else {
            None
        }
    }
}

pub fn is_same_process_instance(pid: u32, expected_ft: Option<i64>) -> bool {
    let Some(expected) = expected_ft else { return true };
    if expected <= 0 {
        return true;
    }
    // Allow 1ms rounding difference (10_000 FILETIME ticks).
    process_create_time_ft(pid).is_some_and(|actual| (actual - expected).abs() <= 10_000)
}

pub fn sysctl_u64(name: &str) -> Option<u64> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut value: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    unsafe {
        if libc::sysctlbyname(
            cname.as_ptr(),
            (&mut value as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) == 0
        {
            Some(value)
        } else {
            None
        }
    }
}

pub fn sysctl_string(name: &str) -> Option<String> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut size = 0usize;
    unsafe {
        if libc::sysctlbyname(
            cname.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
            || size == 0
            || size > 65536
        {
            return None;
        }
        let mut buf = vec![0u8; size];
        if libc::sysctlbyname(
            cname.as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return None;
        }
        while buf.last().copied() == Some(0) {
            buf.pop();
        }
        Some(String::from_utf8_lossy(&buf).into_owned())
    }
}

#[link(name = "icucore", kind = "dylib")]
#[allow(non_snake_case)]
unsafe extern "C" {
    fn ucol_open(locale: *const c_char, error_code: *mut i32) -> *mut c_void;
    fn ucol_setAttribute(coll: *mut c_void, attr: i32, value: i32, error_code: *mut i32);
    fn ucol_getSortKey(
        coll: *const c_void,
        source: *const u16,
        length: i32,
        result: *mut u8,
        result_length: i32,
    ) -> i32;
    fn ucol_close(coll: *mut c_void);
}

fn is_cjk_ideograph(ch: char) -> bool {
    let o = ch as u32;
    (0x4E00..=0x9FFF).contains(&o)
        || (0x3400..=0x4DBF).contains(&o)
        || (0xF900..=0xFAFF).contains(&o)
        || (0x20000..=0x2FA1F).contains(&o)
}

/// Produces a locale sort key matching Windows `LCMapStringEx("zh-CN", LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS)`:
/// non-CJK runs use `en_US` ICU collation with numeric collation enabled (natural number order,
/// Latin letters before Han groups), and CJK runs use `zh_CN` ICU pinyin collation. Segments are
/// prefixed with a script rank byte (`1` non-CJK, `2` CJK) and null-separated sort keys.
pub fn collation_sort_key(s: &str) -> Vec<u8> {
    if s.is_empty() {
        return Vec::new();
    }
    // ICU constants: UCOL_STRENGTH = 5, UCOL_SECONDARY = 1, UCOL_NUMERIC_COLLATION = 7, UCOL_ON = 17.
    static COLLATORS: std::sync::OnceLock<Option<std::sync::Mutex<(usize, usize)>>> = std::sync::OnceLock::new();
    let handles = COLLATORS.get_or_init(|| unsafe {
        let mut e1: i32 = 0;
        let c_en = ucol_open(b"en_US\0".as_ptr().cast(), &mut e1);
        let mut e2: i32 = 0;
        let c_zh = ucol_open(b"zh_CN@collation=pinyin\0".as_ptr().cast(), &mut e2);
        if c_en.is_null() || c_zh.is_null() || e1 > 0 || e2 > 0 {
            if !c_en.is_null() { ucol_close(c_en); }
            if !c_zh.is_null() { ucol_close(c_zh); }
            return None;
        }
        for c in [c_en, c_zh] {
            let mut en = 0;
            ucol_setAttribute(c, 7, 17, &mut en); // UCOL_NUMERIC_COLLATION = UCOL_ON
            ucol_setAttribute(c, 5, 1, &mut en);  // UCOL_STRENGTH = UCOL_SECONDARY (case/accent clean)
        }
        Some(std::sync::Mutex::new((c_en as usize, c_zh as usize)))
    });
    let Some(m) = handles else {
        return s.to_lowercase().into_bytes();
    };
    let Ok(guard) = m.lock() else {
        return s.to_lowercase().into_bytes();
    };
    let (c_en, c_zh) = (guard.0 as *mut c_void, guard.1 as *mut c_void);

    fn segment_key(coll: *mut c_void, text: &str) -> Vec<u8> {
        let lowered = text.to_lowercase();
        let units: Vec<u16> = lowered.encode_utf16().collect();
        if units.is_empty() {
            return Vec::new();
        }
        unsafe {
            let cap = units.len() * 8 + 64;
            let mut buf = vec![0u8; cap];
            let n = ucol_getSortKey(coll, units.as_ptr(), units.len() as i32, buf.as_mut_ptr(), buf.len() as i32);
            if n < 0 {
                return Vec::new();
            }
            let mut len = (n as usize).min(buf.len());
            if n as usize > buf.len() {
                buf.resize(n as usize, 0);
                let n2 = ucol_getSortKey(coll, units.as_ptr(), units.len() as i32, buf.as_mut_ptr(), buf.len() as i32);
                if n2 > 0 { len = (n2 as usize).min(buf.len()); }
            }
            if len > 0 && buf[len - 1] == 0 { len -= 1; }
            buf.truncate(len);
            buf
        }
    }

    let mut out = Vec::with_capacity(s.len() * 2 + 16);
    let mut cur_han: Option<bool> = None;
    let mut seg = String::new();
    let flush = |han: bool, seg: &mut String, out: &mut Vec<u8>| {
        if seg.is_empty() { return; }
        let coll = if han { c_zh } else { c_en };
        out.push(if han { 2 } else { 1 });
        out.extend_from_slice(&segment_key(coll, seg));
        out.push(0);
        seg.clear();
    };
    for ch in s.chars() {
        let h = is_cjk_ideograph(ch);
        match cur_han {
            None => cur_han = Some(h),
            Some(prev) if prev != h => {
                flush(prev, &mut seg, &mut out);
                cur_han = Some(h);
            }
            _ => {}
        }
        seg.push(ch);
    }
    if let Some(h) = cur_han {
        flush(h, &mut seg, &mut out);
    }
    drop(guard);
    out
}

pub fn autorelease_pool_new() -> id {
    unsafe {
        let cls = objc_getClass(b"NSAutoreleasePool\0".as_ptr().cast());
        msg_id0(msg_id0(cls, b"alloc\0"), b"init\0")
    }
}

pub fn autorelease_pool_drain(pool: id) {
    unsafe {
        if !pool.is_null() {
            msg_void0(pool, b"drain\0");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn plist_roundtrip_preserves_labels_bools_and_large_integers() {
        let original = serde_json::json!({
            "Label": "com.velt.test",
            "RunAtLoad": true,
            "TotalSize": 500_277_792_768_u64
        });
        let xml = super::plist_json_to_xml(&original);
        let parsed = super::plist_data_to_json(xml.as_bytes()).expect("plist parse");
        assert_eq!(parsed.get("Label").and_then(|v| v.as_str()), Some("com.velt.test"));
        assert_eq!(parsed.get("RunAtLoad").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(parsed.get("TotalSize").and_then(|v| v.as_u64()), Some(500_277_792_768));
    }
}
