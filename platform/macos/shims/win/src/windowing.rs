//! Native AppKit-backed equivalents for the small Win32 window surface used by Velt's
//! shared UI and application crates.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]

use crate::ffi::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ops::{BitOr, BitOrAssign};
use windows_core::{BOOL, Error, HRESULT, PCWSTR, Result};

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HWND(pub *mut c_void);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WPARAM(pub usize);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LPARAM(pub isize);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LRESULT(pub isize);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WIN32_ERROR(pub u32);

impl WIN32_ERROR {
    pub const fn to_hresult(self) -> HRESULT {
        if self.0 == 0 {
            HRESULT(0)
        } else {
            HRESULT((0x8007_0000u32 | (self.0 & 0xffff)) as i32)
        }
    }
}

pub const ERROR_SUCCESS: WIN32_ERROR = WIN32_ERROR(0);
pub const NO_ERROR: WIN32_ERROR = WIN32_ERROR(0);
pub const ERROR_FILE_NOT_FOUND: WIN32_ERROR = WIN32_ERROR(2);
pub const ERROR_ACCESS_DENIED: WIN32_ERROR = WIN32_ERROR(5);
pub const ERROR_INVALID_HANDLE: WIN32_ERROR = WIN32_ERROR(6);
pub const ERROR_INVALID_PARAMETER: WIN32_ERROR = WIN32_ERROR(87);
pub const ERROR_ALREADY_EXISTS: WIN32_ERROR = WIN32_ERROR(183);
pub const ERROR_WAIT_NO_CHILDREN: WIN32_ERROR = WIN32_ERROR(128);
pub const ERROR_NOT_FOUND: WIN32_ERROR = WIN32_ERROR(1168);
pub const ERROR_CANCELLED: WIN32_ERROR = WIN32_ERROR(1223);
pub const ERROR_INSUFFICIENT_BUFFER: WIN32_ERROR = WIN32_ERROR(122);
pub const ERROR_NOT_ENOUGH_MEMORY: WIN32_ERROR = WIN32_ERROR(8);
pub const ERROR_INVALID_DATA: WIN32_ERROR = WIN32_ERROR(13);
pub const ERROR_NOT_SUPPORTED: WIN32_ERROR = WIN32_ERROR(50);
pub const ERROR_BROKEN_PIPE: WIN32_ERROR = WIN32_ERROR(109);
pub const ERROR_SEM_TIMEOUT: WIN32_ERROR = WIN32_ERROR(121);
pub const ERROR_OPERATION_ABORTED: WIN32_ERROR = WIN32_ERROR(995);
pub const ERROR_PIPE_BUSY: WIN32_ERROR = WIN32_ERROR(231);
pub const ERROR_TIMEOUT: WIN32_ERROR = WIN32_ERROR(1460);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WAIT_EVENT(pub u32);
pub const WAIT_TIMEOUT: WAIT_EVENT = WAIT_EVENT(258);

pub const E_FAIL: HRESULT = HRESULT(0x8000_4005u32 as i32);
pub const E_NOTIMPL: HRESULT = HRESULT(0x8000_4001u32 as i32);
pub const E_OUTOFMEMORY: HRESULT = HRESULT(0x8007_000Eu32 as i32);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WINDOW_EX_STYLE(pub u32);
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WINDOW_STYLE(pub u32);
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SHOW_WINDOW_CMD(pub i32);
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MESSAGEBOX_STYLE(pub u32);
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MESSAGEBOX_RESULT(pub i32);

