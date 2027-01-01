//! Native AppKit main window shell, window lifecycle, tray status item, menus hooks, clipboard,
//! dialogs, single-instance lock, elevated helpers, and native file dialogs.

#![allow(dead_code, non_snake_case, non_camel_case_types, non_upper_case_globals)]

use super::mac_ffi::*;
use super::input_hotkey;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_int, c_void};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use velt_core::HotkeyConfig;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_core::{Error as WinError, Result as WinResult};

pub const WM_APP: u32 = 0x8000;
pub const WM_APP_SNAPSHOT: u32 = WM_APP + 1;
pub const WM_APP_ICON_READY: u32 = WM_APP + 3;
pub const WM_APP_ACTIVATE_INSTANCE: u32 = WM_APP + 5;
pub const WM_APP_DEFERRED_INIT: u32 = WM_APP + 6;
pub const WM_APP_CHECK_UPDATE: u32 = WM_APP + 7;

// ---------- Public traits and models (verbatim contract from Windows shell) ----------

pub trait WindowHandler: 'static {
    fn on_get_object(&mut self, _hwnd: HWND, _wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
        None
    }
    fn on_create(&mut self, hwnd: HWND, dpi: u32);
    fn on_paint(&mut self, hwnd: HWND);
    fn on_resize(&mut self, hwnd: HWND, width: u32, height: u32);
    fn on_dpi_changed(&mut self, hwnd: HWND, dpi: u32);
    fn on_mouse_move(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_leave(&mut self, _hwnd: HWND) {}
    fn on_mouse_down(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_up(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_right_up(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_double_click(&mut self, hwnd: HWND, x: f32, y: f32);
    fn on_mouse_wheel(&mut self, hwnd: HWND, x: f32, y: f32, delta: f32);
    fn on_capture_lost(&mut self, _hwnd: HWND) {}
    fn on_focus_changed(&mut self, _hwnd: HWND, _focused: bool) {}
    fn on_system_theme_changed(&mut self, _hwnd: HWND) {}
    fn on_display_changed(&mut self, _hwnd: HWND) {}
    fn on_shortcut_key(&mut self, _hwnd: HWND, _vk: u16, _modifiers: u8) -> bool {
        false
    }
    fn on_memory_clean_hotkey(&mut self, _hwnd: HWND, _hotkey: HotkeyConfig) {}
    fn on_global_hotkey(&mut self, _hwnd: HWND, _id: i32, _hotkey: HotkeyConfig) {}
    fn on_hotkey_overflow(&mut self, _hwnd: HWND) {}
    fn on_key_down(&mut self, hwnd: HWND, vk: u16, ctrl: bool);
    fn on_key_up(&mut self, _hwnd: HWND, _vk: u16, _ctrl: bool) {}
    fn on_char(&mut self, hwnd: HWND, ch: char);
    fn on_timer(&mut self, hwnd: HWND);
    fn on_caret_timer(&mut self, _hwnd: HWND) {}
    fn on_files_dropped(&mut self, hwnd: HWND, paths: Vec<String>);
    fn on_snapshot_ready(&mut self, hwnd: HWND);
    fn on_icon_ready(&mut self, hwnd: HWND) {
        let _ = hwnd;
    }
    fn on_deferred_init(&mut self, hwnd: HWND) {
        let _ = hwnd;
    }
    fn on_hidden_to_tray(&mut self);
    fn on_shown_from_tray(&mut self, _hwnd: HWND) {}
    fn on_update_check_requested(&mut self, _hwnd: HWND) {}
    fn on_window_destroying(&mut self) {}
    fn on_close_requested(&mut self, _hwnd: HWND) -> bool {
        true
    }
    fn is_drag_region(&self, x: f32, y: f32) -> bool;
    fn cursor_at(&self, _x: f32, _y: f32) -> CursorKind {
        CursorKind::Arrow
    }
    fn ime_position(&self) -> Option<(f32, f32)>;
    fn tray_menu_state(&self) -> TrayMenuState {
        TrayMenuState::default()
    }
    fn on_tray_menu_cmd(&mut self, _hwnd: HWND, _cmd: TrayMenuCmd) {}
    fn on_tray_right_click(&mut self, _hwnd: HWND) {}
    fn on_tray_recreated(&mut self, _hwnd: HWND) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconStyle {
    AppIcon = 0,
    Sparkline = 1,
    Bar = 2,
    Number = 3,
}

impl TrayIconStyle {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Sparkline,
            2 => Self::Bar,
            3 => Self::Number,
            _ => Self::AppIcon,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuCmd {
    ToggleMainWindow,
    ToggleFloatingPill,
    ToggleTaskbarDisplay,
    CleanMemoryGentle,
    CleanMemoryDeep,
    FlushDns,
    ToggleTheme,
    ToggleAlwaysOnTop,
    RestartElevated,
    Exit,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TrayMenuState {
    pub pill_enabled: bool,
    pub always_on_top: bool,
    pub is_elevated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    Hand,
    IBeam,
    Cross,
    SizeWE,
    SizeNS,
}

pub struct WindowConfig {
    pub title: String,
    pub source_dpi: Option<u32>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: i32,
    pub height: i32,
    pub min_width: i32,
    pub min_height: i32,
    pub maximized: bool,
    pub start_minimized: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Velt".to_string(),
            source_dpi: None,
            x: None,
            y: None,
            width: 1240,
            height: 780,
            min_width: 720,
            min_height: 480,
            maximized: false,
            start_minimized: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowBounds {
    pub dpi: u32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub maximized: bool,
}

#[derive(Debug)]
pub enum ClipboardRead {
    Text(String),
    TooLong,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevatedHelperResult {
    Exited(u32),
    Cancelled,
    TimedOut,
    LaunchFailed(u32),
    WaitFailed(u32),
    ExitCodeFailed(u32),
}

// ---------- Shared shell state ----------

struct MainState {
    handler: RefCell<Box<dyn WindowHandler>>,
    window: id,
    view: id,
    hwnd: HWND,
    dpi: Cell<u32>,
    closing: Cell<bool>,
    destroying_notified: Cell<bool>,
    delegate_obj: id,
    status_item: id,
    tray_target: id,
    tray_image_cache: RefCell<Option<id>>,
}

static MAIN_PTR: AtomicUsize = AtomicUsize::new(0);
static ANIM_ACTIVE: AtomicBool = AtomicBool::new(false);
static CARET_ACTIVE: AtomicBool = AtomicBool::new(false);
static PAINT_PENDING: AtomicBool = AtomicBool::new(false);
static FORCE_CLOSING: AtomicBool = AtomicBool::new(false);
static SIG_ACTIVATE: AtomicBool = AtomicBool::new(false);
static SIG_CLOSE: AtomicBool = AtomicBool::new(false);
static CAPTURE_HWND: AtomicUsize = AtomicUsize::new(0);
static TRAY_THRESHOLD: AtomicU32 = AtomicU32::new(85);
static LAST_TRAY_SPARK: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static MARKED_TEXT: RefCell<HashMap<usize, String>> = RefCell::new(HashMap::new());
}

fn main_state() -> Option<&'static MainState> {
    let p = MAIN_PTR.load(Ordering::Acquire);
    if p == 0 {
        None
    } else {
        // SAFETY: MainState is heap-allocated and lives for the entire app run loop until exit.
        Some(unsafe { &*(p as *const MainState) })
    }
}

fn with_handler<F: FnOnce(&mut dyn WindowHandler) -> R, R>(f: F) -> Option<R> {
    let m = main_state()?;
    let mut h = m.handler.try_borrow_mut().ok()?;
    Some(f(&mut **h))
}

fn client_phys_size(m: &MainState) -> (u32, u32) {
    unsafe {
        let b = send_rect0(m.view, "bounds");
        let scale = scale_factor(m.window);
        (
            (b.size.width * scale).round().max(1.0) as u32,
            (b.size.height * scale).round().max(1.0) as u32,
        )
    }
}

pub(crate) fn request_main_paint() {
    if main_state().is_none() || menu_modal_active() {
        return;
    }
    if !PAINT_PENDING.swap(true, Ordering::AcqRel) {
        dispatch_main(|| {
            PAINT_PENDING.store(false, Ordering::Release);
            if menu_modal_active() {
                return;
            }
            with_main(|m| {
                // Never block on the handler RefCell: nested menu run loops can hold
                // an active borrow on m.handler (K4 BorrowMutError / abort).
                if let Ok(mut h) = m.handler.try_borrow_mut() {
                    h.on_paint(m.hwnd);
                }
            });
        });
    }
}

static MENU_MODAL_DEPTH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn set_menu_modal_active(active: bool) {
    if active {
        MENU_MODAL_DEPTH.fetch_add(1, Ordering::AcqRel);
        return;
    }
    let mut cur = MENU_MODAL_DEPTH.load(Ordering::Acquire);
    while cur > 0 {
        match MENU_MODAL_DEPTH.compare_exchange_weak(
            cur,
            cur - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(next) => cur = next,
        }
    }
}

pub(crate) fn menu_modal_active() -> bool {
    MENU_MODAL_DEPTH.load(Ordering::Acquire) != 0
}

pub(crate) fn with_main<F: FnOnce(&MainState) -> R, R>(f: F) -> Option<R> {
    main_state().map(f)
}

pub(crate) fn is_main_view(ptr: usize) -> bool {
    main_state().is_some_and(|m| m.view as usize == ptr)
}

pub(crate) fn view_point(event: id, view: id) -> CGPoint {
    unsafe {
        let p = send_point0(event, "locationInWindow");
        send_convert_point(view, p, std::ptr::null_mut())
    }
}

// ---------- Key input routing (mirrors Win32 TranslateMessage + WM_KEYDOWN order) ----------

fn handle_main_key_down(view: id, event: id) {
    let Some(m) = main_state() else { return };
    if m.hwnd.0 as *mut c_void != view as *mut c_void {
        // Still deliver keyboard events from main content view even if subclass pointer differs.
    }
    let flags = unsafe { send_usize0(event, "modifierFlags") };
    let keycode = unsafe { send_u16_0(event, "keyCode") };
    let Some(vk) = input_hotkey::mac_keycode_to_win_vk(keycode).into() else { return };
    if vk == 0 {
        // IME composed characters for unknown keycodes still go through text input below.
    }
    let mods = input_hotkey::key_modifiers(flags);
    let ctrl = input_hotkey::ctrl_or_cmd_down(flags);
    let consumed_shortcut = with_handler(|h| h.on_shortcut_key(m.hwnd, vk, mods)).unwrap_or(false);
    if consumed_shortcut {
        request_main_paint();
        return;
    }
    if vk != 0 {
        with_handler(|h| h.on_key_down(m.hwnd, vk, ctrl));
    }

    // Navigation / command keys are fully handled by on_key_down (Windows WndProc did not
    // forward Enter/Esc/arrows to WM_CHAR for text insertion because on_char ignores controls).
    if matches!(vk, 0x0D | 0x1B | 0x09 | 0x25 | 0x26 | 0x27 | 0x28 | 0x2D | 0x2E | 0x24 | 0x23 | 0x21 | 0x22 | 0x74)
        || (0x70..=0x87).contains(&vk)
    {
        request_main_paint();
        return;
    }

    if ctrl {
        // Ctrl/Cmd shortcuts (C/V/X/A/Z/F/K) handled inside on_key_down; no extra WM_CHAR.
        request_main_paint();
        return;
    }

    let composing_ime = MARKED_TEXT.with(|t| t.borrow().values().any(|s| !s.is_empty()));
    if keycode == 0x33 && !composing_ime {
        // Backspace -> WM_CHAR 0x08
        with_handler(|h| h.on_char(m.hwnd, '\u{8}'));
        request_main_paint();
        return;
    }

    // Route every remaining key event through NSTextInputContext so native IME
    // composition (Chinese/Japanese/Korean) starts from the very first keystroke (O1).
    // Committed text arrives via NSTextInputClient `insertText:replacementRange:`.
    let handled_by_input_context = unsafe {
        let ctx = send_id0(view, "inputContext");
        if !ctx.is_null() {
            // SAFETY: NSTextInputContext handleEvent: returns BOOL indicating consumption.
            send_bool1_id(ctx, "handleEvent:", event)
        } else {
            let f: unsafe extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
            f(view, sel("interpretKeyEvents:"), nsarray_with_one(event));
            true
        }
    };
    if !handled_by_input_context {
        let chars = unsafe {
            let c = send_id0(event, "characters");
            string_from_nsstring(c)
        };
        for ch in chars.chars() {
            if !ch.is_control() {
                with_handler(|h| h.on_char(m.hwnd, ch));
            }
        }
    }
    request_main_paint();
}

fn nsarray_with_one(item: id) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(cls("NSArray"), sel("arrayWithObject:"), item)
    }
}

fn handle_modifier_flags(view: id, event: id) {
    let Some(m) = main_state() else { return };
    let _ = view;
    let flags = unsafe { send_usize0(event, "modifierFlags") };
    let ctrl = flags & (NS_MOD_CONTROL | NS_MOD_COMMAND) != 0;
    with_handler(|h| h.on_key_up(m.hwnd, 0x11, ctrl)); // VK_CONTROL
}

fn mouse_pos_dip(event: id, view: id) -> (f32, f32) {
    let p = view_point(event, view);
    (p.x as f32, p.y as f32)
}

fn update_main_cursor(m: &MainState, x: f32, y: f32) {
    let kind = with_handler(|h| h.cursor_at(x, y)).unwrap_or(CursorKind::Arrow);
    unsafe {
        let cursor_cls = cls("NSCursor");
        let sel_name = match kind {
            CursorKind::Arrow => "arrowCursor",
            CursorKind::Hand => "pointingHandCursor",
            CursorKind::IBeam => "IBeamCursor",
            CursorKind::Cross => "crosshairCursor",
            CursorKind::SizeWE => "resizeLeftRightCursor",
            CursorKind::SizeNS => "resizeUpDownCursor",
        };
        let c = send_id0(cursor_cls, sel_name);
        if !c.is_null() {
            send_void0(c, "set");
        }
    }
}

// ---------- Objective-C classes for custom view, window delegate, timer target ----------

pub(crate) fn ensure_classes() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        // 0. Custom NSWindow subclass (borderless windows otherwise cannot become key)
        let win_cls = objc_allocateClassPair(cls("NSWindow"), b"VeltMacWindow\0".as_ptr().cast(), 0);
        if !win_cls.is_null() {
            add_method(win_cls, "canBecomeKeyWindow", win_can_become_key as *const c_void, b"B@:\0");
            add_method(win_cls, "canBecomeMainWindow", win_can_become_main as *const c_void, b"B@:\0");
            objc_registerClassPair(win_cls);
        }

        // 1. Custom NSView subclass
        let view_cls = objc_allocateClassPair(cls("NSView"), b"VeltMacView\0".as_ptr().cast(), 0);
        if !view_cls.is_null() {
            macro_rules! add {
                ($name:expr, $f:expr) => {
                    add_method(view_cls, $name, $f as *const c_void, b"v@:\0")
                };
            }
            add!("isFlipped", view_is_flipped as extern "C" fn(id, SEL) -> bool);
            add!("acceptsFirstResponder", view_accepts_first as extern "C" fn(id, SEL) -> bool);
            add!("drawRect:", view_draw_rect as extern "C" fn(id, SEL, CGRect));
            add!("mouseDown:", view_mouse_down as extern "C" fn(id, SEL, id));
            add!("mouseUp:", view_mouse_up as extern "C" fn(id, SEL, id));
            add!("mouseDragged:", view_mouse_drag as extern "C" fn(id, SEL, id));
            add!("mouseMoved:", view_mouse_move as extern "C" fn(id, SEL, id));
            add!("mouseEntered:", view_mouse_move as extern "C" fn(id, SEL, id));
            add!("mouseExited:", view_mouse_exit as extern "C" fn(id, SEL, id));
            add!("rightMouseDown:", view_right_down as extern "C" fn(id, SEL, id));
            add!("rightMouseUp:", view_right_up as extern "C" fn(id, SEL, id));
            add!("rightMouseDragged:", view_mouse_drag as extern "C" fn(id, SEL, id));
            add!("scrollWheel:", view_scroll as extern "C" fn(id, SEL, id));
            add!("keyDown:", view_key_down as extern "C" fn(id, SEL, id));
            add!("keyUp:", view_key_up as extern "C" fn(id, SEL, id));
            add!("flagsChanged:", view_flags_changed as extern "C" fn(id, SEL, id));
            add!("copy:", view_cmd_copy as extern "C" fn(id, SEL, id));
            add!("paste:", view_cmd_paste as extern "C" fn(id, SEL, id));
            add!("cut:", view_cmd_cut as extern "C" fn(id, SEL, id));
            add!("selectAll:", view_cmd_select_all as extern "C" fn(id, SEL, id));
            add!("draggingEntered:", view_dragging_entered as extern "C" fn(id, SEL, id) -> usize);
            add!("performDragOperation:", view_perform_drag as extern "C" fn(id, SEL, id) -> bool);
            // NSTextInputClient
            add!("insertText:replacementRange:", view_insert_text as extern "C" fn(id, SEL, id, NSRange));
            add!("setMarkedText:selectedRange:replacementRange:", view_set_marked as extern "C" fn(id, SEL, id, NSRange, NSRange));
            add!("unmarkText", view_unmark as extern "C" fn(id, SEL));
            add!("hasMarkedText", view_has_marked as extern "C" fn(id, SEL) -> bool);
            add!("markedRange", view_marked_range as extern "C" fn(id, SEL) -> NSRange);
            add!("selectedRange", view_selected_range as extern "C" fn(id, SEL) -> NSRange);
            add!("firstRectForCharacterRange:actualRange:", view_first_rect as extern "C" fn(id, SEL, NSRange, *mut NSRange) -> CGRect);
            add!("attributedSubstringForProposedRange:actualRange:", view_attr_substring as extern "C" fn(id, SEL, NSRange, *mut NSRange) -> id);
            add!("characterIndexForPoint:", view_char_index as extern "C" fn(id, SEL, CGPoint) -> usize);
            add!("validAttributesForMarkedText", view_valid_attrs as extern "C" fn(id, SEL) -> id);
            objc_registerClassPair(view_cls);
        }

        // 2. Window delegate (NSObject subclass)
        let del_cls = objc_allocateClassPair(cls("NSObject"), b"VeltMacWinDelegate\0".as_ptr().cast(), 0);
        if !del_cls.is_null() {
            add_method(del_cls, "windowShouldClose:", win_should_close as *const c_void, b"B@:@\0");
            add_method(del_cls, "applicationShouldTerminate:", app_should_terminate as *const c_void, b"q@:@@\0");
            add_method(del_cls, "applicationShouldHandleReopen:hasVisibleWindows:", app_should_handle_reopen as *const c_void, b"B@:@@B\0");
            add_method(del_cls, "windowWillClose:", win_will_close as *const c_void, b"v@:\0");
            add_method(del_cls, "windowDidResize:", win_did_resize as *const c_void, b"v@:\0");
            add_method(del_cls, "windowDidBecomeKey:", win_did_become_key as *const c_void, b"v@:\0");
            add_method(del_cls, "windowDidResignKey:", win_did_resign_key as *const c_void, b"v@:\0");
            add_method(del_cls, "windowDidChangeBackingProperties:", win_backing_changed as *const c_void, b"v@:\0");
            objc_registerClassPair(del_cls);
        }

        // 3. Timer target
        let timer_cls = objc_allocateClassPair(cls("NSObject"), b"VeltMacTimerTarget\0".as_ptr().cast(), 0);
        if !timer_cls.is_null() {
            add_method(timer_cls, "timerFired:", timer_fired as *const c_void, b"v@:\0");
            objc_registerClassPair(timer_cls);
        }

        // 4. Status item target
        let status_cls = objc_allocateClassPair(cls("NSObject"), b"VeltMacStatusTarget\0".as_ptr().cast(), 0);
        if !status_cls.is_null() {
            add_method(status_cls, "statusClicked:", status_clicked as *const c_void, b"v@:\0");
            objc_registerClassPair(status_cls);
        }
    });
}

extern "C" fn win_can_become_key(_w: id, _s: SEL) -> bool {
    true
}
extern "C" fn win_can_become_main(_w: id, _s: SEL) -> bool {
    true
}

extern "C" fn view_is_flipped(_v: id, _s: SEL) -> bool {
    true
}
extern "C" fn view_accepts_first(_v: id, _s: SEL) -> bool {
    true
}
extern "C" fn view_draw_rect(_v: id, _s: SEL, _r: CGRect) {}

extern "C" fn view_mouse_down(v: id, _s: SEL, e: id) {
    let (x, y) = mouse_pos_dip(e, v);
    // Window drag region moves window natively without invoking client buttons.
    let is_drag = with_handler(|h| h.is_drag_region(x, y)).unwrap_or(false);
    if is_drag {
        unsafe {
            let win = send_id0(v, "window");
            if send_bool1_id(win, "performWindowDragWithEvent:", e) {
                return;
            }
        }
    }
    with_handler(|h| h.on_mouse_down(m_hwnd_or(v), x, y));
    let clicks = unsafe { send_isize0(e, "clickCount") };
    if clicks >= 2 {
        with_handler(|h| h.on_mouse_double_click(m_hwnd_or(v), x, y));
    }
    update_main_cursor_if_main(v, x, y);
    request_main_paint();
    request_pill_paint_for_view(v as usize);
}

extern "C" fn view_mouse_up(v: id, _s: SEL, e: id) {
    let (x, y) = mouse_pos_dip(e, v);
    with_handler(|h| h.on_mouse_up(m_hwnd_or(v), x, y));
    if CAPTURE_HWND.swap(0, Ordering::AcqRel) != 0 {
        with_handler(|h| h.on_capture_lost(m_hwnd_or(v)));
    }
    update_main_cursor_if_main(v, x, y);
    request_main_paint();
    request_pill_paint_for_view(v as usize);
}

extern "C" fn view_mouse_drag(v: id, _s: SEL, e: id) {
    // Pill dragging handled in pill module hook.
    if crate::pill_mac::pill_handle_drag_move(v, e) {
        return;
    }
    let (x, y) = mouse_pos_dip(e, v);
    with_handler(|h| h.on_mouse_move(m_hwnd_or(v), x, y));
    request_main_paint();
    request_pill_paint_for_view(v as usize);
}

extern "C" fn view_mouse_move(v: id, _s: SEL, e: id) {
    if crate::pill_mac::pill_handle_hover(v, e) {
        return;
    }
    let (x, y) = mouse_pos_dip(e, v);
    let cx = CAPTURE_HWND.load(Ordering::Acquire);
    if cx != 0 {
        with_handler(|h| h.on_mouse_move(m_hwnd_or(v), x, y));
    } else {
        with_handler(|h| h.on_mouse_move(m_hwnd_or(v), x, y));
    }
    update_main_cursor_if_main(v, x, y);
    request_main_paint();
}

extern "C" fn view_mouse_exit(v: id, _s: SEL, _e: id) {
    if crate::pill_mac::pill_handle_leave(v) {
        return;
    }
    with_handler(|h| h.on_mouse_leave(m_hwnd_or(v)));
    request_main_paint();
}

extern "C" fn view_right_down(v: id, _s: SEL, _e: id) {
    if crate::pill_mac::pill_handle_right_click(v) {
        return;
    }
}

extern "C" fn view_right_up(v: id, _s: SEL, e: id) {
    if crate::pill_mac::is_pill_view(v as usize) {
        crate::pill_mac::pill_handle_right_up(v);
        return;
    }
    let (x, y) = mouse_pos_dip(e, v);
    with_handler(|h| h.on_mouse_right_up(m_hwnd_or(v), x, y));
    request_main_paint();
}

extern "C" fn view_scroll(v: id, _s: SEL, e: id) {
    if crate::pill_mac::is_pill_view(v as usize) {
        return;
    }
    let (x, y) = mouse_pos_dip(e, v);
    let precise = unsafe { send_bool0(e, "hasPreciseScrollingDeltas") };
    let dy = unsafe { send_f64_0(e, "scrollingDeltaY") } as f32;
    let delta = if precise { dy / 10.0 } else { dy };
    with_handler(|h| h.on_mouse_wheel(m_hwnd_or(v), x, y, delta));
    request_main_paint();
}

extern "C" fn view_key_down(v: id, _s: SEL, e: id) {
    if crate::pill_mac::is_pill_view(v as usize) {
        return;
    }
    handle_main_key_down(v, e);
}

extern "C" fn view_key_up(v: id, _s: SEL, e: id) {
    if crate::pill_mac::is_pill_view(v as usize) {
        return;
    }
    let keycode = unsafe { send_u16_0(e, "keyCode") };
    let vk = input_hotkey::mac_keycode_to_win_vk(keycode);
    let flags = unsafe { send_usize0(e, "modifierFlags") };
    let ctrl = input_hotkey::ctrl_or_cmd_down(flags);
    if vk != 0 {
        with_handler(|h| h.on_key_up(m_hwnd_or(v), vk, ctrl));
    }
}

extern "C" fn view_flags_changed(v: id, _s: SEL, e: id) {
    handle_modifier_flags(v, e);
}

extern "C" fn view_cmd_copy(_v: id, _s: SEL, _sender: id) {
    with_handler(|h| h.on_key_down(m_hwnd_global(), b'C' as u16, true));
    request_main_paint();
}
extern "C" fn view_cmd_paste(_v: id, _s: SEL, _sender: id) {
    with_handler(|h| h.on_key_down(m_hwnd_global(), b'V' as u16, true));
    request_main_paint();
}
extern "C" fn view_cmd_cut(_v: id, _s: SEL, _sender: id) {
    with_handler(|h| h.on_key_down(m_hwnd_global(), b'X' as u16, true));
    request_main_paint();
}
extern "C" fn view_cmd_select_all(_v: id, _s: SEL, _sender: id) {
    with_handler(|h| h.on_key_down(m_hwnd_global(), b'A' as u16, true));
    request_main_paint();
}

fn m_hwnd_or(v: id) -> HWND {
    if crate::pill_mac::is_pill_view(v as usize) {
        return HWND(v as *mut c_void);
    }
    main_state().map(|m| m.hwnd).unwrap_or(HWND(v as *mut c_void))
}

fn m_hwnd_global() -> HWND {
    main_state().map(|m| m.hwnd).unwrap_or(HWND(std::ptr::null_mut()))
}

fn update_main_cursor_if_main(v: id, x: f32, y: f32) {
    if is_main_view(v as usize) {
        if let Some(m) = main_state() {
            update_main_cursor(m, x, y);
        }
    }
}

fn request_pill_paint_for_view(ptr: usize) {
    if crate::pill_mac::is_pill_view(ptr) {
        crate::pill_mac::request_pill_paint(ptr);
    }
}

extern "C" fn view_dragging_entered(_v: id, _s: SEL, _sender: id) -> usize {
    1 // NSDragOperationCopy
}

extern "C" fn view_perform_drag(v: id, _s: SEL, sender: id) -> bool {
    if crate::pill_mac::is_pill_view(v as usize) {
        return false;
    }
    unsafe {
        let pb = send_id0(sender, "draggingPasteboard");
        if pb.is_null() {
            return false;
        }
        let mut paths: Vec<String> = Vec::new();
        let plist = send_id1_id(pb, "propertyListForType:", nsstring_utf8("NSFilenamesPboardType"));
        if !plist.is_null() {
            let count = send_isize0(plist, "count");
            for i in 0..count {
                let s = send_id1_id_array(plist, "objectAtIndex:", i);
                let p = string_from_nsstring(s);
                if !p.is_empty() {
                    paths.push(p);
                }
            }
        }
        if !paths.is_empty() {
            with_handler(|h| h.on_files_dropped(m_hwnd_or(v), paths));
            request_main_paint();
            return true;
        }
    }
    false
}

unsafe fn send_id1_id_array(arr: id, name: &str, idx: isize) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, isize) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(arr, sel(name), idx)
    }
}

