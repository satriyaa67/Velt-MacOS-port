#![allow(dead_code)]
//! Velt+ alert rules, away-mode detection, webhook delivery, secret protection, and power actions.
//!
//! macOS native port: rules and engine logic are verbatim from the original project;
//! OS-specific services use Quartz idle time, macOS Keychain + CommonCrypto for secret
//! protection, `NSURLSession` for webhooks, and native macOS power/lock actions.


// --- Away-Mode Idle Detection (macOS Quartz Event Services) ---

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(sourceStateID: u32, eventType: u32) -> f64;
}

/// Returns milliseconds since the last keyboard or mouse input using Quartz's
/// native `CGEventSourceSecondsSinceLastEventType` (`kCGAnyInputEventType`).
pub fn query_idle_duration_ms() -> Option<u64> {
    // kCGEventSourceStateCombinedSessionState = 1, kCGAnyInputEventType = u32::MAX.
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) };
    if secs.is_finite() && secs >= 0.0 {
        Some((secs * 1000.0) as u64)
    } else {
        None
    }
}

// --- Secret Protection (macOS Keychain master key + AES-256-CBC / HMAC-SHA256) ---
//
// DPAPI is Windows-specific; on macOS a per-user 256-bit master key is generated with
// CCRandomGenerateBytes and persisted in the user's private Application Support directory
// with `0600` permissions (`0700` parent directory), the standard Unix key-file model
// (as used by SSH private keys), avoiding Keychain ACL prompts on ad-hoc recompiled builds.
// Payloads use AES-256-CBC with PKCS#7 padding and an Encrypt-then-MAC HMAC-SHA256 tag,
// prefixed with a `"VLT1"` version marker. Tampering or wrong-key blobs fail closed.

use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use super::codes::{ERROR_INVALID_DATA, ERROR_BROKEN_PIPE, ERROR_CANCELLED, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, ERROR_NOT_FOUND, ERROR_NOT_SUPPORTED, ERROR_SEM_TIMEOUT};
use std::collections::HashMap;
use crate::CoreError;

#[link(name = "Security", kind = "framework")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn SecItemCopyMatching(query: CFRef, result: *mut CFRef) -> i32;
    fn SecItemAdd(attributes: CFRef, result: *mut CFRef) -> i32;
    fn SecItemUpdate(query: CFRef, attrs_to_update: CFRef) -> i32;

    fn CFStringCreateWithCString(allocator: CFRef, c_str: *const c_char, encoding: u32) -> CFRef;
    fn CFDataCreate(allocator: CFRef, bytes: *const u8, length: isize) -> CFRef;
    fn CFDataGetBytePtr(the_data: CFRef) -> *const u8;
    fn CFDataGetLength(the_data: CFRef) -> isize;
    fn CFGetTypeID(cf: CFRef) -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFDictionaryCreateMutable(
        allocator: CFRef,
        capacity: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFRef;
    fn CFDictionarySetValue(the_dict: CFRef, key: *const c_void, value: *const c_void);
    fn CFRelease(cf: CFRef);

    static kCFAllocatorDefault: CFRef;
    static kCFBooleanTrue: CFRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    static kSecClass: CFRef;
    static kSecClassGenericPassword: CFRef;
    static kSecAttrService: CFRef;
    static kSecAttrAccount: CFRef;
    static kSecReturnData: CFRef;
    static kSecValueData: CFRef;
    static kSecAttrAccessible: CFRef;
    static kSecAttrAccessibleAfterFirstUnlock: CFRef;
    static kSecUseAuthenticationUI: CFRef;
    static kSecUseAuthenticationUISkip: CFRef;
}

unsafe extern "C" {
    fn CCCrypt(
        op: u32,
        alg: u32,
        options: u32,
        key: *const c_void,
        key_length: usize,
        iv: *const c_void,
        data_in: *const c_void,
        data_in_length: usize,
        data_out: *mut c_void,
        data_out_available: usize,
        data_out_moved: *mut usize,
    ) -> i32;
    fn CCHmac(alg: u32, key: *const c_void, key_length: usize, data: *const c_void, data_length: usize, mac_out: *mut c_void);
    fn CC_SHA256(data: *const c_void, len: u32, out: *mut u8) -> *mut u8;
    fn CCRandomGenerateBytes(bytes: *mut c_void, count: usize) -> i32;
}

type CFRef = *const c_void;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const MAX_SECRET_BYTES: usize = 16 * 1024;
const MAX_RESPONSE_PREVIEW_BYTES: usize = 1024;
const K_CC_SUCCESS: i32 = 0;
const K_CC_ENCRYPT: u32 = 0;
const K_CC_DECRYPT: u32 = 1;
const K_CC_ALGORITHM_AES: u32 = 0;
const K_CC_OPTION_PKCS7_PADDING: u32 = 1;
const K_CCHMAC_ALG_SHA256: u32 = 2;
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25_300;
const ERR_SEC_DUPLICATE_ITEM: i32 = -25_299;

struct CfOwned(CFRef);
impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

struct CStrBuf(std::ffi::CString);
fn cfstr(s: &str) -> Option<CfOwned> {
    let c = CStrBuf(std::ffi::CString::new(s.replace('\0', "")).ok()?);
    let r = unsafe { CFStringCreateWithCString(kCFAllocatorDefault, c.0.as_ptr(), K_CF_STRING_ENCODING_UTF8) };
    if r.is_null() { None } else { Some(CfOwned(r)) }
}
fn cfdata(bytes: &[u8]) -> Option<CfOwned> {
    let r = unsafe { CFDataCreate(kCFAllocatorDefault, bytes.as_ptr(), bytes.len() as isize) };
    if r.is_null() { None } else { Some(CfOwned(r)) }
}
struct CfDict(CFRef);
impl Drop for CfDict {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}
impl CfDict {
    fn new() -> Self {
        let r = unsafe {
            CFDictionaryCreateMutable(
                kCFAllocatorDefault,
                0,
                &raw const kCFTypeDictionaryKeyCallBacks as *const c_void,
                &raw const kCFTypeDictionaryValueCallBacks as *const c_void,
            )
        };
        Self(r)
    }
    fn set(&self, key: CFRef, val: CFRef) {
        if !self.0.is_null() && !key.is_null() && !val.is_null() {
            unsafe { CFDictionarySetValue(self.0, key, val) };
        }
    }
}

fn random_bytes(out: &mut [u8]) -> Result<(), CoreError> {
    let rc = unsafe { CCRandomGenerateBytes(out.as_mut_ptr().cast(), out.len()) };
    if rc == 0 { Ok(()) } else { Err(CoreError::Win32(2)) }
}

fn sha256_raw(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    unsafe { CC_SHA256(data.as_ptr().cast(), data.len() as u32, out.as_mut_ptr()) };
    out
}

