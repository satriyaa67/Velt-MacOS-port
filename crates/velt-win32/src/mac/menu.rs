//! Custom Velt-themed popup menu rendered into a native AppKit borderless panel using Velt's
//! own `PopupMenuView` (same drawing code as Windows), with hover/press highlight and modal loop.

#![allow(dead_code, non_snake_case, non_camel_case_types, non_upper_case_globals)]

use super::mac_ffi::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows_core::{BOOL, Result as WinResult};

pub trait PopupMenuHandler: 'static {
    fn on_menu_paint(&mut self, hwnd: HWND, hover: Option<(f32, f32)>, pressed: bool);
    fn on_menu_size(&mut self, hwnd: HWND, width: u32, height: u32);
    fn on_menu_dpi_changed(&mut self, hwnd: HWND, dpi: u32);
    fn hit_test_command(&self, lx: f32, ly: f32) -> Option<usize>;
}

struct MenuSession {
    handler: RefCell<Box<dyn PopupMenuHandler>>,
    window: id,
    view: id,
    hwnd: HWND,
    hover: Cell<Option<(f32, f32)>>,
    selected: Rc<Cell<Option<usize>>>,
}

thread_local! {
    static MENUS: RefCell<HashMap<usize, Rc<MenuSession>>> = RefCell::new(HashMap::new());
}

fn get_menu(ptr: usize) -> Option<Rc<MenuSession>> {
    MENUS.with(|m| m.borrow().get(&ptr).cloned())
}

fn ensure_menu_class() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        let c = objc_allocateClassPair(cls("NSView"), b"VeltMacMenuView\0".as_ptr().cast(), 0);
        if c.is_null() {
            return;
        }
        macro_rules! add {
            ($name:expr, $f:expr) => {
                add_method(c, $name, $f as *const c_void, b"v@:\0")
            };
        }
        add!("isFlipped", m_is_flipped as extern "C" fn(id, SEL) -> bool);
        add_method(
            c,
            "acceptsFirstResponder",
            m_accepts_first as *const c_void,
            b"B@:\0",
        );
        add!("drawRect:", m_draw_rect as extern "C" fn(id, SEL, CGRect));
        add_method(c, "mouseMoved:", m_mouse_move as *const c_void, b"v@:@\0");
        add_method(c, "mouseEntered:", m_mouse_move as *const c_void, b"v@:@\0");
        add_method(c, "mouseExited:", m_mouse_exit as *const c_void, b"v@:@\0");
        add_method(c, "mouseDown:", m_mouse_down as *const c_void, b"v@:@\0");
        add_method(c, "mouseDragged:", m_mouse_move as *const c_void, b"v@:@\0");
        add_method(c, "mouseUp:", m_mouse_up as *const c_void, b"v@:@\0");
        add_method(c, "rightMouseDown:", m_cancel as *const c_void, b"v@:@\0");
        add_method(c, "rightMouseUp:", m_cancel as *const c_void, b"v@:@\0");
        add_method(c, "keyDown:", m_key_down as *const c_void, b"v@:@\0");
        add_method(c, "scrollWheel:", m_scroll as *const c_void, b"v@:@\0");
        objc_registerClassPair(c);
    });
}

extern "C" fn m_accepts_first(_v: id, _s: SEL) -> bool {
    true
}

extern "C" fn m_is_flipped(_v: id, _s: SEL) -> bool {
    true
}
extern "C" fn m_draw_rect(_v: id, _s: SEL, _r: CGRect) {}

extern "C" fn m_mouse_move(v: id, _s: SEL, e: id) {
    if let Some(s) = get_menu(v as usize) {
        let p = crate::shell_mac::view_point(e, v);
        s.hover.set(Some((p.x as f32, p.y as f32)));
        let mut h = s.handler.borrow_mut();
        h.on_menu_paint(s.hwnd, s.hover.get(), false);
    }
}

extern "C" fn m_mouse_exit(v: id, _s: SEL, _e: id) {
    if let Some(s) = get_menu(v as usize) {
        s.hover.set(None);
        let mut h = s.handler.borrow_mut();
        h.on_menu_paint(s.hwnd, None, false);
    }
}

extern "C" fn m_mouse_down(v: id, _s: SEL, e: id) {
    if let Some(s) = get_menu(v as usize) {
        let p = crate::shell_mac::view_point(e, v);
        s.hover.set(Some((p.x as f32, p.y as f32)));
        let mut h = s.handler.borrow_mut();
        h.on_menu_paint(s.hwnd, s.hover.get(), true);
    }
}