fn extract_text_arg(obj: id) -> String {
    if obj.is_null() {
        return String::new();
    }
    unsafe {
        // If NSAttributedString, `string` returns NSString; NSString's `string` may not exist -> check respondsToSelector.
        let f: unsafe extern "C" fn(id, SEL, SEL) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        if f(obj, sel("respondsToSelector:"), sel("string")) {
            let s = send_id0(obj, "string");
            if !s.is_null() {
                return string_from_nsstring(s);
            }
        }
        string_from_nsstring(obj)
    }
}

extern "C" fn view_insert_text(v: id, _s: SEL, text: id, _range: NSRange) {
    MARKED_TEXT.with(|t| {
        t.borrow_mut().remove(&(v as usize));
    });
    let s = extract_text_arg(text);
    for ch in s.chars() {
        if !ch.is_control() {
            with_handler(|h| h.on_char(m_hwnd_or(v), ch));
        }
    }
    request_main_paint();
}

extern "C" fn view_set_marked(v: id, _s: SEL, text: id, _sel_range: NSRange, _rep: NSRange) {
    let s = extract_text_arg(text);
    MARKED_TEXT.with(|t| {
        t.borrow_mut().insert(v as usize, s);
    });
    request_main_paint();
}

extern "C" fn view_unmark(v: id, _s: SEL) {
    MARKED_TEXT.with(|t| {
        t.borrow_mut().remove(&(v as usize));
    });
}