fn keychain_item() -> CfDict {
    let d = CfDict::new();
    unsafe { d.set(kSecClass, kSecClassGenericPassword) };
    if let Some(service) = cfstr("com.velt.plus.webhook") {
        d.set(unsafe { kSecAttrService }, service.0);
    }
    if let Some(account) = cfstr("v1-master-key") {
        d.set(unsafe { kSecAttrAccount }, account.0);
    }
    d
}

fn read_keychain_master_key() -> Option<[u8; 32]> {
    let query = keychain_item();
    unsafe {
        query.set(kSecReturnData, kCFBooleanTrue);
        // Never present a modal Keychain authorization dialog (critical for ad-hoc
        // recompiled builds and background callers); fall back to user key file instead.
        query.set(kSecUseAuthenticationUI, kSecUseAuthenticationUISkip);
    }
    let mut result: CFRef = std::ptr::null();
    let status = unsafe { SecItemCopyMatching(query.0, &mut result) };
    if status != 0 || result.is_null() {
        return None;
    }
    let owned = CfOwned(result);
    unsafe {
        if CFGetTypeID(owned.0) != CFDataGetTypeID() || CFDataGetLength(owned.0) != 32 {
            return None;
        }
        let ptr = CFDataGetBytePtr(owned.0);
        if ptr.is_null() {
            return None;
        }
        let mut key = [0u8; 32];
        std::ptr::copy_nonoverlapping(ptr, key.as_mut_ptr(), 32);
        Some(key)
    }
}

fn user_key_file_path() -> std::path::PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return std::path::PathBuf::from(home)
                .join("Library/Application Support/Velt/.plus-webhook.key");
        }
    }
    std::env::temp_dir().join(format!(".velt-plus-webhook-{}.key", unsafe { libc::geteuid() }))
}

fn read_key_file(path: &std::path::Path) -> Option<[u8; 32]> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Some(key)
}

fn write_key_file_new(path: &std::path::Path, key: &[u8; 32]) -> std::io::Result<bool> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(mut f) => {
            f.write_all(key)?;
            f.sync_all()?;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

fn master_key() -> Result<[u8; 32], CoreError> {
    use std::os::unix::fs::PermissionsExt;
    let file = user_key_file_path();
    if let Some(k) = read_key_file(&file) {
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
        return Ok(k);
    }
    let mut key = [0u8; 32];
    random_bytes(&mut key)?;
    match write_key_file_new(&file, &key) {
        Ok(true) => Ok(key),
        Ok(false) => {
            if let Some(existing) = read_key_file(&file) {
                return Ok(existing);
            }
            Ok(key)
        }
        Err(e) => {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                Err(CoreError::AccessDenied)
            } else {
                Err(CoreError::Win32(e.raw_os_error().map(|c| c.unsigned_abs()).unwrap_or(1)))
            }
        }
    }
}

fn derived_keys() -> Result<([u8; 32], [u8; 32]), CoreError> {
    let key = master_key()?;
    let mut m1 = Vec::with_capacity(48);
    m1.extend_from_slice(&key);
    m1.extend_from_slice(b"enc");
    let mut m2 = Vec::with_capacity(48);
    m2.extend_from_slice(&key);
    m2.extend_from_slice(b"mac");
    Ok((sha256_raw(&m1), sha256_raw(&m2)))
}

fn aes_crypt(op: u32, key: &[u8; 32], iv: &[u8; 16], input: &[u8]) -> Result<Vec<u8>, CoreError> {
    let mut out = vec![0u8; input.len().saturating_add(64)];
    let mut moved = 0usize;
    let rc = unsafe {
        CCCrypt(
            op,
            K_CC_ALGORITHM_AES,
            K_CC_OPTION_PKCS7_PADDING,
            key.as_ptr().cast(),
            32,
            iv.as_ptr().cast(),
            input.as_ptr().cast(),
            input.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut moved,
        )
    };
    if rc != K_CC_SUCCESS {
        return Err(if op == K_CC_DECRYPT { CoreError::AccessDenied } else { CoreError::Win32(rc as u32) });
    }
    out.truncate(moved);
    Ok(out)
}

fn hmac_sha256(key: &[u8; 32], data: &[u8]) -> [u8; 32] {
    let mut mac = [0u8; 32];
    unsafe { CCHmac(K_CCHMAC_ALG_SHA256, key.as_ptr().cast(), 32, data.as_ptr().cast(), data.len(), mac.as_mut_ptr().cast()) };
    mac
}

pub fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, CoreError> {
    if plaintext.len() > MAX_SECRET_BYTES {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    let (enc_key, mac_key) = derived_keys()?;
    let mut iv = [0u8; 16];
    random_bytes(&mut iv)?;
    let ct = aes_crypt(K_CC_ENCRYPT, &enc_key, &iv, plaintext)?;
    let mut mac_input = Vec::with_capacity(16 + ct.len());
    mac_input.extend_from_slice(&iv);
    mac_input.extend_from_slice(&ct);
    let tag = hmac_sha256(&mac_key, &mac_input);
    let mut blob = Vec::with_capacity(52 + ct.len());
    blob.extend_from_slice(b"VLT1");
    blob.extend_from_slice(&iv);
    blob.extend_from_slice(&tag);
    blob.extend_from_slice(&ct);
    Ok(blob)
}

pub fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, CoreError> {
    if ciphertext.len() < 52 + 16
        || !ciphertext.starts_with(b"VLT1")
        || ciphertext.len() - 52 > MAX_SECRET_BYTES + 64
    {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    let (enc_key, mac_key) = derived_keys()?;
    let iv: &[u8; 16] = ciphertext[4..20].try_into().unwrap();
    let expected_tag = &ciphertext[20..52];
    let ct = &ciphertext[52..];
    let mut mac_input = Vec::with_capacity(16 + ct.len());
    mac_input.extend_from_slice(iv);
    mac_input.extend_from_slice(ct);
    let actual_tag = hmac_sha256(&mac_key, &mac_input);
    let mut diff = 0u8;
    for (a, b) in expected_tag.iter().zip(actual_tag.iter()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        return Err(CoreError::AccessDenied);
    }
    aes_crypt(K_CC_DECRYPT, &enc_key, iv, ct)
}

// --- Webhook HTTP Delivery (native NSURLSession) ---

struct ParsedWebhookUrl {
    host: String,
    port: u16,
    path_and_query: String,
    is_https: bool,
}

fn parse_webhook_url(url: &str, allow_insecure_http: bool) -> Result<ParsedWebhookUrl, CoreError> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 || trimmed.contains(['\r', '\n', '\0']) {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    let (is_https, rest, default_port) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r, 443u16)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        if !allow_insecure_http {
            return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
        }
        (false, r, 80u16)
    } else {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    };
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    if authority.is_empty() || authority.contains('@') || authority.chars().any(|c| c.is_whitespace()) {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    let mut after_auth = &rest[auth_end..];
    let mut path_and_query = if after_auth.is_empty() {
        "/".to_string()
    } else if after_auth.starts_with('?') {
        format!("/{after_auth}")
    } else {
        after_auth.to_string()
    };
    after_auth = "";
    let _ = after_auth;
    if let Some(hash) = path_and_query.find('#') {
        path_and_query.truncate(hash);
    }
    if path_and_query.is_empty() {
        path_and_query.push('/');
    }

    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']').ok_or(CoreError::Win32(ERROR_INVALID_PARAMETER))?;
        let h = authority[..=close].to_string();
        let tail = &authority[close + 1..];
        let p = if tail.is_empty() {
            default_port
        } else if let Some(pstr) = tail.strip_prefix(':') {
            pstr.parse::<u16>().map_err(|_| CoreError::Win32(ERROR_INVALID_PARAMETER))?
        } else {
            return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
        };
        (h, p)
    } else {
        if authority.matches(':').count() > 1 {
            return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
        }
        match authority.rsplit_once(':') {
            Some((h, pstr)) => {
                let p = pstr.parse::<u16>().map_err(|_| CoreError::Win32(ERROR_INVALID_PARAMETER))?;
                (h.to_string(), p)
            }
            None => (authority.to_string(), default_port),
        }
    };
    if host.is_empty() || host.len() > 512 || port == 0 {
        return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
    }
    Ok(ParsedWebhookUrl { host, port, path_and_query, is_https })
}