extern "C" fn m_mouse_up(v: id, _s: SEL, e: id) {
    if let Some(s) = get_menu(v as usize) {
        let p = crate::shell_mac::view_point(e, v);
        let lx = p.x as f32;
        let ly = p.y as f32;
        let cmd = {
            let h = s.handler.borrow();
            h.hit_test_command(lx, ly)
        };
        if let Some(id_val) = cmd {
            s.selected.set(Some(id_val));
        } else {
            // Repaint unpressed state on non-action rows (headers/separators).
            let mut h = s.handler.borrow_mut();
            h.on_menu_paint(s.hwnd, Some((lx, ly)), false);
        }
    }
}

extern "C" fn m_cancel(v: id, _s: SEL, _e: id) {
    // Right click or outside action closes menu without selection (stored None default).
    if let Some(s) = get_menu(v as usize) {
        s.selected.set(None);
        // Signal closure via special sentinel value? Use a separate cancel marker by setting
        // selected to a sentinel value handled by loop below.
        s.selected.set(Some(usize::MAX));
    }
}

extern "C" fn m_key_down(v: id, _s: SEL, e: id) {
    let code = unsafe { send_u16_0(e, "keyCode") };
    if code == 0x35 || code == 0x4E {
        // Escape / keypad clear -> cancel
        m_cancel(v, std::ptr::null(), e);
    }
}

extern "C" fn m_scroll(_v: id, _s: SEL, _e: id) {}

pub fn show_popup_menu<H: PopupMenuHandler>(
    owner: HWND,
    logical_w: f32,
    logical_h: f32,
    prefer_above: bool,
    handler: H,
) -> Option<usize> {
    run_menu(owner, logical_w, logical_h, prefer_above, handler, false)
}

pub fn show_tray_popup_menu<H: PopupMenuHandler>(
    owner: HWND,
    logical_w: f32,
    logical_h: f32,
    handler: H,
) -> Option<usize> {
    run_menu(owner, logical_w, logical_h, false, handler, true)
}