extern "C" fn view_has_marked(v: id, _s: SEL) -> bool {
    MARKED_TEXT.with(|t| t.borrow().get(&(v as usize)).is_some_and(|s| !s.is_empty()))
}

extern "C" fn view_marked_range(v: id, _s: SEL) -> NSRange {
    MARKED_TEXT.with(|t| {
        let b = t.borrow();
        if let Some(s) = b.get(&(v as usize)).filter(|s| !s.is_empty()) {
            NSRange {
                location: 0,
                length: s.encode_utf16().count(),
            }
        } else {
            NSRange {
                location: NSNotFound(),
                length: 0,
            }
        }
    })
}

fn NSNotFound() -> usize {
    usize::MAX
}

extern "C" fn view_selected_range(_v: id, _s: SEL) -> NSRange {
    NSRange {
        location: NSNotFound(),
        length: 0,
    }
}

extern "C" fn view_first_rect(v: id, _s: SEL, _range: NSRange, actual: *mut NSRange) -> CGRect {
    let pos = with_handler(|h| h.ime_position()).flatten().unwrap_or((40.0, 40.0));
    if !actual.is_null() {
        unsafe {
            *actual = NSRange {
                location: 0,
                length: 0,
            };
        }
    }
    let win = unsafe { send_id0(v, "window") };
    if win.is_null() {
        return CGRect::default();
    }
    let local = CGRect {
        origin: CGPoint {
            x: pos.0 as f64,
            y: pos.1 as f64,
        },
        size: CGSize {
            width: 2.0,
            height: 20.0,
        },
    };
    unsafe {
        // NSView convertRect:toView:nil -> window coords; NSWindow convertRectToScreen: -> screen Cocoa.
        let f1: unsafe extern "C" fn(id, SEL, CGRect, id) -> CGRect =
            std::mem::transmute(objc_msgSend as *const ());
        let in_win = f1(v, sel("convertRect:toView:"), local, std::ptr::null_mut());
        let f2: unsafe extern "C" fn(id, SEL, CGRect) -> CGRect =
            std::mem::transmute(objc_msgSend as *const ());
        f2(win, sel("convertRectToScreen:"), in_win)
    }
}

extern "C" fn view_attr_substring(_v: id, _s: SEL, _r: NSRange, _actual: *mut NSRange) -> id {
    std::ptr::null_mut()
}

extern "C" fn view_char_index(_v: id, _s: SEL, _pt: CGPoint) -> usize {
    0
}

extern "C" fn view_valid_attrs(_v: id, _s: SEL) -> id {
    unsafe { send_id0(cls("NSArray"), "array") }
}

// ---------- Window delegate callbacks ----------

extern "C" fn app_should_terminate(_obj: id, _s: SEL, _sender: id) -> isize {
    // NSTerminateNow = 1. Explicit Quit (menu Cmd+Q, Dock Quit) always quits cleanly,
    // regardless of close-to-tray preference, and runs on_window_destroying once.
    let Some(m) = main_state() else { return 1 };
    FORCE_CLOSING.store(true, Ordering::Release);
    m.closing.set(true);
    if !m.destroying_notified.replace(true) {
        with_handler(|h| h.on_window_destroying());
    }
    1
}

extern "C" fn app_should_handle_reopen(_obj: id, _s: SEL, _app: id, has_visible: bool) -> bool {
    // Clicking the Dock icon when all windows are hidden restores the main window.
    if !has_visible {
        if let Some(m) = main_state() {
            restore_and_focus_window(m.hwnd);
        }
    }
    true
}

extern "C" fn win_should_close(_obj: id, _s: SEL, _n: id) -> bool {
    if FORCE_CLOSING.load(Ordering::Acquire) {
        return true;
    }
    let Some(m) = main_state() else { return true };
    if m.closing.get() {
        return true;
    }
    let should = with_handler(|h| h.on_close_requested(m.hwnd)).unwrap_or(false);
    if should {
        m.closing.set(true);
        true
    } else {
        false
    }
}

extern "C" fn win_will_close(_obj: id, _s: SEL, _n: id) {
    if let Some(m) = main_state() {
        if !m.destroying_notified.replace(true) {
            with_handler(|h| h.on_window_destroying());
        }
        m.closing.set(true);
        unsafe {
            send_void1_id(ns_app(), "terminate:", std::ptr::null_mut());
        }
    }
}