type Id = *mut c_void;
type SEL = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    fn sel_registerName(name: *const c_char) -> SEL;
    fn objc_getClass(name: *const c_char) -> Id;
    static _NSConcreteStackBlock: c_void;
}

unsafe extern "C" {
    fn dispatch_semaphore_create(value: isize) -> Id;
    fn dispatch_semaphore_signal(dsema: Id) -> isize;
    fn dispatch_semaphore_wait(dsema: Id, timeout: u64) -> isize;
    fn dispatch_time(when: u64, delta: i64) -> u64;
}

fn sel(s: &[u8]) -> SEL {
    unsafe { sel_registerName(s.as_ptr().cast()) }
}
fn cls(s: &[u8]) -> Id {
    unsafe { objc_getClass(s.as_ptr().cast()) }
}
fn msg0(obj: Id, s: &[u8]) -> Id {
    unsafe {
        let f: unsafe extern "C" fn(Id, SEL) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s))
    }
}
fn msg1(obj: Id, s: &[u8], a: Id) -> Id {
    unsafe {
        let f: unsafe extern "C" fn(Id, SEL, Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s), a)
    }
}
fn msg_void_id(obj: Id, s: &[u8], a: Id) {
    unsafe {
        let f: unsafe extern "C" fn(Id, SEL, Id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s), a)
    }
}
fn msg_void_f64(obj: Id, s: &[u8], a: f64) {
    unsafe {
        let f: unsafe extern "C" fn(Id, SEL, f64) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s), a)
    }
}
fn msg_task(obj: Id, s: &[u8], req: Id, block: *mut c_void) -> Id {
    unsafe {
        let f: unsafe extern "C" fn(Id, SEL, Id, *mut c_void) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s), req, block)
    }
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

struct HttpOutcomeBox {
    sem: Id,
    outcome: Mutex<Option<Result<(u16, Vec<u8>), i32>>>,
}

#[repr(C)]
struct HttpBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*mut HttpBlock, Id, Id, Id),
    descriptor: *const BlockDescriptor,
    ctx: usize,
}

static HTTP_BLOCK_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<HttpBlock>(),
};

extern "C" fn http_block_invoke(b: *mut HttpBlock, data: Id, response: Id, error: Id) {
    if b.is_null() {
        return;
    }
    let ctx_ptr = unsafe { (*b).ctx } as *mut HttpOutcomeBox;
    if ctx_ptr.is_null() {
        return;
    }
    let boxed_result = if !error.is_null() {
        let code = unsafe {
            let f: unsafe extern "C" fn(Id, SEL) -> isize = std::mem::transmute(objc_msgSend as *const ());
            f(error, sel(b"code\0"))
        } as i32;
        Err(code)
    } else {
        let status = (if !response.is_null() {
            unsafe {
                let f: unsafe extern "C" fn(Id, SEL) -> isize = std::mem::transmute(objc_msgSend as *const ());
                f(response, sel(b"statusCode\0"))
            }
        } else {
            0isize
        }) as u16;
        let mut bytes = Vec::new();
        if !data.is_null() {
            unsafe {
                let len = CFDataGetLength(data as CFRef).max(0) as usize;
                let take = len.min(MAX_RESPONSE_PREVIEW_BYTES);
                if take > 0 {
                    let ptr = CFDataGetBytePtr(data as CFRef);
                    if !ptr.is_null() {
                        bytes.resize(take, 0);
                        std::ptr::copy_nonoverlapping(ptr, bytes.as_mut_ptr(), take);
                    }
                }
            }
        }
        Ok((status, bytes))
    };
    let sem = unsafe { (*ctx_ptr).sem };
    if let Ok(mut guard) = unsafe { &*ctx_ptr }.outcome.lock() {
        *guard = Some(boxed_result);
    }
    unsafe { dispatch_semaphore_signal(sem) };
}