fn run_menu<H: PopupMenuHandler>(
    owner: HWND,
    logical_w: f32,
    logical_h: f32,
    prefer_above: bool,
    handler: H,
    is_tray: bool,
) -> Option<usize> {
    ensure_menu_class();
    crate::shell_mac::ensure_classes();
    unsafe {
        let pool = pool_new();
        let w_pt = logical_w.max(120.0).round() as f64;
        let h_pt = logical_h.max(80.0).round() as f64;
        let scale = if owner.0.is_null() {
            1.0
        } else {
            let w = send_id0(owner.0 as id, "window");
            if w.is_null() { 1.0 } else { scale_factor(w) }
        };
        let dpi = (scale * 96.0).round() as u32;

        // Determine screen for placement.
        let screen = if !owner.0.is_null() {
            let w = send_id0(owner.0 as id, "window");
            if w.is_null() { send_id0(cls("NSScreen"), "mainScreen") } else { send_id0(w, "screen") }
        } else {
            send_id0(cls("NSScreen"), "mainScreen")
        };
        let screen = if screen.is_null() { send_id0(cls("NSScreen"), "mainScreen") } else { screen };

        let mouse = send_point0(cls("NSEvent"), "mouseLocation"); // Cocoa screen point
        let mut origin_x = mouse.x;
        let mut origin_y = if prefer_above { mouse.y + 4.0 } else { mouse.y - h_pt - 4.0 };

        if !screen.is_null() {
            let vf = send_rect0(screen, "visibleFrame");
            origin_x = origin_x.min((vf.origin.x + vf.size.width - w_pt - 6.0).max(vf.origin.x));
            origin_x = origin_x.max(vf.origin.x + 4.0);
            // Keep vertically inside visible frame.
            if origin_y < vf.origin.y + 4.0 {
                origin_y = (mouse.y + 4.0).min(vf.origin.y + vf.size.height - h_pt - 4.0);
            }
            if origin_y + h_pt > vf.origin.y + vf.size.height - 4.0 {
                origin_y = (vf.origin.y + vf.size.height - h_pt - 4.0).max(vf.origin.y + 4.0);
            }
        }

        let win = send_init_window(
            send_id0(cls("VeltMacWindow"), "alloc"),
            CGRect {
                origin: CGPoint { x: origin_x, y: origin_y },
                size: CGSize { width: w_pt, height: h_pt },
            },
            0, // borderless
            NS_BACKING_BUFFERED,
            false,
        );
        if win.is_null() {
            pool_drain(pool);
            return None;
        }
        send_void_bool(win, "setReleasedWhenClosed:", false);
        send_void_bool(win, "setOpaque:", false);
        send_void1_id(win, "setBackgroundColor:", color_clear());
        send_void_bool(win, "setHasShadow:", true);
        send_void_isize(win, "setLevel:", NS_POPUP_MENU_WINDOW_LEVEL);
        send_void_usize(win, "setCollectionBehavior:", NS_COLLECTION_CAN_JOIN_ALL_SPACES);

        let view = send_init_view(
            send_id0(cls("VeltMacMenuView"), "alloc"),
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: w_pt, height: h_pt },
            },
        );
        send_void_bool(view, "setWantsLayer:", true);
        let layer = send_id0(view, "layer");
        if !layer.is_null() {
            send_void_f64(layer, "setCornerRadius:", 8.0);
            send_void_bool(layer, "setMasksToBounds:", true);
        }
        send_void1_id(win, "setContentView:", view);

        let ta = send_tracking_init(
            send_id0(cls("NSTrackingArea"), "alloc"),
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize { width: w_pt, height: h_pt },
            },
            0x01 | 0x02 | 0x80 | 0x200,
            view,
            std::ptr::null_mut(),
        );
        if !ta.is_null() {
            send_void1_id(view, "addTrackingArea:", ta);
            send_void0(ta, "release");
        }

        let hwnd = HWND(view as *mut c_void);
        let selected: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        let session = Rc::new(MenuSession {
            handler: RefCell::new(Box::new(handler)),
            window: win,
            view,
            hwnd,
            hover: Cell::new(None),
            selected: Rc::clone(&selected),
        });
        MENUS.with(|m| {
            m.borrow_mut().insert(view as usize, session);
        });

        let pw = (w_pt * scale).round().max(1.0) as u32;
        let ph = (h_pt * scale).round().max(1.0) as u32;
        {
            let s = get_menu(view as usize).unwrap();
            let mut h = s.handler.borrow_mut();
            h.on_menu_dpi_changed(hwnd, dpi);
            h.on_menu_size(hwnd, pw, ph);
            h.on_menu_paint(hwnd, None, false);
        }

        send_void0(win, "orderFrontRegardless");
        // Ensure borderless menu window is key so keyDown: (Esc) reaches the menu view.
        send_void0(win, "makeKeyWindow");
        send_void1_id(win, "makeFirstResponder:", view);

        // Custom modal event loop (like Win32's menu loop):
        // pumps NSDefaultRunLoopMode events so menu view callbacks execute, and closes on outside click.
        unsafe extern "C" {
            fn CGEventSourceButtonState(state_id: u32, button: u32) -> bool;
        }
        let mode_name = nsstring_utf8("NSDefaultRunLoopMode");
        let mut prev_left_down = unsafe { CGEventSourceButtonState(1, 0) }; // kCGEventSourceStateCombinedSessionState = 1
        let start_time = Instant::now();
        let mut outside_check_grace = Instant::now() + Duration::from_millis(120);
        crate::shell_mac::set_menu_modal_active(true);

        loop {
            let result = selected.get();
            if let Some(val) = result {
                if val == usize::MAX {
                    break;
                }
                break;
            }
            if start_time.elapsed() > Duration::from_secs(45) {
                break;
            }
            unsafe {
                let runloop = send_id0(cls("NSRunLoop"), "currentRunLoop");
                let until = send_id1_f64_local(cls("NSDate"), "dateWithTimeIntervalSinceNow:", 0.016);
                let f: unsafe extern "C" fn(id, SEL, id, id) -> bool =
                    std::mem::transmute(objc_msgSend as *const ());
                f(runloop, sel("runMode:beforeDate:"), mode_name, until);
            }
            let left_down = unsafe { CGEventSourceButtonState(1, 0) };
            if left_down && !prev_left_down && Instant::now() >= outside_check_grace {
                // Left button pressed outside menu frame -> dismiss.
                unsafe {
                    let frame = send_rect0(win, "frame");
                    let mp = send_point0(cls("NSEvent"), "mouseLocation");
                    let inside = mp.x >= frame.origin.x
                        && mp.x <= frame.origin.x + frame.size.width
                        && mp.y >= frame.origin.y
                        && mp.y <= frame.origin.y + frame.size.height;
                    if !inside {
                        break;
                    }
                }
            }
            prev_left_down = left_down;
            // Break out if `selected` changed during this pump (stop immediately before next wait).
            if selected.get().is_some() {
                break;
            }
        }

        let result = match selected.get() {
            Some(usize::MAX) | None => None,
            Some(v) => Some(v),
        };
        crate::shell_mac::set_menu_modal_active(false);

        MENUS.with(|m| {
            m.borrow_mut().remove(&(view as usize));
        });
        send_void1_id(win, "orderOut:", std::ptr::null_mut());
        send_void1_id(win, "setContentView:", std::ptr::null_mut());
        send_void0(win, "close");
        send_void0(win, "release");
        pool_drain(pool);
        crate::shell_mac::request_main_paint();
        result
    }
}

unsafe fn send_id1_f64_local(obj: id, name: &str, v: f64) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, f64) -> id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, sel(name), v)
    }
}