extern "C" fn win_did_resize(_obj: id, _s: SEL, _n: id) {
    if let Some(m) = main_state() {
        let (w, h) = client_phys_size(m);
        with_handler(|handler| handler.on_resize(m.hwnd, w, h));
        request_main_paint();
    }
}

extern "C" fn win_did_become_key(_obj: id, _s: SEL, _n: id) {
    if let Some(m) = main_state() {
        with_handler(|h| h.on_focus_changed(m.hwnd, true));
        request_main_paint();
    }
}

extern "C" fn win_did_resign_key(_obj: id, _s: SEL, _n: id) {
    if let Some(m) = main_state() {
        with_handler(|h| h.on_focus_changed(m.hwnd, false));
    }
}

extern "C" fn win_backing_changed(_obj: id, _s: SEL, _n: id) {
    if let Some(m) = main_state() {
        let dpi = screen_dpi(m.window);
        if dpi != m.dpi.replace(dpi) {
            with_handler(|h| h.on_dpi_changed(m.hwnd, dpi));
            let (w, h) = client_phys_size(m);
            with_handler(|handler| handler.on_resize(m.hwnd, w, h));
            request_main_paint();
        }
    }
}


// Optional in-process window surface capture for diagnostics (off unless VELT_LIVE_SHOT set).
// Format: "delay_ms:path;delay_ms:path2" — captures window surface to PNG at each scheduled time.
fn live_shot_tick() {
    static STATE: std::sync::OnceLock<std::sync::Mutex<Vec<(u64, String, bool)>>> = std::sync::OnceLock::new();
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    if std::env::var_os("VELT_LIVE_SHOT").is_none() {
        return;
    }
    let slots = STATE.get_or_init(|| {
        let list = std::env::var("VELT_LIVE_SHOT")
            .ok()
            .map(|spec| {
                spec.split(';')
                    .filter_map(|part| {
                        let (d, p) = part.split_once(':')?;
                        let delay = d.trim().parse::<u64>().ok()?;
                        Some((delay, p.to_string(), false))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        std::sync::Mutex::new(list)
    });
    let _ = START.get_or_init(std::time::Instant::now);
    let start = START.get().unwrap();
    let mut work: Option<(usize, String)> = None;
    if let Ok(mut guard) = slots.lock() {
        for (idx, (delay, path, done)) in guard.iter_mut().enumerate() {
            if !*done && start.elapsed().as_millis() >= u128::from(*delay) {
                *done = true;
                work = Some((idx, path.clone()));
                break;
            }
        }
    }
    let Some((_idx, path)) = work else { return };
    let Some(m) = main_state() else { return };
    unsafe extern "C" {
        fn CGImageGetWidth(image: *const c_void) -> usize;
        fn CGImageGetHeight(image: *const c_void) -> usize;
        fn CGImageDestinationCreateWithURL(url: *const c_void, uti: *const c_void, count: usize, opts: *const c_void) -> *mut c_void;
        fn CGImageDestinationAddImage(dest: *mut c_void, image: *const c_void, props: *const c_void);
        fn CGImageDestinationFinalize(dest: *mut c_void) -> bool;
        fn CFURLCreateWithFileSystemPath(allocator: *const c_void, path: *const c_void, style: usize, is_dir: bool) -> *const c_void;
        fn CFStringCreateWithCString(allocator: *const c_void, cstr: *const i8, enc: u32) -> *const c_void;
        fn CFRelease(cf: *const c_void);
        static kCFAllocatorDefault: *const c_void;
    }
    unsafe {
        let layer = send_id0(m.view, "layer");
        let img = if !layer.is_null() { send_id0(layer, "contents") } else { std::ptr::null_mut() };
        let win_f = send_rect0(m.window, "frame");
        let (cw, ch) = client_phys_size(m);
        let scale = scale_factor(m.window);
        if img.is_null() {
            eprintln!("[VELT_LIVE_SHOT] no layer CGImage yet; window_frame={:.0}x{:.0} client_px={}x{} scale={:.2}", win_f.size.width, win_f.size.height, cw, ch, scale);
            return;
        }
        let w = CGImageGetWidth(img);
        let h = CGImageGetHeight(img);
        let cpath = std::ffi::CString::new(path.as_str()).unwrap_or_default();
        let cf_path = CFStringCreateWithCString(kCFAllocatorDefault, cpath.as_ptr(), 0x0800_0100);
        let url = CFURLCreateWithFileSystemPath(kCFAllocatorDefault, cf_path, 0, false);
        let uti = CFStringCreateWithCString(kCFAllocatorDefault, b"public.png\0".as_ptr().cast(), 0x0800_0100);
        let dest = CGImageDestinationCreateWithURL(url, uti, 1, std::ptr::null());
        let ok = if !dest.is_null() {
            CGImageDestinationAddImage(dest, img, std::ptr::null());
            CGImageDestinationFinalize(dest)
        } else { false };
        for p in [dest as *const c_void, url, uti, cf_path] {
            if !p.is_null() { CFRelease(p); }
        }
        eprintln!("[VELT_LIVE_SHOT] visible={} window_pt={:.0}x{:.0} origin=({:.0},{:.0}) client_px={}x{} scale={:.2} img={}x{} saved={} -> {}",
            send_bool0(m.window, "isVisible"), win_f.size.width, win_f.size.height, win_f.origin.x, win_f.origin.y, cw, ch, scale, w, h, ok, path);
    }
}

extern "C" fn timer_fired(_obj: id, _s: SEL, timer: id) {
    // Distinguish timers by time interval or userInfo? Use single 16ms timer for anim & ticks,
    // and check 530ms cadence for caret via separate interval check.
    let interval = unsafe { send_f64_0(timer, "timeInterval") };
    if interval < 0.02 {
        // 16ms timer: global hotkey signals + animations + periodic 100ms app timer.
        drain_shell_messages();
        live_shot_tick();
        if SIG_ACTIVATE.swap(false, Ordering::AcqRel) {
            if let Some(m) = main_state() {
                restore_and_focus_window(m.hwnd);
            }
        }
        if SIG_CLOSE.swap(false, Ordering::AcqRel) {
            if let Some(m) = main_state() {
                force_close_window(m.hwnd);
            }
            return;
        }
        if !menu_modal_active() {
            if ANIM_ACTIVE.load(Ordering::Acquire) {
                with_handler(|h| h.on_timer(m_hwnd_global()));
                request_main_paint();
            } else {
                // Still run app maintenance timer at ~100ms cadence via counter below.
                static TICK_MOD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = TICK_MOD.fetch_add(1, Ordering::Relaxed);
                if n % 6 == 0 {
                    with_handler(|h| h.on_timer(m_hwnd_global()));
                    request_main_paint();
                }
            }
        }
    } else {
        if CARET_ACTIVE.load(Ordering::Acquire) && !menu_modal_active() {
            with_handler(|h| h.on_caret_timer(m_hwnd_global()));
            request_main_paint();
        }
    }
}

extern "C" fn status_clicked(_obj: id, _s: SEL, _sender: id) {
    let is_right = unsafe {
        let ev = send_id0(ns_app(), "currentEvent");
        if ev.is_null() {
            false
        } else {
            let ty = send_usize0(ev, "type");
            ty == 3 || ty == 4 || (send_usize0(ev, "modifierFlags") & NS_MOD_CONTROL != 0)
        }
    };
    if let Some(m) = main_state() {
        if is_right {
            with_handler(|h| h.on_tray_right_click(m.hwnd));
        } else {
            with_handler(|h| h.on_tray_menu_cmd(m.hwnd, TrayMenuCmd::ToggleMainWindow));
        }
    }
}

// ---------- AppKit setup and run loop ----------

unsafe fn make_menu(title: &str) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(send_id0(cls("NSMenu"), "alloc"), sel("initWithTitle:"), nsstring_utf8(title))
    }
}

unsafe fn menu_add_item(menu: id, title: &str, action: Option<&str>, key: &str) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, id, SEL, id) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            menu,
            sel("addItemWithTitle:action:keyEquivalent:"),
            nsstring_utf8(title),
            action.map_or(std::ptr::null(), |a| sel(a)),
            nsstring_utf8(key),
        )
    }
}

fn install_app_menu() {
    unsafe {
        let app = ns_app();
        if app.is_null() {
            return;
        }
        let main_menu = make_menu("Velt");
        send_void1_id(app, "setMainMenu:", main_menu);

        let app_holder = menu_add_item(main_menu, "Velt", None, "");
        let sub = make_menu("Velt");
        menu_add_item(sub, "About Velt", Some("orderFrontStandardAboutPanel:"), "");
        menu_add_item(sub, "Hide Velt", Some("hide:"), "h");
        menu_add_item(sub, "Quit Velt", Some("terminate:"), "q");
        send_void1_id(app_holder, "setSubmenu:", sub);

        let edit_holder = menu_add_item(main_menu, "Edit", None, "");
        let edit_sub = make_menu("Edit");
        menu_add_item(edit_sub, "Copy", Some("copy:"), "c");
        menu_add_item(edit_sub, "Paste", Some("paste:"), "v");
        menu_add_item(edit_sub, "Cut", Some("cut:"), "x");
        menu_add_item(edit_sub, "Select All", Some("selectAll:"), "a");
        send_void1_id(edit_holder, "setSubmenu:", edit_sub);
    }
}

fn install_status_item(m: &mut MainState) {
    unsafe {
        let bar = send_id0(cls("NSStatusBar"), "systemStatusBar");
        if bar.is_null() {
            return;
        }
        let item = send_id1_f64(bar, "statusItemWithLength:", -1.0); // NSVariableStatusItemLength
        if item.is_null() {
            return;
        }
        send_id0(item, "retain");
        let target = send_id0(send_id0(cls("VeltMacStatusTarget"), "alloc"), "init");
        send_id0(target, "retain");
        let button = send_id0(item, "button");
        if !button.is_null() {
            send_void1_id(button, "setTarget:", target);
            send_void1_id(button, "setAction:", sel("statusClicked:") as id);
            // Initial icon from app bundle or own icon.
            let icon = initial_app_icon();
            if !icon.is_null() {
                send_void1_id(button, "setImage:", icon);
                send_void0(icon, "release");
            }
        }
        m.status_item = item;
        m.tray_target = target;
    }
}

unsafe fn send_id1_f64(obj: id, name: &str, v: f64) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, f64) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), v)
    }
}

/// Returns a +1 retained NSImage of the app bundle icon (caller owns a reference).
fn initial_app_icon() -> id {
    unsafe {
        let exe = std::env::current_exe().unwrap_or_default();
        // Pass the enclosing `.app` bundle (not Contents/MacOS/Velt) so AppKit returns
        // the real bundle icon rather than the generic Unix executable icon.
        let target = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .unwrap_or(&exe);
        let path = target.to_string_lossy().into_owned();
        let ws = send_id0(cls("NSWorkspace"), "sharedWorkspace");
        let icon = send_id1_id(ws, "iconForFile:", nsstring_utf8(&path));
        if !icon.is_null() {
            let copied = send_id0(icon, "copy");
            if !copied.is_null() {
                send_void_cgsize(copied, "setSize:", CGSize { width: 18.0, height: 18.0 });
                return copied;
            }
            let retained = send_id0(icon, "retain");
            if !retained.is_null() {
                send_void_cgsize(retained, "setSize:", CGSize { width: 18.0, height: 18.0 });
            }
            return retained;
        }
        std::ptr::null_mut()
    }
}