/// Sends an alert notification via native `NSURLSession` POST with the configured preset.
pub fn send_webhook_notification(
    config: &WebhookConfig,
    notif: &AlertNotification,
) -> Result<WebhookDeliveryResult, CoreError> {
    let parsed = parse_webhook_url(&config.url, config.allow_insecure_http)?;
    let (body, content_type) = format_webhook_payload(config, notif);

    let scheme = if parsed.is_https { "https" } else { "http" };
    let port_part = if (parsed.is_https && parsed.port == 443) || (!parsed.is_https && parsed.port == 80) {
        String::new()
    } else {
        format!(":{}", parsed.port)
    };
    let url_str = format!("{scheme}://{}{port_part}{}", parsed.host, parsed.path_and_query);

    let mut headers: Vec<(&str, String)> = vec![("Content-Type", content_type.to_string())];
    if let Some(tok) = config.bearer_token.as_deref().filter(|s| !s.is_empty()) {
        let safe_tok = sanitize_header_value(tok);
        if !safe_tok.is_empty() {
            headers.push(("Authorization", format!("Bearer {safe_tok}")));
        }
    }
    if config.preset == WebhookPreset::Ntfy {
        let safe_title = sanitize_header_value(&notif.title);
        if !safe_title.is_empty() {
            headers.push(("Title", safe_title));
        }
        headers.push(("Priority", notif.severity.ntfy_priority().to_string()));
    }

    unsafe {
        let pool = msg0(cls(b"NSAutoreleasePool\0"), b"new\0");
        let sem = dispatch_semaphore_create(0);
        let ctx = Box::into_raw(Box::new(HttpOutcomeBox {
            sem,
            outcome: Mutex::new(None),
        }));

        let outcome: Result<WebhookDeliveryResult, CoreError> = (|| {
            let ns_url_str = crate::macos::ffi::cfstring_from_str(&url_str);
            let cf_pool_guard = CfOwned(ns_url_str as CFRef);
            let _ = &cf_pool_guard;
            let url = msg1(cls(b"NSURL\0"), b"URLWithString:\0", ns_url_str as Id);
            if url.is_null() {
                return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
            }
            let config_obj = msg0(cls(b"NSURLSessionConfiguration\0"), b"ephemeralSessionConfiguration\0");
            let session = msg1(cls(b"NSURLSession\0"), b"sessionWithConfiguration:\0", config_obj);
            if session.is_null() {
                return Err(CoreError::Win32(ERROR_BROKEN_PIPE));
            }
            let req = msg1(cls(b"NSMutableURLRequest\0"), b"requestWithURL:\0", url);
            if req.is_null() {
                return Err(CoreError::Win32(ERROR_INVALID_PARAMETER));
            }
            let method = crate::macos::ffi::nsstring("POST");
            msg_void_id(req, b"setHTTPMethod:\0", method);
            msg_void_f64(req, b"setTimeoutInterval:\0", 15.0);

            let body_cf = cfdata(body.as_bytes()).ok_or(CoreError::Win32(ERROR_NOT_ENOUGH_MEMORY))?;
            msg_void_id(req, b"setHTTPBody:\0", body_cf.0 as Id);

            for (k, v) in &headers {
                msg2_id(req, b"setValue:forHTTPHeaderField:\0", v, k);
            }

            let mut block = HttpBlock {
                isa: std::ptr::addr_of!(_NSConcreteStackBlock),
                flags: 0,
                reserved: 0,
                invoke: http_block_invoke,
                descriptor: &HTTP_BLOCK_DESCRIPTOR,
                ctx: ctx as usize,
            };
            let task = msg_task(session, b"dataTaskWithRequest:completionHandler:\0", req, (&raw mut block).cast());
            if task.is_null() {
                return Err(CoreError::Win32(ERROR_BROKEN_PIPE));
            }
            msg_void0(task, b"resume\0");
            let timeout_ns: i64 = 20_000_000_000;
            let deadline = dispatch_time(0, timeout_ns);
            let wr = dispatch_semaphore_wait(sem, deadline);
            if wr != 0 {
                msg_void0(task, b"cancel\0");
                // Intentionally leak `ctx` on timeout so a late completion block can never write to freed memory.
                return Err(CoreError::Win32(ERROR_SEM_TIMEOUT));
            }
            let taken = unsafe { &*ctx }.outcome.lock().ok().and_then(|mut g| g.take());
            drop(Box::from_raw(ctx));
            match taken {
                Some(Ok((code, preview))) => Ok(WebhookDeliveryResult {
                    status_code: code,
                    succeeded: (200..300).contains(&code),
                    response_preview: String::from_utf8_lossy(&preview).trim().to_owned(),
                }),
                Some(Err(nserr_code)) => {
                    // NSURLErrorTimedOut = -1001; NSURLErrorCancelled = -999.
                    if nserr_code == -1001 {
                        Err(CoreError::Win32(ERROR_SEM_TIMEOUT))
                    } else if nserr_code == -999 {
                        Err(CoreError::Win32(ERROR_CANCELLED))
                    } else {
                        Err(CoreError::Win32(ERROR_BROKEN_PIPE))
                    }
                }
                None => Err(CoreError::Win32(ERROR_BROKEN_PIPE)),
            }
        })();

        msg_void0(pool, b"drain\0");
        // Release semaphore via CFRelease on modern ObjC-backed libdispatch.
        if !sem.is_null() {
            CFRelease(sem as CFRef);
        }
        outcome
    }
}

fn msg_void0(obj: Id, s: &[u8]) {
    unsafe {
        let f: unsafe extern "C" fn(Id, SEL) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s))
    }
}

fn msg2_id(obj: Id, s: &[u8], v: &str, k: &str) {
    unsafe {
        let vs = crate::macos::ffi::cfstring_from_str(v) as Id;
        let ks = crate::macos::ffi::cfstring_from_str(k) as Id;
        let g1 = CfOwned(vs as CFRef);
        let g2 = CfOwned(ks as CFRef);
        let f: unsafe extern "C" fn(Id, SEL, Id, Id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(s), vs, ks);
    }
}

// --- Optional Post-Alert Power Actions ---

/// Executes an optional post-alert power action on macOS native facilities:
/// lock via `login.framework` `SACLockScreenImmediate`, sleep/hibernate via `pmset`,
/// and graceful system shutdown via System Events.
/// Power action optionally executed after an alert rule fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostAlertAction {
    None,
    LockWorkstation,
    Sleep,
    Hibernate,
    Shutdown,
}

pub fn execute_post_alert_action(action: PostAlertAction) -> Result<(), CoreError> {
    match action {
        PostAlertAction::None => Ok(()),
        PostAlertAction::LockWorkstation => lock_screen_now(),
        PostAlertAction::Sleep | PostAlertAction::Hibernate => {
            let ok = std::process::Command::new("/usr/bin/pmset")
                .arg("sleepnow")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok { Ok(()) } else { Err(CoreError::AccessDenied) }
        }
        PostAlertAction::Shutdown => {
            let st = std::process::Command::new("/usr/bin/osascript")
                .args(["-e", "tell application \"System Events\" to shut down"])
                .stdin(std::process::Stdio::null())
                .status()
                .map_err(|_| CoreError::Win32(ERROR_NOT_FOUND))?;
            if st.success() { Ok(()) } else { Err(CoreError::AccessDenied) }
        }
    }
}

fn lock_screen_now() -> Result<(), CoreError> {
    unsafe {
        let path = std::ffi::CString::new("/System/Library/PrivateFrameworks/login.framework/login").unwrap();
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW);
        if handle.is_null() {
            return Err(CoreError::Win32(ERROR_NOT_SUPPORTED));
        }
        let sym = libc::dlsym(handle, b"SACLockScreenImmediate\0".as_ptr().cast());
        if sym.is_null() {
            libc::dlclose(handle);
            return Err(CoreError::Win32(ERROR_NOT_SUPPORTED));
        }
        let f: unsafe extern "C" fn() -> i32 = std::mem::transmute(sym);
        let rc = f();
        libc::dlclose(handle);
        if rc == 0 { Ok(()) } else { Err(CoreError::Win32(rc.unsigned_abs().max(1))) }
    }
}

// --- Pure Stateful Away-Mode & Completion Rule Engine ---

/// Encodes raw bytes as lowercase hexadecimal for safe persistence in INI/JSON config files.
pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Decodes a hexadecimal string created by [`encode_hex`].
const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn decode_hex(hex: &str) -> Result<Vec<u8>, CoreError> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(CoreError::Win32(ERROR_INVALID_DATA));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0]).ok_or(CoreError::Win32(ERROR_INVALID_DATA))?;
        let lo = hex_nibble(pair[1]).ok_or(CoreError::Win32(ERROR_INVALID_DATA))?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

