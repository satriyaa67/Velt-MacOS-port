//! Native Apple Silicon temperature sensors via IOKit HID event system.
//!
//! Reads real temperature sensor services (`PrimaryUsagePage = 0xff00`, `PrimaryUsage = 5`)
//! without root privileges or third-party drivers.

use std::ffi::{c_char, c_void};

type CFRef = *const c_void;
type Id = *mut c_void;

#[link(name = "IOKit", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn IOHIDEventSystemClientCreate(allocator: CFRef) -> Id;
    fn IOHIDEventSystemClientCopyServices(client: Id) -> CFRef;
    fn IOHIDServiceClientCopyProperty(service: Id, key: CFRef) -> CFRef;
    fn IOHIDServiceClientCopyEvent(
        service: Id,
        event_type: u32,
        options: u32,
        timestamp: u64,
    ) -> CFRef;

    fn IOHIDEventGetFloatValue(event: CFRef, field: u32) -> f64;

    fn CFStringCreateWithCString(
        allocator: CFRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFRef;
    fn CFStringGetCString(
        string: CFRef,
        buffer: *mut c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> bool;
    fn CFNumberGetValue(number: CFRef, the_type: u32, value_ptr: *mut c_void) -> bool;
    fn CFArrayGetCount(array: CFRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFRef, idx: isize) -> CFRef;
    fn CFRelease(cf: CFRef);

    static kCFAllocatorDefault: CFRef;
}

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_LONG_TYPE: i32 = 10; // kCFNumberLongType on 64-bit Darwin CFNumber.h

fn cf_long(obj: CFRef) -> Option<i64> {
    if obj.is_null() {
        return None;
    }
    let mut out: libc::c_long = 0;
    let ok = unsafe { CFNumberGetValue(obj, K_CF_NUMBER_LONG_TYPE as u32, (&mut out as *mut libc::c_long).cast::<c_void>()) };
    ok.then_some(out as i64)
}

fn cf_string_value(obj: CFRef) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let mut buf = [0i8; 256];
    let ok = unsafe {
        CFStringGetCString(
            obj,
            buf.as_mut_ptr(),
            buf.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        )
    };
    if !ok {
        return None;
    }
    let cstr = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    Some(cstr.to_string_lossy().into_owned())
}

fn cf_key(s: &str) -> CFRef {
    let c = std::ffi::CString::new(s).unwrap_or_default();
    unsafe { CFStringCreateWithCString(kCFAllocatorDefault, c.as_ptr(), K_CF_STRING_ENCODING_UTF8) }
}

/// Enumerates all live temperature sensor readings as `(product_name, celsius)` pairs.
pub fn read_temperature_sensors() -> Vec<(String, f32)> {
    let mut out = Vec::new();
    unsafe {
        let client = IOHIDEventSystemClientCreate(kCFAllocatorDefault);
        if client.is_null() {
            return out;
        }
        let services = IOHIDEventSystemClientCopyServices(client);
        if services.is_null() {
            CFRelease(client as CFRef);
            return out;
        }
        let key_page = cf_key("PrimaryUsagePage");
        let key_usage = cf_key("PrimaryUsage");
        let key_product = cf_key("Product");
        let n = CFArrayGetCount(services);
        for i in 0..n.max(0) {
            let svc = CFArrayGetValueAtIndex(services, i) as Id;
            if svc.is_null() {
                continue;
            }
            let p_ref = IOHIDServiceClientCopyProperty(svc, key_page);
            let u_ref = IOHIDServiceClientCopyProperty(svc, key_usage);
            let page = cf_long(p_ref);
            let usage = cf_long(u_ref);
            if !p_ref.is_null() { CFRelease(p_ref); }
            if !u_ref.is_null() { CFRelease(u_ref); }
            if page != Some(0xff00) || usage != Some(5) {
                continue;
            }
            // kIOHIDEventTypeTemperature = 15; field = type << 16.
            let ev = IOHIDServiceClientCopyEvent(svc, 15, 0, 0);
            if ev.is_null() {
                continue;
            }
            let celsius = IOHIDEventGetFloatValue(ev, 15 << 16) as f32;
            CFRelease(ev);
            if !celsius.is_finite() || !(-40.0..200.0).contains(&celsius) {
                continue;
            }
            let prod_ref = IOHIDServiceClientCopyProperty(svc, key_product);
            let name = cf_string_value(prod_ref).unwrap_or_default();
            if !prod_ref.is_null() { CFRelease(prod_ref); }
            out.push((name, celsius));
        }
        for k in [key_page, key_usage, key_product] {
            if !k.is_null() { CFRelease(k); }
        }
        CFRelease(services);
        CFRelease(client as CFRef);
    }
    out
}

/// Average silicon die temperature (`tdie` CPU/SoC die sensors, falling back to SoC
/// device temperature sensors). Used as the real chip temperature telemetry value.
pub fn silicon_temperature_celsius() -> Option<f32> {
    let sensors = read_temperature_sensors();
    let die: Vec<f32> = sensors
        .iter()
        .filter(|(n, _)| n.contains("tdie"))
        .map(|(_, v)| *v)
        .collect();
    if !die.is_empty() {
        return Some(die.iter().sum::<f32>() / die.len() as f32);
    }
    let dev: Vec<f32> = sensors
        .iter()
        .filter(|(n, _)| n.contains("tdev") || n.contains("tcal"))
        .map(|(_, v)| *v)
        .collect();
    if !dev.is_empty() {
        return Some(dev.iter().sum::<f32>() / dev.len() as f32);
    }
    let non_batt: Vec<f32> = sensors
        .iter()
        .filter(|(n, _)| !n.to_ascii_lowercase().contains("battery"))
        .map(|(_, v)| *v)
        .collect();
    if non_batt.is_empty() {
        None
    } else {
        Some(non_batt.iter().sum::<f32>() / non_batt.len() as f32)
    }
}