extern "C" fn mac_signal_handler(sig: c_int) {
    match sig {
        libc::SIGUSR1 => SIG_ACTIVATE.store(true, Ordering::Release),
        libc::SIGUSR2 => SIG_CLOSE.store(true, Ordering::Release),
        _ => {}
    }
}

pub fn run_window<H: WindowHandler>(config: WindowConfig, handler: H) -> WinResult<()> {
    ensure_classes();
    input_hotkey::set_hotkey_sink(dispatch_hotkey_event);
    unsafe {
        let app = ns_app();
        if app.is_null() {
            return Err(WinError::from_hresult(windows::Win32::Foundation::E_FAIL));
        }
        send_void_isize(app, "setActivationPolicy:", 0); // Regular GUI app
        install_app_menu();
        send_void0(app, "finishLaunching");

        let style = NS_WINDOW_CLOSABLE | NS_WINDOW_MINIATURIZABLE | NS_WINDOW_RESIZABLE; // borderless bit = 0
        // Match original Win32 work-area clamping: never exceed available screen work area.
        let screen = send_id0(cls("NSScreen"), "mainScreen");
        let vf = send_rect0(screen, "visibleFrame");
        let sf = send_rect0(screen, "frame");
        let work_w = if vf.size.width > 100.0 { vf.size.width } else { 1408.0 };
        let work_h = if vf.size.height > 100.0 { vf.size.height } else { sf.size.height.max(800.0) };
        let work_top_dip = sf.size.height - (vf.origin.y + vf.size.height);
        // `get_window_bounds` saves physical pixels (`frame * scale`) with dpi = scale*96.
        // Convert source physical pixels back to Cocoa points so Retina `--bounds`
        // relaunch / takeover does not double the window size (O5).
        let src_dpi = match config.source_dpi {
            None => 96.0,
            Some(0) => {
                let sc = if screen.is_null() { 1.0 } else { send_f64_0(screen, "backingScaleFactor") };
                (sc.max(1.0) * 96.0) as f64
            }
            Some(d) => d as f64,
        };
        let px_to_pt = 96.0 / src_dpi.max(1.0);
        let min_w_pt = (config.min_width as f64).max(320.0);
        let min_h_pt = (config.min_height as f64).max(240.0);
        let w_pt = (config.width.max(1) as f64 * px_to_pt)
            .max(min_w_pt)
            .min(work_w.max(320.0));
        let h_pt = (config.height.max(1) as f64 * px_to_pt)
            .max(min_h_pt)
            .min(work_h.max(240.0));
        let (raw_x, raw_y) = if let (Some(x), Some(y)) = (config.x, config.y) {
            (x as f64 * px_to_pt, y as f64 * px_to_pt)
        } else {
            let x = vf.origin.x + ((vf.size.width - w_pt) * 0.5).max(0.0);
            let y = work_top_dip + ((work_h - h_pt) * 0.5).max(0.0);
            (x, y)
        };
        let x_pt = raw_x.clamp(vf.origin.x, (vf.origin.x + work_w - w_pt).max(vf.origin.x));
        let y_pt = raw_y.clamp(work_top_dip, (work_top_dip + work_h - h_pt).max(work_top_dip));
        let cocoa_origin = top_left_dip_to_cocoa_origin(x_pt, y_pt, w_pt, h_pt);
        let init_rect = CGRect {
            origin: cocoa_origin,
            size: CGSize {
                width: w_pt,
                height: h_pt,
            },
        };
        let win_alloc = send_id0(cls("VeltMacWindow"), "alloc");
        let win = send_init_window(win_alloc, init_rect, style, NS_BACKING_BUFFERED, false);
        if win.is_null() {
            return Err(WinError::from_hresult(windows::Win32::Foundation::E_FAIL));
        }
        send_void_bool(win, "setReleasedWhenClosed:", false);
        send_void_bool(win, "setOpaque:", false);
        send_void1_id(win, "setBackgroundColor:", color_clear());
        send_void_bool(win, "setHasShadow:", true);
        send_void1_id(win, "setTitle:", nsstring_utf8(&config.title));
        send_void_cgsize(
            win,
            "setMinSize:",
            CGSize {
                width: (config.min_width.max(320) as f64).min(w_pt),
                height: (config.min_height.max(240) as f64).min(h_pt),
            },
        );
        send_void_bool(win, "setAcceptsMouseMovedEvents:", true);

        // Custom view as contentView.
        let view_rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: w_pt,
                height: h_pt,
            },
        };
        let view = send_init_view(
            send_id0(cls("VeltMacView"), "alloc"),
            view_rect,
        );
        // NSViewWidthSizable (2) | NSViewHeightSizable (16): keep view/layer in sync with window.
        send_void_isize(view, "setAutoresizingMask:", 18);
        send_void_bool(view, "setWantsLayer:", true);
        let layer = send_id0(view, "layer");
        if !layer.is_null() {
            send_void_f64(layer, "setCornerRadius:", 10.0);
            send_void_bool(layer, "setMasksToBounds:", true);
        }
        send_void1_id(win, "setContentView:", view);

        // Tracking area for mouseMoved & mouseLeave.
        let ta = send_tracking_init(
            send_id0(cls("NSTrackingArea"), "alloc"),
            view_rect,
            0x01 | 0x02 | 0x80 | 0x200, // EnteredAndExited | MouseMoved | ActiveAlways | InVisibleRect
            view,
            std::ptr::null_mut(),
        );
        if !ta.is_null() {
            send_void1_id(view, "addTrackingArea:", ta);
            send_void0(ta, "release");
        }
        // Drag & drop file support.
        let t_arr = nsarray_of_strings(&[
            "NSFilenamesPboardType".to_owned(),
            "public.file-url".to_owned(),
        ]);
        send_void1_id(view, "registerForDraggedTypes:", t_arr);

        let delegate = send_id0(send_id0(cls("VeltMacWinDelegate"), "alloc"), "init");
        send_void1_id(win, "setDelegate:", delegate);
        send_void1_id(app, "setDelegate:", delegate);

        let dpi = screen_dpi(win);
        let mut main_box = Box::new(MainState {
            handler: RefCell::new(Box::new(handler)),
            window: win,
            view,
            hwnd: HWND(view as *mut c_void),
            dpi: Cell::new(dpi),
            closing: Cell::new(false),
            destroying_notified: Cell::new(false),
            delegate_obj: delegate,
            status_item: std::ptr::null_mut(),
            tray_target: std::ptr::null_mut(),
            tray_image_cache: RefCell::new(None),
        });
        install_status_item(&mut main_box);
        let raw = Box::into_raw(main_box);
        MAIN_PTR.store(raw as usize, Ordering::Release);

        // Signals for single-instance activation & graceful takeover.
        libc::signal(libc::SIGUSR1, mac_signal_handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGUSR2, mac_signal_handler as *const () as libc::sighandler_t);

        // 16ms UI timer + 530ms caret timer.
        let ttarget = send_id0(send_id0(cls("VeltMacTimerTarget"), "alloc"), "init");
        send_id0(ttarget, "retain");
        let f_timer: unsafe extern "C" fn(id, SEL, f64, id, SEL, id, bool) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        let _timer16 = f_timer(
            cls("NSTimer"),
            sel("scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:"),
            0.016,
            ttarget,
            sel("timerFired:"),
            std::ptr::null_mut(),
            true,
        );
        let _timer_caret = f_timer(
            cls("NSTimer"),
            sel("scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:"),
            0.53,
            ttarget,
            sel("timerFired:"),
            std::ptr::null_mut(),
            true,
        );

        // Register Task Manager replacement shortcut (Ctrl+Shift+Esc) if enabled.
        set_taskmgr_replacement_hotkey(HWND(view as *mut c_void), velt_core::is_taskmgr_replaced());

        let hwnd = HWND(view as *mut c_void);
        with_handler(|h| h.on_create(hwnd, dpi));
        let (pw, ph) = client_phys_size(&*(&*raw as &MainState));
        with_handler(|h| h.on_resize(hwnd, pw, ph));

        if config.maximized {
            send_void1_id(win, "zoom:", std::ptr::null_mut());
        }
        if config.start_minimized {
            send_void1_id(win, "orderOut:", std::ptr::null_mut());
            with_handler(|h| h.on_hidden_to_tray());
        } else {
            send_void1_id(win, "makeKeyAndOrderFront:", std::ptr::null_mut());
            send_void_bool(app, "activateIgnoringOtherApps:", true);
            send_void1_id(win, "makeFirstResponder:", view);
        }
        with_handler(|h| h.on_paint(hwnd));

        send_void0(app, "run");
        // NSApplication run returns only after terminate.
        Ok(())
    }
}

fn dispatch_hotkey_event(hwnd: HWND, id: i32, cfg: Option<HotkeyConfig>) {
    if id == input_hotkey::TASKMGR_REPLACEMENT_HOTKEY_ID {
        if let Some(m) = main_state() {
            toggle_main_window_visibility(m.hwnd);
        }
        return;
    }
    let main_hwnd = main_state().map(|m| m.hwnd).unwrap_or(hwnd);
    let Some(hk) = cfg else { return };
    if id == input_hotkey::HOTKEY_ID_MEMORY_CLEAN {
        with_handler(|h| h.on_memory_clean_hotkey(main_hwnd, hk));
    } else {
        with_handler(|h| h.on_global_hotkey(main_hwnd, id, hk));
    }
    request_main_paint();
}

pub fn set_taskmgr_replacement_hotkey(_hwnd: HWND, enabled: bool) {
    let target = main_state()
        .map(|m| m.hwnd)
        .unwrap_or_else(|| HWND(std::ptr::null_mut()));
    input_hotkey::set_taskmgr_replacement_hotkey(target, enabled);
}

pub fn init_dpi_awareness() {
    // AppKit windows are natively per-display backing-scale aware.
}

pub fn invalidate(hwnd: HWND) {
    if let Some(m) = main_state() {
        if hwnd.0.is_null() || hwnd == m.hwnd {
            request_main_paint();
            return;
        }
    }
    if crate::pill_mac::is_pill_view(hwnd.0 as usize) {
        crate::pill_mac::request_pill_paint(hwnd.0 as usize);
    }
}

pub fn set_animation_timer(_hwnd: HWND, active: bool) {
    ANIM_ACTIVE.store(active, Ordering::Release);
    if active {
        request_main_paint();
    }
}

pub fn set_caret_timer(_hwnd: HWND, active: bool) {
    CARET_ACTIVE.store(active, Ordering::Release);
}

pub fn post_snapshot_ready(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut c_void);
    dispatch_main(move || {
        if let Some(m) = main_state() {
            let target = if hwnd.0.is_null() { m.hwnd } else { hwnd };
            with_handler(|h| h.on_snapshot_ready(target));
            request_main_paint();
        }
    });
}

pub fn post_icon_ready(raw_hwnd: isize) -> bool {
    if main_state().is_none() {
        return false;
    }
    let hwnd = HWND(raw_hwnd as *mut c_void);
    dispatch_main(move || {
        if let Some(m) = main_state() {
            let target = if hwnd.0.is_null() { m.hwnd } else { hwnd };
            with_handler(|h| h.on_icon_ready(target));
            request_main_paint();
        }
    });
    true
}