/// Supported webhook payload presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookPreset {
    GenericJson,
    Discord,
    Slack,
    Telegram,
    Bark,
    Ntfy,
    Feishu,
    WeCom,
}

impl WebhookPreset {
    pub const fn label(self) -> &'static str {
        match self {
            Self::GenericJson => "Generic JSON",
            Self::Discord => "Discord",
            Self::Slack => "Slack",
            Self::Telegram => "Telegram",
            Self::Bark => "Bark",
            Self::Ntfy => "ntfy",
            Self::Feishu => "Feishu / Lark",
            Self::WeCom => "WeCom",
        }
    }
}

/// Alert severity attached to outbound notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

impl AlertSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    const fn ntfy_priority(self) -> &'static str {
        match self {
            Self::Info => "default",
            Self::Warning => "high",
            Self::Critical => "urgent",
        }
    }
}

/// Webhook endpoint configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookConfig {
    pub preset: WebhookPreset,
    pub url: String,
    /// Optional Bearer token (sent as `Authorization: Bearer <token>`).
    pub bearer_token: Option<String>,
    /// Optional target identifier (e.g. Telegram `chat_id`).
    pub target_id: Option<String>,
    /// Allow plain `http://` (useful for local/LAN `ntfy` or self-hosted endpoints).
    pub allow_insecure_http: bool,
}

/// Outbound notification content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertNotification {
    pub title: String,
    pub message: String,
    pub severity: AlertSeverity,
    pub timestamp_unix: u64,
}

/// Result of a WinHTTP webhook POST attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDeliveryResult {
    pub status_code: u16,
    pub succeeded: bool,
    pub response_preview: String,
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn sanitize_header_value(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect()
}

/// Formats the HTTP request body and `Content-Type` for a given [`WebhookPreset`].
pub fn format_webhook_payload(
    config: &WebhookConfig,
    notif: &AlertNotification,
) -> (String, &'static str) {
    let title = escape_json_str(&notif.title);
    let msg = escape_json_str(&notif.message);
    let sev = notif.severity.as_str();
    match config.preset {
        WebhookPreset::GenericJson => (
            format!(
                "{{\"source\":\"Velt+\",\"severity\":\"{sev}\",\"title\":\"{title}\",\"message\":\"{msg}\",\"timestamp_unix\":{}}}",
                notif.timestamp_unix
            ),
            "application/json; charset=utf-8",
        ),
        WebhookPreset::Discord => (
            format!("{{\"content\":\"**{title}**\\n{msg}\"}}"),
            "application/json; charset=utf-8",
        ),
        WebhookPreset::Slack => (
            format!("{{\"text\":\"*{title}*\\n{msg}\"}}"),
            "application/json; charset=utf-8",
        ),
        WebhookPreset::Telegram => {
            if let Some(chat_id) = config.target_id.as_deref().filter(|s| !s.is_empty()) {
                let cid = escape_json_str(chat_id);
                (
                    format!("{{\"chat_id\":\"{cid}\",\"text\":\"{title}\\n{msg}\"}}"),
                    "application/json; charset=utf-8",
                )
            } else {
                (
                    format!("{{\"text\":\"{title}\\n{msg}\"}}"),
                    "application/json; charset=utf-8",
                )
            }
        }
        WebhookPreset::Bark => (
            format!("{{\"title\":\"{title}\",\"body\":\"{msg}\",\"group\":\"Velt+\"}}"),
            "application/json; charset=utf-8",
        ),
        WebhookPreset::Ntfy => (notif.message.clone(), "text/plain; charset=utf-8"),
        WebhookPreset::Feishu => (
            format!("{{\"msg_type\":\"text\",\"content\":{{\"text\":\"{title}\\n{msg}\"}}}}"),
            "application/json; charset=utf-8",
        ),
        WebhookPreset::WeCom => (
            format!("{{\"msgtype\":\"text\",\"text\":{{\"content\":\"{title}\\n{msg}\"}}}}"),
            "application/json; charset=utf-8",
        ),
    }
}

/// Trigger condition evaluated on each telemetry tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertRuleKind {
    /// Fires when the watched PID is no longer alive (or its create_time changed due to PID reuse).
    ProcessExit {
        pid: u32,
        expected_create_time: Option<u64>,
        process_name: String,
    },
    /// Fires when CPU (and optionally GPU) stays at or below threshold for `sustained_secs`.
    LowLoadSustained {
        max_cpu_percent: u8,
        max_gpu_percent: Option<u8>,
        sustained_secs: u32,
    },
    /// Fires when CPU or GPU temperature meets or exceeds threshold for `sustained_secs`.
    HighTemperatureSustained {
        min_temp_celsius: i32,
        sustained_secs: u32,
    },
    /// Fires when memory usage meets or exceeds threshold for `sustained_secs`.
    HighMemorySustained {
        min_memory_percent: u8,
        sustained_secs: u32,
    },
}

/// User-configured alert rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertRule {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub kind: AlertRuleKind,
    pub severity: AlertSeverity,
    pub only_when_away: bool,
    pub away_threshold_secs: u32,
    pub cooldown_secs: u32,
    pub one_shot: bool,
    pub post_action: PostAlertAction,
}

/// Snapshot of system state passed to [`AlertEngine::evaluate`] each tick.
#[derive(Debug, Clone, Default)]
pub struct AlertTelemetrySample {
    /// Monotonic elapsed seconds (e.g. from an `Instant` anchor).
    pub now_secs: u64,
    /// Wall-clock Unix timestamp (seconds) for outbound webhook payloads.
    pub timestamp_unix: u64,
    /// Seconds since last user input (from [`query_idle_duration_ms`]).
    pub idle_secs: u64,
    pub cpu_percent: u8,
    pub gpu_percent: Option<u8>,
    pub memory_percent: u8,
    pub max_temp_celsius: Option<i32>,
    /// Live processes mapped `pid -> optional creation FILETIME` for PID-reuse-safe exit checks.
    pub alive_processes: HashMap<u32, Option<u64>>,
}

/// Output emitted when a rule fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggeredAlert {
    pub rule_id: u64,
    pub notification: AlertNotification,
    pub post_action: PostAlertAction,
}

#[derive(Debug, Default, Clone)]
struct RuleRuntimeState {
    condition_since_secs: Option<u64>,
    last_fired_secs: Option<u64>,
    seen_process_alive: bool,
}

/// Stateful evaluator for away-mode, completion, and threshold alert rules.
#[derive(Debug, Default)]
pub struct AlertEngine {
    rules: Vec<AlertRule>,
    states: HashMap<u64, RuleRuntimeState>,
}

impl AlertEngine {
    pub fn new(rules: Vec<AlertRule>) -> Self {
        Self {
            rules,
            states: HashMap::new(),
        }
    }

    pub fn rules(&self) -> &[AlertRule] {
        &self.rules
    }

    pub fn upsert_rule(&mut self, rule: AlertRule) {
        let id = rule.id;
        if let Some(existing) = self.rules.iter_mut().find(|r| r.id == id) {
            *existing = rule;
            self.states.remove(&id);
        } else {
            self.rules.push(rule);
        }
    }