impl BitOr for MESSAGEBOX_STYLE {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}
impl BitOrAssign for MESSAGEBOX_STYLE {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

pub const WS_POPUP: WINDOW_STYLE = WINDOW_STYLE(0x8000_0000);
pub const SW_HIDE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(0);
pub const SW_SHOWNORMAL: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(1);
pub const SW_SHOW: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(5);
pub const SW_MINIMIZE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(6);
pub const SW_SHOWMINNOACTIVE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(7);
pub const SW_SHOWNOACTIVATE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(4);
pub const SW_RESTORE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(9);

pub const MB_OK: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0);
pub const MB_YESNO: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(4);
pub const MB_DEFBUTTON2: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x100);
pub const MB_ICONQUESTION: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(32);
pub const MB_ICONERROR: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(16);
pub const MB_ICONINFORMATION: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(64);
pub const IDOK: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(1);
pub const IDYES: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(6);
pub const IDNO: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(7);

thread_local! {
    static TEST_WINDOWS: RefCell<HashMap<usize, id>> = RefCell::new(HashMap::new());
}

// Synthetic off-main-thread window handles never enter AppKit. They provide exact client
// dimensions and visibility to Painter's offscreen CoreGraphics bitmap targets.
const SYNTH_MIN: usize = 0x7000_0000_0000_0000;
static SYNTH_NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(SYNTH_MIN);

#[derive(Clone, Copy)]
pub(crate) struct SynthInfo {
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    pub minimized: bool,
}

fn synth_store() -> &'static std::sync::Mutex<HashMap<usize, SynthInfo>> {
    static STORE: std::sync::OnceLock<std::sync::Mutex<HashMap<usize, SynthInfo>>> = std::sync::OnceLock::new();
    STORE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

pub fn is_synthetic_hwnd(hwnd: HWND) -> bool {
    (hwnd.0 as usize) >= SYNTH_MIN
}

/// Allocates an offscreen window handle with top-left pixel geometry that never
/// touches AppKit. Used by tests and background-thread render targets.
pub fn create_synthetic_hwnd(width: i32, height: i32, x: i32, y: i32) -> HWND {
    let key = SYNTH_NEXT.fetch_add(16, std::sync::atomic::Ordering::Relaxed);
    synth_store().lock().unwrap().insert(
        key,
        SynthInfo {
            width: width.max(1),
            height: height.max(1),
            x,
            y,
            visible: false,
            minimized: false,
        },
    );
    HWND(key as *mut c_void)
}

fn responds_to(obj: id, sel_name: &[u8]) -> bool {
    if obj.is_null() {
        return false;
    }
    unsafe {
        let s = sel_registerName(sel_name.as_ptr().cast());
        let f: unsafe extern "C" fn(id, SEL, SEL) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel_registerName(b"respondsToSelector:\0".as_ptr().cast()), s)
    }
}

pub fn view_scale(view: id) -> f64 {
    if view.is_null() {
        return 1.0;
    }
    unsafe {
        let window = view_window(view);
        let scale = if !window.is_null() {
            msg0_f64(window, b"backingScaleFactor\0")
        } else {
            1.0
        };
        if scale.is_finite() && scale >= 0.5 {
            scale
        } else {
            1.0
        }
    }
}

pub fn view_window(view: id) -> id {
    if view.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        if responds_to(view, b"window\0") {
            let w = msg0_ret(view, b"window\0");
            if !w.is_null() {
                return w;
            }
        }
        view
    }
}

pub fn client_size_px(hwnd: HWND) -> (u32, u32) {
    if is_synthetic_hwnd(hwnd) {
        let s = synth_store().lock().unwrap();
        if let Some(info) = s.get(&(hwnd.0 as usize)) {
            return (info.width.max(0) as u32, info.height.max(0) as u32);
        }
        return (0, 0);
    }
    unsafe {
        if hwnd.0.is_null() {
            return (0, 0);
        }
        let w = view_window(hwnd.0 as id);
        let cv = msg0_ret(w, b"contentView\0");
        let target = if cv.is_null() { w } else { cv };
        let b = msg_rect_ret(target, b"bounds\0");
        let s = view_scale(w);
        (
            (b.size.width * s).round().max(0.0) as u32,
            (b.size.height * s).round().max(0.0) as u32,
        )
    }
}