pub fn post_deferred_init(raw_hwnd: isize) -> bool {
    if main_state().is_none() {
        return false;
    }
    let hwnd = HWND(raw_hwnd as *mut c_void);
    dispatch_main(move || {
        if let Some(m) = main_state() {
            let target = if hwnd.0.is_null() { m.hwnd } else { hwnd };
            with_handler(|h| h.on_deferred_init(target));
            request_main_paint();
        }
    });
    true
}

fn is_synthetic(hwnd: HWND) -> bool {
    windows::Win32::UI::WindowsAndMessaging::is_synthetic_hwnd(hwnd)
}

fn resolve_window_id(hwnd: HWND) -> id {
    if hwnd.0.is_null() {
        return main_state().map(|m| m.window).unwrap_or(std::ptr::null_mut());
    }
    if let Some(m) = main_state() {
        if hwnd == m.hwnd || hwnd.0 as id == m.window || hwnd.0 as id == m.view {
            return m.window;
        }
    }
    if is_synthetic(hwnd) {
        return std::ptr::null_mut();
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::view_window(hwnd.0 as id) }
}

pub fn hide_to_tray(hwnd: HWND) {
    if is_synthetic(hwnd) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
            );
        }
        return;
    }
    if crate::pill_mac::is_pill_view(hwnd.0 as usize) {
        crate::pill_mac::set_pill_visible(hwnd, false);
        return;
    }
    let target = main_state().map(|m| m.window).unwrap_or(std::ptr::null_mut());
    unsafe {
        if hwnd.0.is_null() || hwnd == main_state().map(|m| m.hwnd).unwrap_or(hwnd) {
            if !target.is_null() {
                send_void1_id(target, "orderOut:", std::ptr::null_mut());
            }
            with_handler(|h| h.on_hidden_to_tray());
        } else {
            let w = resolve_window_id(hwnd);
            if !w.is_null() {
                send_void1_id(w, "orderOut:", std::ptr::null_mut());
            }
        }
    }
}

pub fn restore_from_tray(hwnd: HWND) {
    restore_and_focus_window(hwnd);
}

pub fn restore_and_focus_window(hwnd: HWND) {
    if is_synthetic(hwnd) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
            );
        }
        return;
    }
    if crate::pill_mac::is_pill_view(hwnd.0 as usize) {
        crate::pill_mac::set_pill_visible(hwnd, true);
        return;
    }
    let target_win = resolve_window_id(hwnd);
    if target_win.is_null() {
        return;
    }
    unsafe {
        send_void1_id(target_win, "deminiaturize:", std::ptr::null_mut());
        send_void1_id(target_win, "makeKeyAndOrderFront:", std::ptr::null_mut());
        send_void_bool(ns_app(), "activateIgnoringOtherApps:", true);
        if let Some(m) = main_state() {
            if target_win == m.window {
                send_void1_id(m.window, "makeFirstResponder:", m.view);
            }
        }
    }
    with_handler(|h| h.on_shown_from_tray(m_hwnd_or(hwnd.0 as id)));
    request_main_paint();
}

pub fn toggle_main_window_visibility(hwnd: HWND) {
    if is_synthetic(hwnd) {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};
            let vis = IsWindowVisible(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if vis { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
        return;
    }
    let win = main_state().map(|m| m.window).unwrap_or(std::ptr::null_mut());
    unsafe {
        if win.is_null() {
            return;
        }
        let visible = send_bool0(win, "isVisible");
        let mini = send_bool0(win, "isMiniaturized");
        if visible && !mini {
            hide_to_tray(hwnd);
        } else {
            restore_and_focus_window(hwnd);
        }
    }
}

pub fn is_window_maximized(hwnd: HWND) -> bool {
    if is_synthetic(hwnd) {
        return false;
    }
    let win = resolve_window_id(hwnd);
    if win.is_null() {
        return false;
    }
    unsafe { send_bool0(win, "isZoomed") }
}

pub fn toggle_maximize_window(hwnd: HWND) {
    if is_synthetic(hwnd) {
        return;
    }
    let win = resolve_window_id(hwnd);
    if !win.is_null() {
        unsafe { send_void1_id(win, "zoom:", std::ptr::null_mut()) };
        request_main_paint();
    }
}

const FORCE_CLOSE_WPARAM: usize = 0x5055_4C53;

pub fn close_window(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(hwnd),
            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        );
    }
    dispatch_main(|| drain_shell_messages());
}

pub fn force_close_window(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(hwnd),
            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
            windows::Win32::Foundation::WPARAM(FORCE_CLOSE_WPARAM),
            windows::Win32::Foundation::LPARAM(0),
        );
    }
    dispatch_main(|| drain_shell_messages());
}

/// Delivers posted `WM_CLOSE` messages for live AppKit windows on the main thread.
/// Synthetic test HWNDs are never consumed here (matching thread-affine HWND queues).
pub(crate) fn drain_shell_messages() {
    use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_CLOSE};
    unsafe {
        loop {
            let mut msg = MSG::default();
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            if msg.message == WM_CLOSE {
                if msg.wParam.0 == FORCE_CLOSE_WPARAM {
                    if let Some(m) = main_state() {
                        if msg.hwnd == m.hwnd || msg.hwnd.0.is_null() || msg.hwnd.0 as id == m.window {
                            FORCE_CLOSING.store(true, Ordering::Release);
                            send_void0(m.window, "close");
                            continue;
                        }
                    }
                }
                if crate::pill_mac::is_pill_view(msg.hwnd.0 as usize) {
                    crate::pill_mac::set_pill_visible(msg.hwnd, false);
                    continue;
                }
                let win = resolve_window_id(msg.hwnd);
                if !win.is_null() {
                    // AppKit asks `windowShouldClose:` which runs `on_close_requested`.
                    send_void0(win, "close");
                }
            }
        }
    }
}

pub fn set_window_topmost(hwnd: HWND, topmost: bool) {
    if is_synthetic(hwnd) {
        return;
    }
    let win = resolve_window_id(hwnd);
    if !win.is_null() {
        unsafe {
            send_void_isize(win, "setLevel:", if topmost { NS_FLOATING_WINDOW_LEVEL } else { 0 });
        }
    }
}

unsafe extern "C" {
    static NSAppearanceNameAqua: *const c_void;
    static NSAppearanceNameDarkAqua: *const c_void;
}

pub fn set_window_dark_mode(hwnd: HWND, dark: bool) {
    if is_synthetic(hwnd) {
        return;
    }
    let target = resolve_window_id(hwnd);
    unsafe {
        if target.is_null() {
            return;
        }
        let name_ref = if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua };
        if !name_ref.is_null() {
            let appearance = send_id1_id(cls("NSAppearance"), "appearanceNamed:", name_ref as id);
            if !appearance.is_null() {
                send_void1_id(target, "setAppearance:", appearance);
            }
        }
    }
}

pub fn set_capture(hwnd: HWND) {
    CAPTURE_HWND.store(hwnd.0 as usize, Ordering::Release);
}

pub fn release_capture() {
    CAPTURE_HWND.store(0, Ordering::Release);
}

pub fn is_shift_down() -> bool {
    input_hotkey::shift_down_now()
}

pub fn get_window_bounds(hwnd: HWND) -> Option<WindowBounds> {
    if is_synthetic(hwnd) {
        let mut rc = windows::Win32::Foundation::RECT::default();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).ok()?;
        }
        return Some(WindowBounds {
            dpi: 96,
            x: rc.left,
            y: rc.top,
            w: rc.right - rc.left,
            h: rc.bottom - rc.top,
            maximized: false,
        });
    }
    let win = resolve_window_id(hwnd);
    if win.is_null() {
        return None;
    }
    unsafe {
        let scale = scale_factor(win);
        let r = send_rect0(win, "frame");
        let top_dip = primary_screen_height() - (r.origin.y + r.size.height);
        Some(WindowBounds {
            dpi: (scale * 96.0).round() as u32,
            x: (r.origin.x * scale).round() as i32,
            y: (top_dip * scale).round() as i32,
            w: (r.size.width * scale).round() as i32,
            h: (r.size.height * scale).round() as i32,
            maximized: send_bool0(win, "isZoomed"),
        })
    }
}

// ---------- Clipboard ----------

pub fn clipboard_sequence() -> u32 {
    unsafe {
        let pb = send_id0(cls("NSPasteboard"), "generalPasteboard");
        if pb.is_null() {
            0
        } else {
            send_isize0(pb, "changeCount").max(0) as u32
        }
    }
}

pub fn copy_to_clipboard_if_current(_hwnd: HWND, text: &str, expected: Option<u32>) -> bool {
    unsafe {
        let pb = send_id0(cls("NSPasteboard"), "generalPasteboard");
        if pb.is_null() {
            return false;
        }
        if let Some(exp) = expected {
            if send_isize0(pb, "changeCount").max(0) as u32 != exp {
                return false;
            }
        }
        send_isize0(pb, "clearContents");
        let ok = {
            let f: unsafe extern "C" fn(id, SEL, id, id) -> bool =
                std::mem::transmute(objc_msgSend as *const ());
            f(
                pb,
                sel("setString:forType:"),
                nsstring_utf8(text),
                nsstring_utf8("public.utf8-plain-text"),
            )
        };
        ok
    }
}

pub fn read_from_clipboard_checked(_hwnd: HWND) -> Option<ClipboardRead> {
    unsafe {
        let pb = send_id0(cls("NSPasteboard"), "generalPasteboard");
        if pb.is_null() {
            return None;
        }
        let s = send_id1_id(pb, "stringForType:", nsstring_utf8("public.utf8-plain-text"));
        if s.is_null() {
            return Some(ClipboardRead::Invalid);
        }
        let text = string_from_nsstring(s);
        if text.len() > 4 * 1024 * 1024 {
            return Some(ClipboardRead::TooLong);
        }
        Some(ClipboardRead::Text(text))
    }
}

// ---------- Native file dialogs, URLs and task manager ----------

fn panel_url_path(panel: id) -> Option<String> {
    unsafe {
        let url = send_id0(panel, "URL");
        if url.is_null() {
            return None;
        }
        let path = send_id0(url, "path");
        let s = string_from_nsstring(path);
        if s.is_empty() { None } else { Some(s) }
    }
}

fn run_save_panel(default_name: &str, ext: &str) -> Option<String> {
    unsafe {
        let panel = send_id0(cls("NSSavePanel"), "savePanel");
        if panel.is_null() {
            return None;
        }
        send_void1_id(panel, "setNameFieldStringValue:", nsstring_utf8(default_name));
        send_void_bool(panel, "setCanCreateDirectories:", true);
        let types = nsarray_of_strings(&[ext.to_owned()]);
        let f: unsafe extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
        f(panel, sel("setAllowedFileTypes:"), types);
        let r = send_isize0(panel, "runModal");
        if r == NS_MODAL_RESPONSE_OK {
            panel_url_path(panel)
        } else {
            None
        }
    }
}

pub fn pick_save_csv_dialog(_hwnd: HWND, default_name: &str) -> Option<String> {
    run_save_panel(default_name, "csv")
}

pub fn pick_save_json_dialog(_hwnd: HWND, default_name: &str) -> Option<String> {
    run_save_panel(default_name, "json")
}