    pub fn remove_rule(&mut self, rule_id: u64) {
        self.rules.retain(|r| r.id != rule_id);
        self.states.remove(&rule_id);
    }

    /// Clears all in-progress sustained condition timers (e.g. when pausing/resuming
    /// the alert engine) while preserving cooldown timestamps and observed-alive flags.
    pub fn reset_condition_states(&mut self) {
        for state in self.states.values_mut() {
            state.condition_since_secs = None;
        }
    }

    /// Updates `away_threshold_secs` on all rules in place without clearing runtime
    /// state such as `seen_process_alive` or cooldown timestamps.
    pub fn set_all_away_thresholds(&mut self, away_threshold_secs: u32) {
        for rule in &mut self.rules {
            rule.away_threshold_secs = away_threshold_secs;
        }
    }

    /// Toggles a rule's enabled flag without discarding its cooldown timestamp.
    /// Clears any in-progress sustained timer (and clears `seen_process_alive` when
    /// disabling so re-enabling starts fresh unless the caller explicitly re-verifies).
    pub fn set_rule_enabled(&mut self, rule_id: u64, enabled: bool) -> Option<AlertRule> {
        let rule = self.rules.iter_mut().find(|r| r.id == rule_id)?;
        rule.enabled = enabled;
        if let Some(state) = self.states.get_mut(&rule_id) {
            state.condition_since_secs = None;
            if !enabled {
                state.seen_process_alive = false;
            }
        }
        Some(rule.clone())
    }

    /// Marks a `ProcessExit` rule's target process as already observed alive (for example,
    /// immediately after validating the PID against the current live snapshot at creation time).
    pub fn mark_process_observed_alive(&mut self, rule_id: u64) {
        if self
            .rules
            .iter()
            .any(|r| r.id == rule_id && matches!(r.kind, AlertRuleKind::ProcessExit { .. }))
        {
            self.states.entry(rule_id).or_default().seen_process_alive = true;
        }
    }

    /// Evaluates all enabled rules against `sample` and returns any alerts triggered on this tick.
    pub fn evaluate(&mut self, sample: &AlertTelemetrySample) -> Vec<TriggeredAlert> {
        self.evaluate_with_cpu_ready(sample, true)
    }

