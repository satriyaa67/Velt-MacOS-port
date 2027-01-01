//! Keyboard mapping and native global hotkeys via Carbon HIToolbox.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]

use super::mac_ffi::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use velt_core::HotkeyConfig;
use windows::Win32::Foundation::HWND;

pub const HOTKEY_ID_TOGGLE_WINDOW: i32 = 0x564B;
pub const HOTKEY_ID_TOGGLE_PILL: i32 = 0x564C;
pub const HOTKEY_ID_MEMORY_CLEAN: i32 = 0x564D;
pub const HOTKEY_ID_HUNTER: i32 = 0x564E;
pub(crate) const TASKMGR_REPLACEMENT_HOTKEY_ID: i32 = 0x564F;

// Carbon modifier constants from MacTypes.h.
const CMD_KEY: u32 = 1 << 8;
const SHIFT_KEY: u32 = 1 << 9;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;

#[repr(C)]
#[derive(Clone, Copy)]
struct EventTypeSpec {
    eventClass: u32,
    eventKind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

#[link(name = "ApplicationServices", kind = "framework")]
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn RegisterEventHotKey(
        inHotKeyCode: u32,
        inHotKeyModifiers: u32,
        inHotKeyID: EventHotKeyID,
        inTarget: *mut c_void,
        inOptions: u32,
        outRef: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(inHotKey: *mut c_void) -> i32;
    fn InstallEventHandler(
        inTarget: *mut c_void,
        inHandler: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
        inNumTypes: u32,
        inList: *const EventTypeSpec,
        inUserData: *mut c_void,
        outRef: *mut *mut c_void,
    ) -> i32;
    fn GetApplicationEventTarget() -> *mut c_void;
    fn GetEventKind(inEvent: *const c_void) -> u32;
    fn GetEventParameter(
        inEvent: *const c_void,
        inName: u32,
        inDesiredType: u32,
        outActualType: *mut u32,
        inBufferSize: u32,
        outBufferSize: *mut u32,
        outData: *mut c_void,
    ) -> i32;
}

const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((c as u32) << 8) | d as u32
}

struct HotkeyReg {
    cfg: Option<HotkeyConfig>,
    hwnd_ptr: usize,
    ref_: usize,
}

fn registry() -> &'static Mutex<HashMap<i32, HotkeyReg>> {
    static REG: OnceLock<Mutex<HashMap<i32, HotkeyReg>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) type HotkeySink = fn(HWND, i32, Option<HotkeyConfig>);
static SINK: OnceLock<HotkeySink> = OnceLock::new();

pub(crate) fn set_hotkey_sink(f: HotkeySink) {
    let _ = SINK.set(f);
}

extern "C" fn carbon_hotkey_handler(
    _next: *mut c_void,
    event: *mut c_void,
    _user: *mut c_void,
) -> i32 {
    if event.is_null() {
        return -1;
    }
    let kind = unsafe { GetEventKind(event) };
    if kind != 5 {
        // kEventHotKeyPressed = 5; ignore released
        return -1;
    }
    let mut hkid = EventHotKeyID { signature: 0, id: 0 };
    let st = unsafe {
        GetEventParameter(
            event,
            fourcc(b'.', b'.', b'.', b'.'), // kEventParamDirectObject
            fourcc(b'h', b'k', b'i', b'd'), // typeEventHotKeyID
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>() as u32,
            std::ptr::null_mut(),
            (&mut hkid as *mut EventHotKeyID).cast(),
        )
    };
    if st != 0 {
        return st;
    }
    let key = hkid.id as i32;
    let entry = registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .map(|r| (r.hwnd_ptr, r.cfg));
    if let Some((hwnd_ptr, cfg)) = entry {
        if let Some(sink) = SINK.get() {
            sink(HWND(hwnd_ptr as *mut c_void), key, cfg);
        }
    }
    0 // noErr
}

fn ensure_carbon_handler() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| unsafe {
        let specs = [EventTypeSpec {
            eventClass: fourcc(b'k', b'e', b'y', b'b'),
            eventKind: 5, // kEventHotKeyPressed
        }];
        let mut out: *mut c_void = std::ptr::null_mut();
        let _ = InstallEventHandler(
            GetApplicationEventTarget(),
            carbon_hotkey_handler,
            specs.len() as u32,
            specs.as_ptr(),
            std::ptr::null_mut(),
            &mut out,
        );
        let _ = GetApplicationEventTarget();
    });
}