fn run_open_panel(files: bool, dirs: bool, multi: bool, exts: Option<&[&str]>) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let panel = send_id0(cls("NSOpenPanel"), "openPanel");
        if panel.is_null() {
            return out;
        }
        send_void_bool(panel, "setCanChooseFiles:", files);
        send_void_bool(panel, "setCanChooseDirectories:", dirs);
        send_void_bool(panel, "setAllowsMultipleSelection:", multi);
        send_void_bool(panel, "setResolvesAliases:", true);
        if let Some(exts) = exts {
            let strs: Vec<String> = exts.iter().map(|s| s.to_string()).collect();
            let arr = nsarray_of_strings(&strs);
            let f: unsafe extern "C" fn(id, SEL, id) = std::mem::transmute(objc_msgSend as *const ());
            f(panel, sel("setAllowedFileTypes:"), arr);
        }
        if send_isize0(panel, "runModal") == NS_MODAL_RESPONSE_OK {
            let urls = send_id0(panel, "URLs");
            if !urls.is_null() {
                let n = send_isize0(urls, "count");
                for i in 0..n {
                    let u = send_arr_at(urls, i);
                    let path_obj = send_id0(u, "path");
                    let p = string_from_nsstring(path_obj);
                    if !p.is_empty() {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

unsafe fn send_arr_at(arr: id, idx: isize) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, isize) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(arr, sel("objectAtIndex:"), idx)
    }
}

pub fn pick_files_dialog(_hwnd: HWND) -> Vec<String> {
    run_open_panel(true, false, true, None)
}

pub fn pick_startup_file_dialog(_hwnd: HWND) -> Option<String> {
    run_open_panel(true, false, false, None).into_iter().next()
}

pub fn pick_open_json_dialog(_hwnd: HWND) -> Option<String> {
    run_open_panel(true, false, false, Some(&["json"]))
        .into_iter()
        .next()
}

pub fn pick_folder_dialog(_hwnd: HWND) -> Option<String> {
    run_open_panel(false, true, false, None).into_iter().next()
}

pub fn open_url(url: &str) -> bool {
    if url.contains('\0') || url.trim().is_empty() {
        return false;
    }
    unsafe {
        let ws = send_id0(cls("NSWorkspace"), "sharedWorkspace");
        let u = send_id1_id(cls("NSURL"), "URLWithString:", nsstring_utf8(url));
        if ws.is_null() || u.is_null() {
            return false;
        }
        send_bool1_id(ws, "openURL:", u)
    }
}

pub fn open_file_location(exe_path: &str) -> bool {
    if exe_path.is_empty() {
        return false;
    }
    unsafe {
        let ws = send_id0(cls("NSWorkspace"), "sharedWorkspace");
        let f: unsafe extern "C" fn(id, SEL, id, id) -> bool =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            ws,
            sel("selectFile:inFileViewerRootedAtPath:"),
            nsstring_utf8(exe_path),
            nsstring_utf8(""),
        )
    }
}

pub fn launch_native_taskmgr() -> bool {
    // macOS Activity Monitor is the native task manager.
    if let Some(app) = [
        "/System/Applications/Utilities/Activity Monitor.app",
        "/Applications/Utilities/Activity Monitor.app",
    ]
    .iter()
    .find(|p| Path::new(p).exists())
    {
        return std::process::Command::new("/usr/bin/open")
            .arg(app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok();
    }
    false
}

pub fn show_message_box(title: &str, text: &str, is_error: bool) {
    unsafe {
        let pool = pool_new();
        let alert = send_id0(send_id0(cls("NSAlert"), "alloc"), "init");
        if !alert.is_null() {
            send_void1_id(alert, "setMessageText:", nsstring_utf8(title));
            send_void1_id(alert, "setInformativeText:", nsstring_utf8(text));
            send_void_isize(alert, "setAlertStyle:", if is_error { 2 } else { 1 }); // critical=2, warning=1
            send_void1_id(alert, "addButtonWithTitle:", nsstring_utf8("OK"));
            send_isize0(alert, "runModal");
            send_void0(alert, "release");
        }
        pool_drain(pool);
    }
}

pub fn show_tray_notification(_hwnd: HWND, message: &str) {
    // Native Notification Center banner via osascript (reliable without bundle signing setup).
    let safe_msg: String = message.chars().take(240).collect();
    let escaped = safe_msg.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("display notification \"{escaped}\" with title \"Velt\"");
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

pub fn set_tray_cpu_alert_threshold(pct: u8) {
    TRAY_THRESHOLD.store(pct as u32, Ordering::Relaxed);
}

pub fn tray_cpu_alert_threshold() -> u8 {
    TRAY_THRESHOLD.load(Ordering::Relaxed) as u8
}

pub fn render_tray_icon_pixels(
    size: usize,
    style: TrayIconStyle,
    cpu_pct: f32,
    mem_pct: f32,
    spark_history: &[f32],
) -> Vec<u32> {
    render_tray_icon_pixels_with_threshold(size, style, cpu_pct, mem_pct, spark_history, tray_cpu_alert_threshold())
}

/// Produces packed 0xAARRGGBB pixels for the tray icon style.
pub fn render_tray_icon_pixels_with_threshold(
    size: usize,
    style: TrayIconStyle,
    cpu_pct: f32,
    _mem_pct: f32,
    spark_history: &[f32],
    cpu_alert_threshold: u8,
) -> Vec<u32> {
    let n = size.max(4);
    let mut out = vec![0x0000_0000u32; n * n];
    let accent: u32 = if cpu_pct >= cpu_alert_threshold as f32 {
        0xFFDC_5B53 // red alert
    } else {
        0xFF2F_6BFF // cobalt accent
    };
    let ink: u32 = 0xFF1F_2937;
    let bg: u32 = 0xE6FF_FFFF;
    match style {
        TrayIconStyle::AppIcon => {
            // Simple four-bar Velt badge.
            for bar in 0..4usize {
                let bh = (n as f32 * (0.30 + bar as f32 * 0.15)) as usize;
                let x0 = (n / 8) + bar * (n / 6);
                for y in (n.saturating_sub(bh))..n {
                    for x in x0..(x0 + (n / 7).max(1)).min(n) {
                        if x < n && y < n {
                            out[y * n + x] = accent;
                        }
                    }
                }
            }
            for y in 0..n {
                for x in 0..n {
                    if out[y * n + x] == 0 {
                        let dx = x as isize - (n as isize / 2);
                        let dy = y as isize - (n as isize / 2);
                        if dx * dx + dy * dy < ((n / 2) * (n / 2)) as isize {
                            out[y * n + x] = 0xFF18_2433;
                        }
                    }
                }
            }

        }
        TrayIconStyle::Bar => {
            let pct = cpu_pct.clamp(0.0, 100.0) / 100.0;
            let filled = (n as f32 * pct) as usize;
            for y in 2..n.saturating_sub(2) {
                for x in 1..n.saturating_sub(1) {
                    out[y * n + x] = if x <= filled { accent } else { bg };
                }
            }
        }
        TrayIconStyle::Sparkline => {
            for y in 1..n.saturating_sub(1) {
                for x in 1..n.saturating_sub(1) {
                    out[y * n + x] = bg;
                }
            }
            let len = spark_history.len().min(n);
            if len > 1 {
                for i in 0..len - 1 {
                    let x0 = i * (n - 1) / (len - 1);
                    let x1 = (i + 1) * (n - 1) / (len - 1);
                    let v0 = (spark_history[i] / 100.0).clamp(0.0, 1.0);
                    let v1 = (spark_history[i + 1] / 100.0).clamp(0.0, 1.0);
                    let y0 = n.saturating_sub(2).min(((1.0 - v0) * (n - 3) as f32) as usize);
                    let y1 = n.saturating_sub(2).min(((1.0 - v1) * (n - 3) as f32) as usize);
                    for x in x0..=x1 {
                        let y = y0.min(y1);
                        if x < n && y < n {
                            out[y * n + x] = accent;
                        }
                    }
                }
            } else {
                for x in 1..n.saturating_sub(1) {
                    out[(n / 2) * n + x] = accent;
                }
            }
        }
        TrayIconStyle::Number => {
            // Number style draws compact CPU glyph in update_tray_icon_metrics; bitmap uses bar.
            for y in 2..n.saturating_sub(2) {
                for x in 1..n.saturating_sub(1) {
                    out[y * n + x] = if x as f32 / n as f32 * 100.0 < cpu_pct { ink } else { bg };
                }
            }
        }
    }
    out
}

fn nsimage_from_argb_pixels(pixels: &[u32], w: usize, h: usize, point_w: f64, point_h: f64) -> id {
    unsafe {
        unsafe extern "C" {
            fn CGBitmapContextCreate(
                data: *mut c_void,
                width: usize,
                height: usize,
                bitsPerComponent: usize,
                bytesPerRow: usize,
                space: *const c_void,
                bitmapInfo: u32,
            ) -> *mut c_void;
            fn CGBitmapContextCreateImage(ctx: *const c_void) -> *mut c_void;
            fn CGBitmapContextGetData(ctx: *const c_void) -> *mut c_void;
            fn CGContextRelease(ctx: *const c_void);
            fn CGColorSpaceCreateDeviceRGB() -> *const c_void;
            fn CGColorSpaceRelease(cs: *const c_void);
            fn CGImageRelease(img: *const c_void);
        }
        // Repack 0xAARRGGBB -> premultiplied ARGB32 little (kCGImageAlphaPremultipliedFirst | 2<<12 = 8192).
        // Let CoreGraphics own the backing store (pass NULL data buffer) so the CGImage
        // never references a Rust Vec that gets freed on return (K5 UAF).
        let cs = CGColorSpaceCreateDeviceRGB();
        let ctx = CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, w * 4, cs, 2 | 8192);
        CGColorSpaceRelease(cs);
        if ctx.is_null() {
            return std::ptr::null_mut();
        }
        let data_ptr = CGBitmapContextGetData(ctx) as *mut u8;
        if data_ptr.is_null() {
            CGContextRelease(ctx);
            return std::ptr::null_mut();
        }
        let out = std::slice::from_raw_parts_mut(data_ptr, w * h * 4);
        out.fill(0);
        for (i, &p) in pixels.iter().take(w * h).enumerate() {
            let a = ((p >> 24) & 0xff) as u32;
            let r = (((p >> 16) & 0xff) * a / 255) as u8;
            let g = (((p >> 8) & 0xff) * a / 255) as u8;
            let b = ((p & 0xff) * a / 255) as u8;
            // Little-endian uint32 0xAARRGGBB -> bytes BB GG RR AA.
            out[i * 4] = b;
            out[i * 4 + 1] = g;
            out[i * 4 + 2] = r;
            out[i * 4 + 3] = a as u8;
        }
        let img = CGBitmapContextCreateImage(ctx);
        CGContextRelease(ctx);
        if img.is_null() {
            return std::ptr::null_mut();
        }
        let f: unsafe extern "C" fn(id, SEL, *mut c_void, CGSize) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        let nsimg = f(
            send_id0(cls("NSImage"), "alloc"),
            sel("initWithCGImage:size:"),
            img as *mut c_void,
            CGSize {
                width: point_w,
                height: point_h,
            },
        );
        CGImageRelease(img);
        if !nsimg.is_null() {
            // Balance alloc/init (+1); NSStatusBarButton setImage: retains what it needs.
            send_void0(nsimg, "autorelease");
        }
        nsimg
    }
}

pub fn update_tray_icon_metrics(
    _hwnd: HWND,
    cpu: Option<f32>,
    _mem_pct: f32,
    style: TrayIconStyle,
    spark_history: &[f32],
    _anomaly_count: usize,
) {
    let Some(m) = main_state() else { return };
    if m.status_item.is_null() {
        return;
    }
    unsafe {
        let button = send_id0(m.status_item, "button");
        if button.is_null() {
            return;
        }
        if matches!(style, TrayIconStyle::AppIcon) || cpu.is_none() {
            let cached_icon = m.tray_image_cache.borrow().clone();
            let icon = cached_icon.or_else(|| {
                let ic = initial_app_icon();
                if ic.is_null() {
                    None
                } else {
                    // tray_image_cache takes ownership of the +1 retain from initial_app_icon().
                    m.tray_image_cache.borrow_mut().replace(ic);
                    Some(ic)
                }
            });
            if let Some(ic) = icon {
                send_void1_id(button, "setImage:", ic);
            }
            send_void1_id(button, "setTitle:", nsstring_utf8(""));
            return;
        }
        let pct = cpu.unwrap_or(0.0).clamp(0.0, 100.0);
        if matches!(style, TrayIconStyle::Number) {
            send_void1_id(button, "setImage:", std::ptr::null_mut());
            send_void1_id(button, "setTitle:", nsstring_utf8(&format!("{:.0}%", pct)));
            return;
        }
        // Sparkline / Bar styles rendered into an NSImage.
        let w_px = 44usize;
        let h_px = 22usize;
        let px = render_tray_icon_pixels_with_threshold(w_px, style, pct, _mem_pct, spark_history, tray_cpu_alert_threshold());
        let nsimg = nsimage_from_argb_pixels(&px, w_px, h_px, 22.0, 11.0);
        if !nsimg.is_null() {
            send_void1_id(button, "setImage:", nsimg);
        }
        send_void1_id(button, "setTitle:", nsstring_utf8(&format!(" {:.0}%", pct)));
    }
}

// ---------- Single instance, activation, takeover ----------

pub struct SingleInstanceGuard {
    _file: std::fs::File,
}

fn lock_file_path() -> Option<PathBuf> {
    velt_core::app_data_dir().map(|d| d.join("velt.lock"))
}

fn acquire_lock_inner() -> std::io::Result<Option<SingleInstanceGuard>> {
    let path = lock_file_path().ok_or_else(|| std::io::Error::other("no app data dir"))?;
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    let fd = std::os::unix::io::AsRawFd::as_raw_fd(&file);
    let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock || err.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Ok(None);
        }
        return Err(err);
    }
    file.set_len(0)?;
    file.seek_std(0)?;
    write!(file, "{}", std::process::id())?;
    file.flush()?;
    Ok(Some(SingleInstanceGuard { _file: file }))
}