pub unsafe fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> Result<()> {
    if rect.is_null() || hwnd.0.is_null() {
        return Err(Error::from_hresult(E_FAIL));
    }
    let (w, h) = client_size_px(hwnd);
    unsafe {
        *rect = RECT {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
    }
    Ok(())
}

pub fn window_dpi(hwnd: HWND) -> u32 {
    if is_synthetic_hwnd(hwnd) || hwnd.0.is_null() {
        return 96;
    }
    (view_scale(hwnd.0 as id) * 96.0).round() as u32
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RGN_BOX_RESULT(pub i32);

/// Region type compatible with `GetWindowRgnBox` (`SIMPLEREGION` = 2).
pub unsafe fn GetWindowRgnBox(hwnd: HWND, rect: *mut RECT) -> RGN_BOX_RESULT {
    if rect.is_null() {
        return RGN_BOX_RESULT(0);
    }
    let (w, h) = client_size_px(hwnd);
    unsafe {
        *rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    }
    RGN_BOX_RESULT(2)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const PM_REMOVE: u32 = 0x0001;
pub const PM_NOREMOVE: u32 = 0x0000;

#[derive(Clone, Copy)]
struct QueuedMsg {
    hwnd: usize,
    message: u32,
    wparam: usize,
    lparam: isize,
}

fn msg_queue() -> &'static std::sync::Mutex<Vec<QueuedMsg>> {
    static Q: std::sync::OnceLock<std::sync::Mutex<Vec<QueuedMsg>>> = std::sync::OnceLock::new();
    Q.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

pub unsafe fn PostMessageW(
    hwnd: Option<HWND>,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Result<()> {
    msg_queue().lock().unwrap().push(QueuedMsg {
        hwnd: hwnd.unwrap_or(HWND(std::ptr::null_mut())).0 as usize,
        message: msg,
        wparam: wparam.0,
        lparam: lparam.0,
    });
    Ok(())
}

pub unsafe fn PeekMessageW(
    out: *mut MSG,
    hwnd: Option<HWND>,
    filter_min: u32,
    filter_max: u32,
    remove: u32,
) -> BOOL {
    if out.is_null() {
        return BOOL(0);
    }
    let mut q = msg_queue().lock().unwrap();
    let idx = q.iter().position(|m| {
        let hwnd_ok = match hwnd {
            Some(h) if !h.0.is_null() => m.hwnd == h.0 as usize,
            // Like Win32 thread-affine HWND queues, a NULL filter only sees
            // messages for this thread's real windows (never synthetic test ones).
            _ => m.hwnd < SYNTH_MIN,
        };
        let range_ok = if filter_min == 0 && filter_max == 0 {
            true
        } else {
            (filter_min..=filter_max).contains(&m.message)
        };
        hwnd_ok && range_ok
    });
    match idx {
        Some(i) => {
            let m = if remove & PM_REMOVE != 0 {
                q.remove(i)
            } else {
                q[i]
            };
            unsafe {
                *out = MSG {
                    hwnd: HWND(m.hwnd as *mut c_void),
                    message: m.message,
                    wParam: WPARAM(m.wparam),
                    lParam: LPARAM(m.lparam),
                    time: 0,
                    pt: POINT::default(),
                };
            }
            BOOL(1)
        }
        None => BOOL(0),
    }
}

pub unsafe fn TranslateMessage(_msg: *const MSG) -> BOOL {
    BOOL(0)
}

pub unsafe fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> Result<()> {
    if is_synthetic_hwnd(hwnd) {
        if rect.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let map = synth_store().lock().unwrap();
        let info = map.get(&(hwnd.0 as usize)).ok_or_else(|| Error::from_hresult(E_FAIL))?;
        unsafe {
            *rect = RECT {
                left: info.x,
                top: info.y,
                right: info.x + info.width,
                bottom: info.y + info.height,
            };
        }
        return Ok(());
    }
    if rect.is_null() {
        return Err(Error::from_hresult(E_FAIL));
    }
    unsafe {
        let w = view_window(hwnd.0 as id);
        if w.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let f = msg_rect_ret(w, b"frame\0");
        let scale = msg0_f64(w, b"backingScaleFactor\0").max(0.5);
        let screens = msg0_ret(
            objc_getClass(b"NSScreen\0".as_ptr().cast()),
            b"screens\0",
        );
        let first_screen = if !screens.is_null() {
            let f: unsafe extern "C" fn(id, SEL, usize) -> id =
                std::mem::transmute(objc_msgSend as *const ());
            f(screens, sel_registerName(b"objectAtIndex:\0".as_ptr().cast()), 0)
        } else {
            std::ptr::null_mut()
        };
        let primary_h = if !first_screen.is_null() {
            msg_rect_ret(first_screen, b"frame\0").size.height
        } else {
            msg0_f64(w, b"screenHeightDummy\0")
        };
        let top_cocoa = f.origin.y + f.size.height;
        let left_px = (f.origin.x * scale).round() as i32;
        let top_px = ((primary_h - top_cocoa) * scale).round() as i32;
        *rect = RECT {
            left: left_px,
            top: top_px,
            right: left_px + (f.size.width * scale).round() as i32,
            bottom: top_px + (f.size.height * scale).round() as i32,
        };
        Ok(())
    }
}

pub unsafe fn IsWindowVisible(hwnd: HWND) -> BOOL {
    if is_synthetic_hwnd(hwnd) {
        return BOOL::from(synth_store().lock().unwrap().get(&(hwnd.0 as usize)).map(|i| i.visible).unwrap_or(false));
    }
    if hwnd.0.is_null() {
        return BOOL(0);
    }
    let w = unsafe { view_window(hwnd.0 as id) };
    BOOL::from(unsafe { msg0_bool(w, b"isVisible\0") || msg0_bool(w, b"isMiniaturized\0") })
}

pub unsafe fn IsIconic(hwnd: HWND) -> BOOL {
    if is_synthetic_hwnd(hwnd) {
        return BOOL::from(
            synth_store()
                .lock()
                .unwrap()
                .get(&(hwnd.0 as usize))
                .map(|i| i.minimized)
                .unwrap_or(false),
        );
    }
    if hwnd.0.is_null() {
        return BOOL(0);
    }
    let w = unsafe { view_window(hwnd.0 as id) };
    BOOL::from(unsafe { msg0_bool(w, b"isMiniaturized\0") })
}

pub unsafe fn ShowWindow(hwnd: HWND, cmd: SHOW_WINDOW_CMD) -> BOOL {
    if is_synthetic_hwnd(hwnd) {
        if let Some(info) = synth_store().lock().unwrap().get_mut(&(hwnd.0 as usize)) {
            // Match Win32 WS_VISIBLE / WS_MINIMIZE semantics.
            match cmd.0 {
                0 => info.visible = false,                                  // SW_HIDE
                6 | 7 => { info.visible = true; info.minimized = true; }     // SW_MINIMIZE / SW_SHOWMINNOACTIVE
                9 => { info.visible = true; info.minimized = false; }        // SW_RESTORE
                _ => { info.visible = true; info.minimized = false; }        // SW_SHOW / SHOWNORMAL / SHOWNOACTIVATE
            }
        }
        return BOOL(1);
    }
    if hwnd.0.is_null() {
        return BOOL(0);
    }
    unsafe {
        let w = view_window(hwnd.0 as id);
        match cmd.0 {
            0 => msg_id_arg(w, b"orderOut:\0", std::ptr::null_mut()),
            6 | 7 => {
                msg_id_arg(w, b"miniaturize:\0", std::ptr::null_mut());
            }
            9 => msg_id_arg(w, b"deminiaturize:\0", std::ptr::null_mut()),
            _ => {
                msg_id_arg(w, b"deminiaturize:\0", std::ptr::null_mut());
                msg_id_arg(w, b"orderFront:\0", std::ptr::null_mut());
            }
        }
    }
    BOOL(1)
}

pub trait WindowTitleParam {
    fn title_pcwstr(&self) -> PCWSTR;
}
impl WindowTitleParam for PCWSTR {
    fn title_pcwstr(&self) -> PCWSTR { *self }
}
impl WindowTitleParam for Option<PCWSTR> {
    fn title_pcwstr(&self) -> PCWSTR { self.unwrap_or_else(PCWSTR::null) }
}

pub unsafe fn CreateWindowExW(
    _exstyle: WINDOW_EX_STYLE,
    _classname: PCWSTR,
    title: impl WindowTitleParam,
    _style: WINDOW_STYLE,
    _x: i32,
    _y: i32,
    width: i32,
    height: i32,
    _parent: Option<HWND>,
    _menu: Option<isize>,
    _instance: Option<isize>,
    _param: Option<*const c_void>,
) -> Result<HWND> {
    let _ = title.title_pcwstr();
    let is_main = unsafe { libc_pthread_main_np() == 1 };
    if !is_main {
        return Ok(create_synthetic_hwnd(width, height, 0, 0));
    }
    unsafe {
        let pool = autorelease_pool_new();
        let app_cls = objc_getClass(b"NSApplication\0".as_ptr().cast());
        let app = msg0_ret(app_cls, b"sharedApplication\0");
        msg_isize_arg(app, b"setActivationPolicy:\0", 1); // accessory, no Dock icon for tests
        let cls = objc_getClass(b"NSWindow\0".as_ptr().cast());
        let win_alloc = msg0_ret(cls, b"alloc\0");
        let f: unsafe extern "C" fn(id, SEL, CGRect, usize, usize, bool) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        let rect = CGRect {
            origin: CGPoint { x: -10000.0, y: -10000.0 },
            size: CGSize {
                width: width.max(1) as f64,
                height: height.max(1) as f64,
            },
        };
        let win = f(
            win_alloc,
            sel_registerName(b"initWithContentRect:styleMask:backing:defer:\0".as_ptr().cast()),
            rect,
            0, // borderless
            2, // NSBackingStoreBuffered
            false,
        );
        if win.is_null() {
            autorelease_pool_drain(pool);
            return Err(Error::from_hresult(E_FAIL));
        }
        let view = msg0_ret(win, b"contentView\0");
        msg_bool_arg(view, b"setWantsLayer:\0", true);
        TEST_WINDOWS.with(|m| {
            m.borrow_mut().insert(view as usize, win);
        });
        autorelease_pool_drain(pool);
        Ok(HWND(view as *mut c_void))
    }
}

pub unsafe fn DestroyWindow(hwnd: HWND) -> Result<()> {
    msg_queue().lock().unwrap().retain(|m| m.hwnd != hwnd.0 as usize);
    if is_synthetic_hwnd(hwnd) {
        synth_store().lock().unwrap().remove(&(hwnd.0 as usize));
        return Ok(());
    }
    let win = TEST_WINDOWS.with(|m| m.borrow_mut().remove(&(hwnd.0 as usize)));
    if let Some(win) = win {
        unsafe {
            // Avoid AppKit `close` auto-releasing before our explicit `release`.
            msg_bool_arg(win, b"setReleasedWhenClosed:\0", false);
            msg0_void(win, b"close\0");
            msg0_void(win, b"release\0");
        }
    }
    Ok(())
}

pub unsafe fn MessageBoxW(
    _hwnd: Option<HWND>,
    text: PCWSTR,
    caption: PCWSTR,
    u_type: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
    unsafe {
        let pool = autorelease_pool_new();
        let cls = objc_getClass(b"NSAlert\0".as_ptr().cast());
        let alert = msg0_ret(msg0_ret(cls, b"alloc\0"), b"init\0");
        let title = string_from_pcwstr(caption);
        let body = string_from_pcwstr(text);
        msg_id_arg(alert, b"setMessageText:\0", nsstring(&title));
        msg_id_arg(alert, b"setInformativeText:\0", nsstring(&body));
        if u_type.0 & MB_YESNO.0 != 0 {
            msg_id_arg(alert, b"addButtonWithTitle:\0", nsstring("Yes"));
            msg_id_arg(alert, b"addButtonWithTitle:\0", nsstring("No"));
            let f: unsafe extern "C" fn(id, SEL) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let r = f(alert, sel_registerName(b"runModal\0".as_ptr().cast()));
            msg0_void(alert, b"release\0");
            autorelease_pool_drain(pool);
            return if r == 1000 { IDYES } else { IDNO };
        }
        msg_id_arg(alert, b"addButtonWithTitle:\0", nsstring("OK"));
        msg0_ret(alert, b"runModal\0");
        msg0_void(alert, b"release\0");
        autorelease_pool_drain(pool);
        IDOK
    }
}

fn string_from_pcwstr(p: PCWSTR) -> String {
    unsafe { p.to_string().unwrap_or_default() }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SET_WINDOW_POS_FLAGS(pub u32);
impl BitOr for SET_WINDOW_POS_FLAGS {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self { Self(self.0 | rhs.0) }
}
pub const SWP_NOSIZE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(1);
pub const SWP_NOMOVE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(2);
pub const SWP_NOZORDER: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(4);
pub const SWP_NOACTIVATE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(16);
pub const HWND_TOPMOST: Option<HWND> = None;

pub unsafe fn SetWindowPos(
    hwnd: HWND,
    _insert_after: Option<HWND>,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: SET_WINDOW_POS_FLAGS,
) -> Result<()> {
    if is_synthetic_hwnd(hwnd) {
        let mut map = synth_store().lock().unwrap();
        let info = map.get_mut(&(hwnd.0 as usize)).ok_or_else(|| Error::from_hresult(E_FAIL))?;
        if flags.0 & SWP_NOMOVE.0 == 0 { info.x = x; info.y = y; }
        if flags.0 & SWP_NOSIZE.0 == 0 { info.width = cx.max(1); info.height = cy.max(1); }
        return Ok(());
    }
    if hwnd.0.is_null() {
        return Err(Error::from_hresult(E_FAIL));
    }
    unsafe {
        let w = view_window(hwnd.0 as id);
        let mut frame = msg_rect_ret(w, b"frame\0");
        let scale = view_scale(hwnd.0 as id);
        let screens = msg0_ret(
            objc_getClass(b"NSScreen\0".as_ptr().cast()),
            b"screens\0",
        );
        let first = if !screens.is_null() {
            let f: unsafe extern "C" fn(id, SEL, usize) -> id =
                std::mem::transmute(objc_msgSend as *const ());
            f(screens, sel_registerName(b"objectAtIndex:\0".as_ptr().cast()), 0)
        } else {
            std::ptr::null_mut()
        };
        let primary_h = if !first.is_null() { msg_rect_ret(first, b"frame\0").size.height } else { 1080.0 };
        if flags.0 & SWP_NOMOVE.0 == 0 {
            frame.origin.x = x as f64 / scale;
            frame.origin.y = primary_h - (y as f64 / scale) - frame.size.height;
        }
        if flags.0 & SWP_NOSIZE.0 == 0 {
            let nw = cx.max(1) as f64 / scale;
            let nh = cy.max(1) as f64 / scale;
            frame.origin.y -= nh - frame.size.height;
            frame.size.width = nw;
            frame.size.height = nh;
        }
        let f: unsafe extern "C" fn(id, SEL, CGRect, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        f(w, sel_registerName(b"setFrame:display:\0".as_ptr().cast()), frame, true);
    }
    Ok(())
}

fn libc_pthread_main_np() -> std::ffi::c_int {
    unsafe { pthread_main_np() }
}
unsafe extern "C" {
    fn pthread_main_np() -> std::ffi::c_int;
}