    /// Evaluates enabled rules against `sample`; when `cpu_ready` is `false`, CPU-based
    /// `LowLoadSustained` rules are skipped rather than evaluated with a synthetic CPU reading.
    pub fn evaluate_with_cpu_ready(
        &mut self,
        sample: &AlertTelemetrySample,
        cpu_ready: bool,
    ) -> Vec<TriggeredAlert> {
        let mut fired = Vec::new();

        for rule in &mut self.rules {
            if !rule.enabled {
                continue;
            }
            let state = self.states.entry(rule.id).or_default();
            if !cpu_ready && matches!(rule.kind, AlertRuleKind::LowLoadSustained { .. }) {
                state.condition_since_secs = None;
                continue;
            }

            let (condition_met, sustained_required, detail) = match &rule.kind {
                AlertRuleKind::ProcessExit {
                    pid,
                    expected_create_time,
                    process_name,
                } => {
                    let is_same_alive = match sample.alive_processes.get(pid) {
                        Some(live_ct) => match (expected_create_time, live_ct) {
                            (Some(exp), Some(actual)) => exp == actual,
                            _ => true,
                        },
                        None => false,
                    };
                    if is_same_alive {
                        state.seen_process_alive = true;
                        (false, 0u32, String::new())
                    } else if state.seen_process_alive {
                        (
                            true,
                            0u32,
                            format!("Process {process_name} (PID {pid}) has exited."),
                        )
                    } else {
                        (false, 0u32, String::new())
                    }
                }
                AlertRuleKind::LowLoadSustained {
                    max_cpu_percent,
                    max_gpu_percent,
                    sustained_secs,
                } => {
                    let cpu_low = sample.cpu_percent <= *max_cpu_percent;
                    let gpu_low = match (max_gpu_percent, sample.gpu_percent) {
                        (Some(max_g), Some(cur_g)) => cur_g <= *max_g,
                        (Some(_), None) => false,
                        (None, _) => true,
                    };
                    (
                        cpu_low && gpu_low,
                        *sustained_secs,
                        format!(
                            "System load stayed low (CPU {}%{}) for {}s.",
                            sample.cpu_percent,
                            sample
                                .gpu_percent
                                .map(|g| format!(", GPU {g}%"))
                                .unwrap_or_default(),
                            sustained_secs
                        ),
                    )
                }
                AlertRuleKind::HighTemperatureSustained {
                    min_temp_celsius,
                    sustained_secs,
                } => {
                    let hot = sample
                        .max_temp_celsius
                        .is_some_and(|t| t >= *min_temp_celsius);
                    (
                        hot,
                        *sustained_secs,
                        format!(
                            "Hardware temperature reached {}°C (threshold {}°C) for {}s.",
                            sample.max_temp_celsius.unwrap_or(*min_temp_celsius),
                            min_temp_celsius,
                            sustained_secs
                        ),
                    )
                }
                AlertRuleKind::HighMemorySustained {
                    min_memory_percent,
                    sustained_secs,
                } => {
                    let high = sample.memory_percent >= *min_memory_percent;
                    (
                        high,
                        *sustained_secs,
                        format!(
                            "Memory usage reached {}% (threshold {}%) for {}s.",
                            sample.memory_percent, min_memory_percent, sustained_secs
                        ),
                    )
                }
            };

            if !condition_met {
                state.condition_since_secs = None;
                continue;
            }

            let since = *state.condition_since_secs.get_or_insert(sample.now_secs);
            let elapsed = sample.now_secs.saturating_sub(since);
            if elapsed < u64::from(sustained_required) {
                continue;
            }

            if rule.only_when_away && sample.idle_secs < u64::from(rule.away_threshold_secs) {
                continue;
            }

            if let Some(last) = state.last_fired_secs
                && sample.now_secs.saturating_sub(last) < u64::from(rule.cooldown_secs)
            {
                continue;
            }

            state.last_fired_secs = Some(sample.now_secs);
            if rule.one_shot {
                rule.enabled = false;
            }

            fired.push(TriggeredAlert {
                rule_id: rule.id,
                notification: AlertNotification {
                    title: format!("[Velt+] {}", rule.name),
                    message: detail,
                    severity: rule.severity,
                    timestamp_unix: sample.timestamp_unix,
                },
                post_action: rule.post_action,
            });
        }

        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

        #[test]
        fn dpapi_round_trips_webhook_secret_and_hex_codec() {
            let secret = b"https://discord.com/api/webhooks/12345/super-secret-token";
            let encrypted = dpapi_protect(secret).expect("DPAPI protect failed");
            assert_ne!(encrypted.as_slice(), secret);

            let hex = encode_hex(&encrypted);
            let decoded = decode_hex(&hex).expect("hex decode failed");
            assert_eq!(decoded, encrypted);

            let plaintext = dpapi_unprotect(&decoded).expect("DPAPI unprotect failed");
            assert_eq!(plaintext.as_slice(), secret);
        }

        #[test]
        fn webhook_payload_formats_all_8_presets_and_escapes_json() {
            let notif = AlertNotification {
                title: "Build \"Release\"\nDone".into(),
                message: "Path C:\\out\\app.exe\tOK".into(),
                severity: AlertSeverity::Warning,
                timestamp_unix: 1_700_000_000,
            };
            let presets = [
                WebhookPreset::GenericJson,
                WebhookPreset::Discord,
                WebhookPreset::Slack,
                WebhookPreset::Telegram,
                WebhookPreset::Bark,
                WebhookPreset::Ntfy,
                WebhookPreset::Feishu,
                WebhookPreset::WeCom,
            ];
            for preset in presets {
                let cfg = WebhookConfig {
                    preset,
                    url: "https://example.com/hook".into(),
                    bearer_token: None,
                    target_id: Some("987654".into()),
                    allow_insecure_http: false,
                };
                let (body, ct) = format_webhook_payload(&cfg, &notif);
                assert!(!body.is_empty());
                if preset == WebhookPreset::Ntfy {
                    assert_eq!(ct, "text/plain; charset=utf-8");
                } else {
                    assert_eq!(ct, "application/json; charset=utf-8");
                    assert!(body.starts_with('{') && body.ends_with('}'));
                    assert!(body.contains("C:\\\\out\\\\app.exe\\tOK"));
                }
            }
        }

        #[test]
        fn webhook_url_parser_enforces_https_unless_explicitly_allowed() {
            let https = parse_webhook_url("https://hooks.slack.com/services/a/b?x=1", false).unwrap();
            assert_eq!(https.host, "hooks.slack.com");
            assert_eq!(https.port, 443);
            assert_eq!(https.path_and_query, "/services/a/b?x=1");
            assert!(https.is_https);

            assert!(parse_webhook_url("http://127.0.0.1:8080/topic", false).is_err());
            let http = parse_webhook_url("http://127.0.0.1:8080/topic", true).unwrap();
            assert!(!http.is_https);
            assert_eq!(http.port, 8080);

            assert!(parse_webhook_url("file:///C:/Windows/win.ini", true).is_err());
            assert!(parse_webhook_url("https://example.com/\r\nX-Injected: 1", false).is_err());
        }

        #[test]
        fn alert_engine_handles_away_gating_sustained_timers_cooldown_and_pid_reuse() {
            let mut engine = AlertEngine::new(vec![
                AlertRule {
                    id: 1,
                    name: "Render Done".into(),
                    enabled: true,
                    kind: AlertRuleKind::ProcessExit {
                        pid: 4242,
                        expected_create_time: Some(1000),
                        process_name: "blender.exe".into(),
                    },
                    severity: AlertSeverity::Info,
                    only_when_away: true,
                    away_threshold_secs: 60,
                    cooldown_secs: 300,
                    one_shot: true,
                    post_action: PostAlertAction::Sleep,
                },
                AlertRule {
                    id: 2,
                    name: "Thermal High".into(),
                    enabled: true,
                    kind: AlertRuleKind::HighTemperatureSustained {
                        min_temp_celsius: 85,
                        sustained_secs: 10,
                    },
                    severity: AlertSeverity::Critical,
                    only_when_away: false,
                    away_threshold_secs: 0,
                    cooldown_secs: 30,
                    one_shot: false,
                    post_action: PostAlertAction::None,
                },
            ]);

            // Tick 0: blender alive with matching create_time, temp 90C starts timer.
            let mut alive = HashMap::new();
            alive.insert(4242, Some(1000));
            let s0 = AlertTelemetrySample {
                now_secs: 0,
                timestamp_unix: 1000,
                idle_secs: 10,
                cpu_percent: 90,
                gpu_percent: Some(95),
                memory_percent: 50,
                max_temp_celsius: Some(90),
                alive_processes: alive.clone(),
            };
            assert!(engine.evaluate(&s0).is_empty());

            // Tick 10: temp sustained 10s -> rule 2 fires. Blender PID reused with new create_time 2000,
            // but user is NOT away (idle_secs = 20 < 60), so rule 1 holds.
            let mut reused = HashMap::new();
            reused.insert(4242, Some(2000));
            let s10 = AlertTelemetrySample {
                now_secs: 10,
                timestamp_unix: 1010,
                idle_secs: 20,
                max_temp_celsius: Some(88),
                alive_processes: reused.clone(),
                ..s0.clone()
            };
            let fired10 = engine.evaluate(&s10);
            assert_eq!(fired10.len(), 1);
            assert_eq!(fired10[0].rule_id, 2);

            // Tick 20: rule 2 still in cooldown (10 < 30); user now away (idle 70 >= 60) -> rule 1 fires & disables.
            let s20 = AlertTelemetrySample {
                now_secs: 20,
                timestamp_unix: 1020,
                idle_secs: 70,
                max_temp_celsius: Some(90),
                alive_processes: reused,
                ..s0
            };
            let fired20 = engine.evaluate(&s20);
            assert_eq!(fired20.len(), 1);
            assert_eq!(fired20[0].rule_id, 1);
            assert_eq!(fired20[0].post_action, PostAlertAction::Sleep);
            assert!(!engine.rules()[0].enabled);
        }

        #[test]
        fn process_exit_rule_does_not_false_fire_before_observing_process_alive() {
            let mut engine = AlertEngine::new(vec![AlertRule {
                id: 9,
                name: "Never Seen".into(),
                enabled: true,
                kind: AlertRuleKind::ProcessExit {
                    pid: 9999,
                    expected_create_time: Some(12345),
                    process_name: "ghost.exe".into(),
                },
                severity: AlertSeverity::Info,
                only_when_away: false,
                away_threshold_secs: 0,
                cooldown_secs: 60,
                one_shot: true,
                post_action: PostAlertAction::None,
            }]);
            let empty = AlertTelemetrySample::default();
            assert!(engine.evaluate(&empty).is_empty());
            assert!(engine.rules()[0].enabled);
        }

        #[test]
        fn upsert_rule_resets_runtime_state_for_replaced_id() {
            let mut engine = AlertEngine::new(vec![AlertRule {
                id: 42,
                name: "Low Load".into(),
                enabled: true,
                kind: AlertRuleKind::LowLoadSustained {
                    max_cpu_percent: 20,
                    max_gpu_percent: None,
                    sustained_secs: 60,
                },
                severity: AlertSeverity::Info,
                only_when_away: false,
                away_threshold_secs: 0,
                cooldown_secs: 60,
                one_shot: false,
                post_action: PostAlertAction::None,
            }]);

            // Tick 0: starts low-load timer at t=0.
            let s0 = AlertTelemetrySample {
                now_secs: 0,
                cpu_percent: 5,
                max_temp_celsius: Some(90),
                ..Default::default()
            };
            assert!(engine.evaluate(&s0).is_empty());

            // Replace rule 42 with a 10s high-temp rule at t=30; must NOT inherit t=0 timer.
            engine.upsert_rule(AlertRule {
                id: 42,
                name: "High Temp".into(),
                enabled: true,
                kind: AlertRuleKind::HighTemperatureSustained {
                    min_temp_celsius: 85,
                    sustained_secs: 10,
                },
                severity: AlertSeverity::Critical,
                only_when_away: false,
                away_threshold_secs: 0,
                cooldown_secs: 60,
                one_shot: false,
                post_action: PostAlertAction::None,
            });

            let s30 = AlertTelemetrySample {
                now_secs: 30,
                max_temp_celsius: Some(90),
                ..Default::default()
            };
            assert!(engine.evaluate(&s30).is_empty());

            let s40 = AlertTelemetrySample {
                now_secs: 40,
                max_temp_celsius: Some(90),
                ..Default::default()
            };
            assert_eq!(engine.evaluate(&s40).len(), 1);
        }

        #[test]
        fn unavailable_cpu_resets_low_load_sustained_timer() {
            let mut engine = AlertEngine::new(vec![AlertRule {
                id: 7,
                name: "Low Load".into(),
                enabled: true,
                kind: AlertRuleKind::LowLoadSustained {
                    max_cpu_percent: 10,
                    max_gpu_percent: None,
                    sustained_secs: 60,
                },
                severity: AlertSeverity::Info,
                only_when_away: false,
                away_threshold_secs: 0,
                cooldown_secs: 60,
                one_shot: true,
                post_action: PostAlertAction::None,
            }]);

            let s0 = AlertTelemetrySample {
                now_secs: 0,
                cpu_percent: 2,
                ..Default::default()
            };
            assert!(engine.evaluate_with_cpu_ready(&s0, true).is_empty());

            // CPU unavailable at t=30 must clear the sustained timer rather than bridging across the gap.
            let s30 = AlertTelemetrySample {
                now_secs: 30,
                cpu_percent: 100,
                ..Default::default()
            };
            assert!(engine.evaluate_with_cpu_ready(&s30, false).is_empty());

            // Recovering at t=61 must start a fresh 60s window and NOT fire immediately.
            let s61 = AlertTelemetrySample {
                now_secs: 61,
                cpu_percent: 2,
                ..Default::default()
            };
            assert!(engine.evaluate_with_cpu_ready(&s61, true).is_empty());

            let s121 = AlertTelemetrySample {
                now_secs: 121,
                cpu_percent: 2,
                ..Default::default()
            };
            assert_eq!(engine.evaluate_with_cpu_ready(&s121, true).len(), 1);
        }

        #[test]
        fn set_all_away_thresholds_preserves_process_exit_observed_state() {
            let mut engine = AlertEngine::new(vec![AlertRule {
                id: 11,
                name: "Render".into(),
                enabled: true,
                kind: AlertRuleKind::ProcessExit {
                    pid: 4242,
                    expected_create_time: Some(999),
                    process_name: "blender.exe".into(),
                },
                severity: AlertSeverity::Info,
                only_when_away: true,
                away_threshold_secs: 300,
                cooldown_secs: 60,
                one_shot: true,
                post_action: PostAlertAction::None,
            }]);
            engine.mark_process_observed_alive(11);

            // Process exits while user is still active (idle 60 < 300).
            let s1 = AlertTelemetrySample {
                now_secs: 10,
                idle_secs: 60,
                ..Default::default()
            };
            assert!(engine.evaluate(&s1).is_empty());

            // User lowers away threshold to 60s; must preserve seen_process_alive and fire!
            engine.set_all_away_thresholds(60);
            let s2 = AlertTelemetrySample {
                now_secs: 11,
                idle_secs: 60,
                ..Default::default()
            };
            assert_eq!(engine.evaluate(&s2).len(), 1);
        }

        #[test]
        fn live_idle_duration_query_succeeds() {
            let _ = query_idle_duration_ms();
        }

    #[test]
        fn dpapi_unprotect_rejects_tampered_ciphertext() {
            let secret = b"webhook bearer token secret 123";
            let mut blob = dpapi_protect(secret).expect("protect");
            let last = blob.len() - 1;
            blob[last] ^= 0x5A;
            assert!(dpapi_unprotect(&blob).is_err());
            assert!(dpapi_unprotect(b"short").is_err());
        }

        #[test]
        fn webhook_delivery_posts_to_local_http_endpoint_and_reads_status() {
            use std::io::{Read, Write};
            use std::net::TcpListener;
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let port = listener.local_addr().unwrap().port();
            let (tx, rx) = std::sync::mpsc::channel::<(String, String, String)>();
            let srv = std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 2048];
                    let mut header_end = None;
                    for _ in 0..20 {
                        let n = match stream.read(&mut chunk) {
                            Ok(n) if n > 0 => n,
                            _ => break,
                        };
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            break;
                        }
                    }
                    let he = header_end.unwrap_or(buf.len());
                    let headers = String::from_utf8_lossy(&buf[..he]).to_string();
                    let content_len = headers.lines().find_map(|l| {
                        let l_low = l.to_ascii_lowercase();
                        l_low.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())
                    }).unwrap_or(0);
                    while buf.len() < he + content_len {
                        let n = match stream.read(&mut chunk) {
                            Ok(n) if n > 0 => n,
                            _ => break,
                        };
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[he..he + content_len.min(buf.len().saturating_sub(he))]).to_string();
                    let first_line = headers.lines().next().unwrap_or("").to_owned();
                    let resp = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                    let _ = stream.write_all(resp);
                    let _ = stream.flush();
                    let _ = tx.send((first_line, headers, body));
                }
            });
            let cfg = WebhookConfig {
                preset: WebhookPreset::GenericJson,
                url: format!("http://127.0.0.1:{port}/hook?src=test"),
                bearer_token: Some("tok123".into()),
                target_id: None,
                allow_insecure_http: true,
            };
            let notif = AlertNotification {
                title: "Velt+ test".into(),
                message: "hello \"mac\"".into(),
                severity: AlertSeverity::Warning,
                timestamp_unix: 1_700_000_000,
            };
            let res = send_webhook_notification(&cfg, &notif).expect("NSURLSession POST");
            let (first_line, headers, body) = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("server got request");
            let _ = srv.join();
            assert_eq!(res.status_code, 200);
            assert!(res.succeeded);
            assert_eq!(res.response_preview, "ok");
            assert!(first_line.starts_with("POST /hook?src=test "), "{first_line}");
            assert!(headers.to_ascii_lowercase().contains("bearer tok123"), "{headers}");
            assert!(body.contains("hello \\\"mac\\\""), "{body}");
        }

        fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
            haystack.windows(needle.len()).position(|w| w == needle)
        }
}