fn to_carbon_modifiers(m: u8) -> u32 {
    let mut out = 0;
    if m & HotkeyConfig::ALT != 0 {
        out |= OPTION_KEY;
    }
    if m & HotkeyConfig::CTRL != 0 {
        out |= CONTROL_KEY;
    }
    if m & HotkeyConfig::SHIFT != 0 {
        out |= SHIFT_KEY;
    }
    if m & HotkeyConfig::WIN != 0 {
        out |= CMD_KEY;
    }
    out
}

fn register_entry(
    hwnd: HWND,
    id: i32,
    keycode: u32,
    carbon_mods: u32,
    cfg: Option<HotkeyConfig>,
) -> Result<(), &'static str> {
    release_registered_hotkey(hwnd, id).ok();
    ensure_carbon_handler();
    let mut out_ref: *mut c_void = std::ptr::null_mut();
    let hkid = EventHotKeyID {
        signature: fourcc(b'v', b'e', b'l', b't'),
        id: id as u32,
    };
    let status = unsafe {
        RegisterEventHotKey(
            keycode,
            carbon_mods,
            hkid,
            GetApplicationEventTarget(),
            0,
            &mut out_ref,
        )
    };
    if status != 0 || out_ref.is_null() {
        return Err("hotkey already in use or unavailable");
    }
    registry().lock().unwrap_or_else(|e| e.into_inner()).insert(
        id,
        HotkeyReg {
            cfg,
            hwnd_ptr: hwnd.0 as usize,
            ref_: out_ref as usize,
        },
    );
    Ok(())
}

pub(crate) fn register_raw_hotkey(
    hwnd: HWND,
    id: i32,
    keycode: u32,
    carbon_mods: u32,
) -> bool {
    register_entry(hwnd, id, keycode, carbon_mods, None).is_ok()
}

pub fn register_free_hotkey(
    hwnd: HWND,
    id: i32,
    hotkey: Option<HotkeyConfig>,
) -> Result<(), &'static str> {
    let Some(cfg) = hotkey else {
        return release_registered_hotkey(hwnd, id);
    };
    let keycode = win_vk_to_mac_keycode(cfg.key()).ok_or("unsupported hotkey key")?;
    register_entry(hwnd, id, keycode as u32, to_carbon_modifiers(cfg.modifiers()), Some(cfg))
}

pub fn release_registered_hotkey(_hwnd: HWND, id: i32) -> Result<(), &'static str> {
    let entry = registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    if let Some(e) = entry {
        unsafe {
            let _ = UnregisterEventHotKey(e.ref_ as *mut c_void);
        }
    }
    Ok(())
}

pub(crate) fn set_taskmgr_replacement_hotkey(hwnd: HWND, enabled: bool) {
    const ESC_KEYCODE_MAC: u32 = 0x35; // kVK_Escape
    let exists = registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(&TASKMGR_REPLACEMENT_HOTKEY_ID);
    if enabled && !exists {
        let _ = register_entry(
            hwnd,
            TASKMGR_REPLACEMENT_HOTKEY_ID,
            ESC_KEYCODE_MAC,
            SHIFT_KEY | CONTROL_KEY,
            None,
        );
    } else if !enabled && exists {
        let _ = release_registered_hotkey(hwnd, TASKMGR_REPLACEMENT_HOTKEY_ID);
    }
}

pub fn set_global_hotkey(
    hwnd: HWND,
    id: i32,
    hotkey: Option<HotkeyConfig>,
) -> Result<(), &'static str> {
    register_free_hotkey(hwnd, id, hotkey)
}

pub fn set_memory_clean_hotkey(
    hwnd: HWND,
    hotkey: Option<HotkeyConfig>,
) -> Result<(), &'static str> {
    register_free_hotkey(hwnd, HOTKEY_ID_MEMORY_CLEAN, hotkey)
}