trait SeekFile {
    fn seek_std(&mut self, pos: u64) -> std::io::Result<()>;
}
impl SeekFile for std::fs::File {
    fn seek_std(&mut self, pos: u64) -> std::io::Result<()> {
        std::io::Seek::seek(self, std::io::SeekFrom::Start(pos)).map(|_| ())
    }
}

pub fn acquire_single_instance_checked() -> Result<Option<SingleInstanceGuard>, String> {
    acquire_lock_inner().map_err(|e| e.to_string())
}

pub fn try_acquire_single_instance() -> Option<SingleInstanceGuard> {
    acquire_lock_inner().ok().flatten()
}

fn lock_file_pid() -> Option<i32> {
    let path = lock_file_path()?;
    let s = std::fs::read_to_string(path).ok()?;
    s.trim().parse::<i32>().ok().filter(|p| *p > 1)
}

fn process_alive(pid: i32) -> bool {
    if pid <= 1 {
        return false;
    }
    unsafe {
        if libc::kill(pid, 0) == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}

pub fn activate_existing_instance() -> bool {
    if let Some(pid) = lock_file_pid() {
        if pid != std::process::id() as i32 {
            return unsafe { libc::kill(pid, libc::SIGUSR1) } == 0;
        }
    }
    false
}

pub fn close_and_wait_takeover(old_pid: u32) -> Option<SingleInstanceGuard> {
    let target = if old_pid > 0 {
        old_pid as i32
    } else {
        lock_file_pid().unwrap_or(0)
    };
    if target > 1 && target != std::process::id() as i32 {
        unsafe {
            libc::kill(target, libc::SIGUSR2);
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(2500) {
            if !process_alive(target) {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        if process_alive(target) {
            unsafe {
                libc::kill(target, libc::SIGKILL);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // Retry acquiring lock briefly.
    for _ in 0..20 {
        if let Some(g) = try_acquire_single_instance() {
            return Some(g);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

// ---------- Elevation helpers ----------

fn split_shell_args(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    for c in args.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                cur.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn shell_escape(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn run_elevated_exe_and_wait(
    _hwnd: Option<HWND>,
    exe: &Path,
    args: &str,
    timeout_ms: u32,
) -> ElevatedHelperResult {
    if unsafe { libc::geteuid() } == 0 {
        // Already root: run directly to capture exact exit code and honor timeout.
        let argv = split_shell_args(args);
        let mut child = match std::process::Command::new(exe)
            .args(&argv)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return ElevatedHelperResult::LaunchFailed(2),
        };
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) => {
                    return ElevatedHelperResult::Exited(st.code().unwrap_or(0).max(0) as u32);
                }
                Ok(None) => {
                    if start.elapsed() >= Duration::from_millis(timeout_ms.max(1000) as u64) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return ElevatedHelperResult::TimedOut;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => return ElevatedHelperResult::WaitFailed(1),
            }
        }
    }

    // Native macOS admin authorization dialog via AppleScript, with exit-code echo.
    let inner = format!(
        "{} ; printf \"\\n__VELT_RC__%d\\n\" \"$?\"",
        std::iter::once(shell_escape(&exe.to_string_lossy()))
            .chain(split_shell_args(args).iter().map(|a| shell_escape(a)))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let escaped = inner.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("do shell script \"{escaped}\" with administrator privileges");
    let mut child = match std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return ElevatedHelperResult::LaunchFailed(1),
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                if !st.success() {
                    // AppleScript error -128 = user cancelled.
                    return ElevatedHelperResult::Cancelled;
                }
                let mut out = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_string(&mut out);
                }
                if let Some(pos) = out.rfind("__VELT_RC__") {
                    let tail = &out[pos + "__VELT_RC__".len()..];
                    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
                    if let Ok(code) = digits.parse::<u32>() {
                        return ElevatedHelperResult::Exited(code);
                    }
                }
                return ElevatedHelperResult::ExitCodeFailed(1);
            }
            Ok(None) => {
                if start.elapsed() >= Duration::from_millis(timeout_ms.max(5000) as u64) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return ElevatedHelperResult::TimedOut;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => return ElevatedHelperResult::WaitFailed(1),
        }
    }
}

pub fn run_elevated_helper_and_wait(
    hwnd: Option<HWND>,
    args: &str,
    timeout_ms: u32,
) -> ElevatedHelperResult {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(_) => return ElevatedHelperResult::LaunchFailed(2),
    };
    run_elevated_exe_and_wait(hwnd, &exe, args, timeout_ms)
}

pub fn relaunch_elevated_with_args(args: &str) -> bool {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(_) => return false,
    };
    let cmd_line = std::iter::once(shell_escape(&exe.to_string_lossy()))
        .chain(split_shell_args(args).iter().map(|a| shell_escape(a)))
        .collect::<Vec<_>>()
        .join(" ");
    // Start detached as root so osascript exits immediately after authorization.
    let inner = format!("nohup {cmd_line} >/dev/null 2>&1 &");
    let script = format!(
        "do shell script \"{}\" with administrator privileges",
        inner.replace('\\', "\\\\").replace('"', "\\\"")
    );
    std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

// ---------- Window spy / native taskmgr picker ----------

pub fn begin_window_spy(hwnd: HWND) {
    if let Some(m) = main_state() {
        if hwnd == m.hwnd {
            set_capture(hwnd);
            unsafe { send_void0(m.view, "becomeFirstResponder"); }
        }
    }
    unsafe {
        let c = send_id0(cls("NSCursor"), "crosshairCursor");
        if !c.is_null() {
            send_void0(c, "set");
        }
    }
}

pub fn end_window_spy_instance_at_cursor(main_hwnd: HWND) -> Option<(u32, i64)> {
    let _ = main_hwnd;
    release_capture();
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, rel: u32) -> *const c_void;
        fn CFArrayGetCount(a: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(a: *const c_void, i: isize) -> *const c_void;
        fn CFDictionaryGetValue(d: *const c_void, k: *const c_void) -> *const c_void;
        fn CFNumberGetValue(n: *const c_void, ty: u32, out: *mut c_void) -> bool;
        fn CGRectMakeWithDictionaryRepresentation(d: *const c_void, r: *mut CGRect) -> bool;
        fn CFRelease(cf: *const c_void);
        static kCGWindowOwnerPID: *const c_void;
        static kCGWindowLayer: *const c_void;
        static kCGWindowBounds: *const c_void;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {}
    unsafe {
        let mouse = send_point0(cls("NSEvent"), "mouseLocation");
        let cg_x = mouse.x;
        let cg_y = primary_screen_height() - mouse.y;
        let list = CGWindowListCopyWindowInfo(1, 0);
        if list.is_null() {
            return None;
        }
        let n = CFArrayGetCount(list);
        let mut result = None;
        for i in 0..n {
            let dict = CFArrayGetValueAtIndex(list, i);
            if dict.is_null() { continue; }
            let pid_val = CFDictionaryGetValue(dict, kCGWindowOwnerPID);
            if pid_val.is_null() { continue; }
            let mut owner: i32 = -1;
            if !CFNumberGetValue(pid_val, 3, (&mut owner as *mut i32).cast()) { continue; }
            if owner == std::process::id() as i32 { continue; }
            let mut layer: i32 = 1;
            let lval = CFDictionaryGetValue(dict, kCGWindowLayer);
            if !lval.is_null() { let _ = CFNumberGetValue(lval, 3, (&mut layer as *mut i32).cast()); }
            if layer != 0 { continue; }
            let bounds = CFDictionaryGetValue(dict, kCGWindowBounds);
            let mut r = CGRect::default();
            if bounds.is_null() || !CGRectMakeWithDictionaryRepresentation(bounds, &mut r) { continue; }
            if cg_x >= r.origin.x && cg_x <= r.origin.x + r.size.width
                && cg_y >= r.origin.y && cg_y <= r.origin.y + r.size.height
            {
                let mut ct: libc::proc_bsdinfo = std::mem::zeroed();
                let got = libc::proc_pidinfo(owner, libc::PROC_PIDTBSDINFO, 0, (&mut ct as *mut libc::proc_bsdinfo).cast(), std::mem::size_of::<libc::proc_bsdinfo>() as i32);
                if got as usize == std::mem::size_of::<libc::proc_bsdinfo>() {
                    let ft = (((ct.pbi_start_tvsec + 11_644_473_600) * 10_000_000) + ct.pbi_start_tvusec * 10) as i64;
                    result = Some((owner as u32, ft));
                    break;
                }
            }
        }
        CFRelease(list);
        result
    }
}