pub(crate) fn key_modifiers(flags: usize) -> u8 {
    let mut m = 0u8;
    if flags & (1 << 19) != 0 {
        m |= HotkeyConfig::ALT; // Option
    }
    if flags & (1 << 18) != 0 {
        m |= HotkeyConfig::CTRL; // Control
    }
    if flags & (1 << 17) != 0 {
        m |= HotkeyConfig::SHIFT; // Shift
    }
    if flags & (1 << 20) != 0 {
        m |= HotkeyConfig::WIN; // Command mapped to system/Win modifier for recording
    }
    m
}

pub(crate) fn ctrl_or_cmd_down(flags: usize) -> bool {
    flags & ((1 << 18) | (1 << 20)) != 0
}

pub(crate) fn shift_down_now() -> bool {
    unsafe {
        let flags = send_usize0(cls("NSEvent"), "modifierFlags");
        flags & (1 << 17) != 0
    }
}

pub(crate) fn win_vk_to_mac_keycode(vk: u16) -> Option<u16> {
    Some(match vk {
        0x41 => 0x00, // A
        0x53 => 0x01, // S
        0x44 => 0x02, // D
        0x46 => 0x03, // F
        0x48 => 0x04, // H
        0x47 => 0x05, // G
        0x5A => 0x06, // Z
        0x58 => 0x07, // X
        0x43 => 0x08, // C
        0x56 => 0x09, // V
        0x42 => 0x0B, // B
        0x51 => 0x0C, // Q
        0x57 => 0x0D, // W
        0x45 => 0x0E, // E
        0x52 => 0x0F, // R
        0x59 => 0x10, // Y
        0x54 => 0x11, // T
        0x31 => 0x12, // 1
        0x32 => 0x13, // 2
        0x33 => 0x14, // 3
        0x34 => 0x15, // 4
        0x36 => 0x16, // 6
        0x35 => 0x17, // 5
        0x39 => 0x19, // 9
        0x37 => 0x1A, // 7
        0x38 => 0x1C, // 8
        0x30 => 0x1D, // 0
        0x4F => 0x1F, // O
        0x55 => 0x20, // U
        0x49 => 0x22, // I
        0x50 => 0x23, // P
        0x0D => 0x24, // Return
        0x4C => 0x25, // L
        0x4A => 0x26, // J
        0x4B => 0x28, // K
        0x4E => 0x2D, // N
        0x4D => 0x2E, // M
        0x09 => 0x30, // Tab
        0x20 => 0x31, // Space
        0x08 => 0x33, // Backspace
        0x1B => 0x35, // Escape
        0x70 => 0x7A, // F1
        0x71 => 0x78, // F2
        0x72 => 0x63, // F3
        0x73 => 0x76, // F4
        0x74 => 0x60, // F5
        0x75 => 0x61, // F6
        0x76 => 0x62, // F7
        0x77 => 0x64, // F8
        0x78 => 0x65, // F9
        0x79 => 0x6D, // F10
        0x7A => 0x67, // F11
        0x7B => 0x6F, // F12
        0x24 => 0x73, // Home
        0x23 => 0x77, // End
        0x21 => 0x74, // PageUp
        0x22 => 0x79, // PageDown
        0x2E => 0x75, // Delete (forward)
        0x25 => 0x7B, // Left
        0x26 => 0x7E, // Up
        0x27 => 0x7C, // Right
        0x28 => 0x7D, // Down
        0xBC => 0x2B, // Comma
        0xBE => 0x2F, // Period
        0xBF => 0x2C, // Slash
        0xBD => 0x1B, // Minus
        0xBB => 0x18, // Equal/Plus
        0xBA => 0x29, // Semicolon
        0xC0 => 0x32, // Grave
        0xDB => 0x21, // Left bracket
        0xDD => 0x1E, // Right bracket
        0xDC => 0x2A, // Backslash
        0xDE => 0x27, // Quote
        0x10 => 0x38, // Shift
        0x11 => 0x3B, // Control
        0x12 => 0x3A, // Alt / Option
        _ => return None,
    })
}

pub(crate) fn mac_keycode_to_win_vk(code: u16) -> u16 {
    // Build reverse table from explicit forward mapping for accuracy.
    for vk in (0x08u16..=0xC0u16).chain(0xDB..=0xDE) {
        if win_vk_to_mac_keycode(vk) == Some(code) {
            return vk;
        }
    }
    0
}
