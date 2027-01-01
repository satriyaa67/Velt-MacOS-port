//! Floating overlay pills and Dock/menu-bar telemetry widgets on native AppKit borderless windows.
//! Coordinates exchanged with `VeltApp` for these functions are physical screen pixels (top-left),
//! matching the original Win32 shell.

#![allow(dead_code, non_snake_case, non_camel_case_types, non_upper_case_globals)]

use super::mac_ffi::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, RECT};
use windows_core::{Error as WinError, Result as WinResult};

const SNAP_THRESHOLD_DIP: i32 = 18;
const TASKBAR_GAP: i32 = 8;
const ABE_LEFT: u32 = 0;
const ABE_TOP: u32 = 1;
const ABE_RIGHT: u32 = 2;
const ABE_BOTTOM: u32 = 3;

pub trait PillHandler: 'static {
    fn on_pill_paint(&mut self, hwnd: HWND);
    fn on_pill_size(&mut self, _hwnd: HWND, _width: u32, _height: u32) {}
    fn on_pill_dpi_changed(&mut self, hwnd: HWND, dpi: u32);
    fn on_pill_double_click(&mut self);
    fn on_pill_moved(&mut self, x: i32, y: i32);
    fn on_pill_right_click(&mut self, hwnd: HWND);
    fn on_pill_hover(&mut self, _hwnd: HWND, _lx: f32, _ly: f32) {}
    fn on_pill_mouse_leave(&mut self, _hwnd: HWND) {}
    fn on_pill_quick_action(&mut self, _lx: f32, _ly: f32) -> bool {
        false
    }
    fn is_pill_locked(&self) -> bool;
    fn pill_input_blocked(&self) -> bool {
        false
    }
    fn pill_snap_edge(&self) -> bool {
        true
    }
    fn on_pill_workarea_changed(&mut self, _hwnd: HWND) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarDockSide {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarEdge {
    Left,
    Top,
    Right,
    #[default]
    Bottom,
}

impl TaskbarEdge {
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub const fn from_appbar_edge(edge: u32) -> Self {
        match edge {
            ABE_LEFT => Self::Left,
            ABE_TOP => Self::Top,
            ABE_RIGHT => Self::Right,
            ABE_BOTTOM => Self::Bottom,
            _ => Self::Bottom,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskbarGeometry {
    pub tray_rect: RECT,
    pub notify_rect: RECT,
    pub occupied_intervals: std::sync::Arc<[Range<i32>]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarDockLayout {
    Single {
        rect: (i32, i32, i32, i32),
    },
    Split {
        left: (i32, i32, i32, i32),
        right: (i32, i32, i32, i32),
    },
}

// ---------- Original pure taskbar layout math (verbatim) ----------

pub fn compute_taskbar_dock_layout(
    geom: &TaskbarGeometry,
    full_w: i32,
    full_h: i32,
    split_sizes: Option<((i32, i32), (i32, i32))>,
    preferred_side: TaskbarDockSide,
) -> Option<TaskbarDockLayout> {
    let tray_w = geom.tray_rect.right - geom.tray_rect.left;
    let tray_h = geom.tray_rect.bottom - geom.tray_rect.top;
    if tray_w <= 8 || tray_h <= 8 || full_w <= 0 || full_h <= 0 {
        return None;
    }
    let vertical = tray_h > tray_w;
    let full_len = if vertical { full_h } else { full_w };
    let min_len = if vertical { 44 } else { 48 };
    let slots = taskbar_free_slots(geom);
    let place = |slot: Range<i32>, w: i32, h: i32, side: TaskbarDockSide| {
        if vertical {
            let w = w.min(tray_w - 6);
            let h = h.min(slot.end - slot.start);
            let x = geom.tray_rect.left + (tray_w - w) / 2;
            (x, align_in_slot(&slot, h, side), w, h)
        } else {
            let w = w.min(slot.end - slot.start);
            let h = h.min(tray_h - 8);
            let y = geom.tray_rect.top + (tray_h - h) / 2;
            (align_in_slot(&slot, w, side), y, w, h)
        }
    };

    let slot = select_taskbar_slot(slots.clone(), full_len.min(min_len), preferred_side).or_else(|| {
        slots
            .clone()
            .filter(|slot| slot.end - slot.start >= 24)
            .max_by_key(|slot| slot.end - slot.start)
    })?;
    if select_taskbar_slot(slots.clone(), full_len, preferred_side).is_some() {
        return Some(TaskbarDockLayout::Single {
            rect: place(slot, full_w, full_h, preferred_side),
        });
    }

    if let Some(((lw, lh), (rw, rh))) = split_sizes
        && lw > 0
        && lh > 0
        && rw > 0
        && rh > 0
        && let (Some(left), Some(right)) = (slots.clone().find(|s| s.end - s.start >= min_len), slots.filter(|s| s.end - s.start >= min_len).last())
    {
        return Some(TaskbarDockLayout::Split {
            left: place(left, lw, lh, TaskbarDockSide::Left),
            right: place(right, rw, rh, TaskbarDockSide::Right),
        });
    }

    Some(TaskbarDockLayout::Single {
        rect: place(slot, full_w, full_h, preferred_side),
    })
}

fn taskbar_axis(rect: RECT, vertical: bool) -> Range<i32> {
    if vertical { rect.top..rect.bottom } else { rect.left..rect.right }
}

fn taskbar_free_slots(
    geom: &TaskbarGeometry,
) -> impl DoubleEndedIterator<Item = Range<i32>> + Clone + '_ {
    let vertical =
        geom.tray_rect.bottom - geom.tray_rect.top > geom.tray_rect.right - geom.tray_rect.left;
    let tray = taskbar_axis(geom.tray_rect, vertical);
    let notify = taskbar_axis(geom.notify_rect, vertical);
    let start = tray.start + TASKBAR_GAP;
    let end = notify.start.min(tray.end) - TASKBAR_GAP;
    (0..=geom.occupied_intervals.len()).filter_map(move |i| {
        let slot_start = i
            .checked_sub(1)
            .and_then(|prev| geom.occupied_intervals.get(prev))
            .map_or(start, |occupied| occupied.end.saturating_add(TASKBAR_GAP).max(start));
        let slot_end = geom.occupied_intervals.get(i).map_or(end, |occupied| {
            occupied.start.saturating_sub(TASKBAR_GAP).min(end)
        });
        (slot_start < slot_end).then_some(slot_start..slot_end)
    })
}

fn select_taskbar_slot(
    mut slots: impl DoubleEndedIterator<Item = Range<i32>>,
    required: i32,
    side: TaskbarDockSide,
) -> Option<Range<i32>> {
    let fits = |slot: &Range<i32>| slot.end - slot.start >= required;
    match side {
        TaskbarDockSide::Left => slots.find(fits),
        TaskbarDockSide::Center => slots.filter(fits).max_by_key(|s| s.end - s.start),
        TaskbarDockSide::Right => slots.rfind(fits),
    }
}

fn align_in_slot(slot: &Range<i32>, width: i32, side: TaskbarDockSide) -> i32 {
    match side {
        TaskbarDockSide::Left => slot.start,
        TaskbarDockSide::Center => slot.start + ((slot.end - slot.start - width) / 2).max(0),
        TaskbarDockSide::Right => slot.end - width,
    }
}

// ---------- Native pill windows ----------

pub(crate) struct PillEntry {
    pub handler: RefCell<Box<dyn PillHandler>>,
    pub window: id,
    pub view: id,
    pub hwnd: HWND,
    pub dpi: Cell<u32>,
    pub dragging: Cell<bool>,
    pub drag_moved: Cell<bool>,
    pub drag_start_mouse: Cell<CGPoint>,
    pub drag_start_origin: Cell<CGPoint>,
    pub alive: Cell<bool>,
    pub synthetic: bool,
    /// Active animation clip rect in local view points (top-left origin), if morphing.
    pub anim_clip: Cell<Option<(f64, f64, f64, f64)>>,
}

fn is_main_thread() -> bool {
    unsafe extern "C" {
        fn pthread_main_np() -> std::ffi::c_int;
    }
    unsafe { pthread_main_np() == 1 }
}

thread_local! {
    static PILLS: RefCell<HashMap<usize, Rc<PillEntry>>> = RefCell::new(HashMap::new());
}

static PILLS_ALIVE: AtomicBool = AtomicBool::new(true);

pub(crate) fn is_pill_view(ptr: usize) -> bool {
    if ptr == 0 {
        return false;
    }
    PILLS.with(|m| m.borrow().contains_key(&ptr))
}

fn get_pill(ptr: usize) -> Option<Rc<PillEntry>> {
    PILLS.with(|m| m.borrow().get(&ptr).cloned())
}

pub(crate) fn request_pill_paint(ptr: usize) {
    if !PILLS_ALIVE.load(Ordering::Relaxed) {
        return;
    }
    if windows::Win32::UI::WindowsAndMessaging::is_synthetic_hwnd(HWND(ptr as *mut c_void)) {
        // Synthetic offscreen test widgets never present to AppKit.
        return;
    }
    dispatch_main(move || {
        if let Some(e) = get_pill(ptr) {
            if e.alive.get() && !e.synthetic {
                // Avoid RefCell panics if a nested modal menu loop pumps main queue blocks.
                if let Ok(mut h) = e.handler.try_borrow_mut() {
                    h.on_pill_paint(e.hwnd);
                }
            }
        }
    });
}

fn pill_scale(e: &PillEntry) -> f64 {
    if e.synthetic { 1.0 } else { scale_factor(e.window) }
}

fn pill_frame_px(e: &PillEntry) -> (i32, i32, i32, i32) {
    if e.synthetic {
        let mut rc = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(e.hwnd, &mut rc);
        }
        return (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
    }
    unsafe {
        let r = send_rect0(e.window, "frame");
        let scale = pill_scale(e);
        let top_dip = primary_screen_height() - (r.origin.y + r.size.height);
        (
            (r.origin.x * scale).round() as i32,
            (top_dip * scale).round() as i32,
            (r.size.width * scale).round() as i32,
            (r.size.height * scale).round() as i32,
        )
    }
}

fn set_pill_frame_px(e: &PillEntry, x_px: i32, y_px: i32, w_px: i32, h_px: i32) {
    if e.synthetic {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SetWindowPos};
            let _ = SetWindowPos(e.hwnd, None, x_px, y_px, w_px.max(1), h_px.max(1), SWP_NOACTIVATE);
        }
        return;
    }
    let scale = pill_scale(e);
    let w_pt = (w_px as f64 / scale).max(1.0);
    let h_pt = (h_px as f64 / scale).max(1.0);
    let origin = top_left_dip_to_cocoa_origin(x_px as f64 / scale, y_px as f64 / scale, w_pt, h_pt);
    unsafe {
        send_void_rect_bool(
            e.window,
            "setFrame:display:",
            CGRect {
                origin,
                size: CGSize { width: w_pt, height: h_pt },
            },
            true,
        );
    }
}

pub fn create_pill_window<P: PillHandler>(
    width: i32,
    height: i32,
    pos: Option<(i32, i32)>,
    opacity_pct: u8,
    handler: P,
) -> WinResult<HWND> {
    if !is_main_thread() {
        use windows::Win32::UI::WindowsAndMessaging::{
            SW_SHOWNOACTIVATE, ShowWindow, create_synthetic_hwnd,
        };
        let w_px = width.max(1);
        let h_px = height.max(1);
        let (x, y) = pos.unwrap_or((120, 120));
        let hwnd = create_synthetic_hwnd(w_px, h_px, x, y);
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let entry = Rc::new(PillEntry {
            handler: RefCell::new(Box::new(handler)),
            window: std::ptr::null_mut(),
            view: std::ptr::null_mut(),
            hwnd,
            dpi: Cell::new(96),
            dragging: Cell::new(false),
            drag_moved: Cell::new(false),
            drag_start_mouse: Cell::new(CGPoint::default()),
            drag_start_origin: Cell::new(CGPoint::default()),
            alive: Cell::new(true),
            synthetic: true,
            anim_clip: Cell::new(None),
        });
        PILLS.with(|m| {
            m.borrow_mut().insert(hwnd.0 as usize, entry.clone());
        });
        {
            let mut h = entry.handler.borrow_mut();
            h.on_pill_dpi_changed(hwnd, 96);
            h.on_pill_size(hwnd, w_px as u32, h_px as u32);
            h.on_pill_paint(hwnd);
        }
        return Ok(hwnd);
    }
    ensure_pill_class();
    unsafe {
        let w_px = width.max(1);
        let h_px = height.max(1);
        let screen = send_id0(cls("NSScreen"), "mainScreen");
        let scale = if screen.is_null() { 1.0 } else {
            let s = send_f64_0(screen, "backingScaleFactor");
            if s >= 0.5 { s } else { 1.0 }
        };
        let w_pt = w_px as f64 / scale;
        let h_pt = h_px as f64 / scale;

        let frame = send_rect0(screen, "frame");
        let vis = send_rect0(screen, "visibleFrame");
        // Work area in top-left DIP coordinates.
        let work_top_dip = frame.size.height - (vis.origin.y + vis.size.height);
        let default_x_pt: f64 = vis.origin.x + vis.size.width - w_pt - 24.0_f64;
        let default_y_pt = work_top_dip + 24.0;

        let (x_pt, y_pt) = match pos {
            Some((px, py)) => (px as f64 / scale, py as f64 / scale),
            None => (default_x_pt, default_y_pt),
        };
        let origin = top_left_dip_to_cocoa_origin(x_pt, y_pt, w_pt, h_pt);
        let r = CGRect {
            origin,
            size: CGSize { width: w_pt, height: h_pt },
        };
        let win = send_init_window(
            send_id0(cls("NSWindow"), "alloc"),
            r,
            0, // borderless
            NS_BACKING_BUFFERED,
            false,
        );
        if win.is_null() {
            return Err(WinError::from_hresult(windows::Win32::Foundation::E_FAIL));
        }
        send_void_bool(win, "setReleasedWhenClosed:", false);
        send_void_bool(win, "setOpaque:", false);
        send_void1_id(win, "setBackgroundColor:", color_clear());
        send_void_bool(win, "setHasShadow:", false);
        send_void_isize(win, "setLevel:", NS_STATUS_WINDOW_LEVEL);
        send_void_usize(
            win,
            "setCollectionBehavior:",
            NS_COLLECTION_CAN_JOIN_ALL_SPACES | NS_COLLECTION_FULLSCREEN_AUXILIARY,
        );
        send_void_f64(win, "setAlphaValue:", (opacity_pct as f64 / 100.0).clamp(0.05, 1.0));

        let view = send_init_view(send_id0(cls("VeltMacPillView"), "alloc"), CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize { width: w_pt, height: h_pt },
        });
        send_void_bool(view, "setWantsLayer:", true);
        send_void1_id(win, "setContentView:", view);

        let ta = send_tracking_init(
            send_id0(cls("NSTrackingArea"), "alloc"),
            CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w_pt, height: h_pt } },
            0x01 | 0x02 | 0x80 | 0x200,
            view,
            std::ptr::null_mut(),
        );
        if !ta.is_null() {
            send_void1_id(view, "addTrackingArea:", ta);
            send_void0(ta, "release");
        }

        let hwnd = HWND(view as *mut c_void);
        let dpi = screen_dpi(win).max(96);
        let entry = Rc::new(PillEntry {
            handler: RefCell::new(Box::new(handler)),
            window: win,
            view,
            hwnd,
            dpi: Cell::new(dpi),
            dragging: Cell::new(false),
            drag_moved: Cell::new(false),
            drag_start_mouse: Cell::new(CGPoint::default()),
            drag_start_origin: Cell::new(CGPoint::default()),
            alive: Cell::new(true),
            synthetic: false,
            anim_clip: Cell::new(None),
        });
        PILLS.with(|m| {
            m.borrow_mut().insert(view as usize, entry.clone());
        });

        {
            let mut h = entry.handler.borrow_mut();
            h.on_pill_dpi_changed(hwnd, dpi);
            h.on_pill_size(hwnd, w_px as u32, h_px as u32);
            h.on_pill_paint(hwnd);
        }
        send_void1_id(win, "orderFront:", std::ptr::null_mut());
        Ok(hwnd)
    }
}

pub fn resize_pill_window(hwnd: HWND, width: i32, height: i32) {
    if let Some(e) = get_pill(hwnd.0 as usize) {
        let (x, y, _, _) = pill_frame_px(&e);
        set_pill_frame_px(&e, x, y, width.max(1), height.max(1));
        if !e.synthetic {
            let mut h = e.handler.borrow_mut();
            h.on_pill_size(e.hwnd, width.max(1) as u32, height.max(1) as u32);
            h.on_pill_paint(e.hwnd);
        }
    }
}

pub fn apply_pill_region(hwnd: HWND, _width: i32, _height: i32, _radius_px: i32) {
    // Non-animated state: clear any temporary animation mask so the full canvas renders.
    if let Some(e) = get_pill(hwnd.0 as usize) {
        e.anim_clip.set(None);
        if !e.synthetic {
            unsafe {
                let layer = send_id0(e.view, "layer");
                if !layer.is_null() {
                    send_void1_id(layer, "setMask:", std::ptr::null_mut());
                }
            }
        }
    }
}

pub fn apply_animated_pill_region(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, radius_px: i32) {
    // Matches Win32 SetWindowRgn semantics: `x, y, w, h` are *window-local* pixel offsets
    // and the window's own screen rectangle NEVER moves during the morph (O3).
    if w <= 0 || h <= 0 {
        return;
    }
    let Some(e) = get_pill(hwnd.0 as usize) else { return };
    let scale = if e.synthetic { 1.0 } else { pill_scale(&e) }.max(0.1);
    let x_pt = x as f64 / scale;
    let y_pt = y as f64 / scale;
    let w_pt = w as f64 / scale;
    let h_pt = h as f64 / scale;
    e.anim_clip.set(Some((x_pt, y_pt, w_pt, h_pt)));
    if e.synthetic {
        return;
    }
    unsafe {
        let layer = send_id0(e.view, "layer");
        if layer.is_null() {
            return;
        }
        let bounds = send_rect0(e.view, "bounds");
        let layer_w = bounds.size.width.max(1.0);
        let layer_h = bounds.size.height.max(1.0);
        // CALayer coordinates default to bottom-left unless geometryFlipped is set.
        let flipped = send_bool0(layer, "geometryFlipped");
        let y_layer = if flipped {
            y_pt
        } else {
            (layer_h - y_pt - h_pt).max(0.0)
        };
        let r_pt = (radius_px as f64 / scale).clamp(0.0, (w_pt.min(h_pt)) * 0.5);
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGPathCreateWithRoundedRect(
                rect: CGRect,
                cornerWidth: f64,
                cornerHeight: f64,
                transform: *const c_void,
            ) -> *const c_void;
            fn CGPathRelease(path: *const c_void);
        }
        send_void0(cls("CATransaction"), "begin");
        send_void_bool(cls("CATransaction"), "setDisableActions:", true);

        let mask = send_id0(send_id0(cls("CAShapeLayer"), "alloc"), "init");
        if !mask.is_null() {
            send_void_rect(
                mask,
                "setFrame:",
                CGRect {
                    origin: CGPoint { x: 0.0, y: 0.0 },
                    size: CGSize {
                        width: layer_w,
                        height: layer_h,
                    },
                },
            );
            let path = CGPathCreateWithRoundedRect(
                CGRect {
                    origin: CGPoint {
                        x: x_pt.max(0.0),
                        y: y_layer,
                    },
                    size: CGSize {
                        width: w_pt.min(layer_w).max(1.0),
                        height: h_pt.min(layer_h).max(1.0),
                    },
                },
                r_pt,
                r_pt,
                std::ptr::null(),
            );
            if !path.is_null() {
                send_void1_id(mask, "setPath:", path as id);
                CGPathRelease(path);
            }
            send_void1_id(layer, "setMask:", mask);
            send_void0(mask, "release");
        }
        send_void0(cls("CATransaction"), "commit");
    }
}

pub fn pill_work_area(hwnd: HWND) -> Option<RECT> {
    if let Some(e) = get_pill(hwnd.0 as usize) {
        if e.synthetic {
            return Some(RECT { left: 0, top: 0, right: 3840, bottom: 2160 });
        }
        let scale = pill_scale(&e);
        unsafe {
            let screen = send_id0(e.window, "screen");
            let screen = if screen.is_null() { send_id0(cls("NSScreen"), "mainScreen") } else { screen };
            if screen.is_null() {
                return None;
            }
            let vf = send_rect0(screen, "visibleFrame");
            let sf = send_rect0(screen, "frame");
            let top_dip = (sf.origin.y + sf.size.height) - (vf.origin.y + vf.size.height);
            return Some(RECT {
                left: (vf.origin.x * scale).round() as i32,
                top: (top_dip * scale).round() as i32,
                right: ((vf.origin.x + vf.size.width) * scale).round() as i32,
                bottom: ((top_dip + vf.size.height) * scale).round() as i32,
            });
        }
    }
    None
}

pub fn set_pill_opacity(hwnd: HWND, opacity_pct: u8) {
    if let Some(e) = get_pill(hwnd.0 as usize) {
        if e.synthetic { return; }
        unsafe { send_void_f64(e.window, "setAlphaValue:", (opacity_pct as f64 / 100.0).clamp(0.05, 1.0)) };
    }
}

pub fn set_pill_click_through(hwnd: HWND, click_through: bool) {
    if let Some(e) = get_pill(hwnd.0 as usize) {
        if e.synthetic { return; }
        unsafe { send_void_bool(e.window, "setIgnoresMouseEvents:", click_through) };
    }
}

pub fn set_pill_visible(hwnd: HWND, visible: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow,
    };
    if let Some(e) = get_pill(hwnd.0 as usize) {
        unsafe {
            let currently_visible = IsWindowVisible(hwnd).as_bool();
            if visible && (!currently_visible || IsIconic(hwnd).as_bool()) {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            } else if !visible && currently_visible {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            if visible && !e.synthetic {
                request_pill_paint(e.view as usize);
            }
        }
    }
}

pub fn destroy_pill_window(hwnd: HWND) {
    let removed = PILLS.with(|m| m.borrow_mut().remove(&(hwnd.0 as usize)));
    if let Some(e) = removed {
        e.alive.set(false);
        e.dragging.set(false);
        unsafe {
            if e.synthetic {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(e.hwnd);
            } else {
                send_void1_id(e.window, "orderOut:", std::ptr::null_mut());
                send_void1_id(e.window, "setContentView:", std::ptr::null_mut());
                send_void0(e.window, "close");
                send_void0(e.window, "release");
            }
        }
    }
}

pub fn sync_pill_exact_rect(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, keep_topmost: bool) {
    if let Some(e) = get_pill(hwnd.0 as usize) {
        let old = pill_frame_px(&e);
        set_pill_frame_px(&e, x, y, w, h);
        if e.synthetic {
            return;
        }
        unsafe {
            if keep_topmost {
                send_void_isize(e.window, "setLevel:", NS_STATUS_WINDOW_LEVEL);
            }
        }
        let new_size = (w.max(1) as u32, h.max(1) as u32);
        if (old.2, old.3) != (w, h) {
            // Defer callbacks until caller releases any handler/shared borrows.
            let ptr = e.view as usize;
            dispatch_main(move || {
                if let Some(e) = get_pill(ptr) {
                    if e.alive.get() {
                        let mut h = e.handler.borrow_mut();
                        h.on_pill_size(e.hwnd, new_size.0, new_size.1);
                        h.on_pill_paint(e.hwnd);
                    }
                }
            });
        } else {
            request_pill_paint(e.view as usize);
        }
    }
}

pub fn sync_floating_pill_position(
    hwnd: HWND,
    pill_w: i32,
    pill_h: i32,
    saved_pos: Option<(i32, i32)>,
) {
    if let Some(e) = get_pill(hwnd.0 as usize) {
        if e.dragging.get() {
            return;
        }
    } else {
        return;
    }
    let work = pill_work_area(hwnd).unwrap_or(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
    let (x, y) = match saved_pos {
        Some((px, py)) => (px, py),
        None => {
            // Default: top-right of work area with a 24 DIP inset, matching Velt default placement.
            let dpi = get_pill(hwnd.0 as usize).map(|e| e.dpi.get()).unwrap_or(96);
            let inset = ((24.0 * dpi as f32 / 96.0).round() as i32).max(1);
            (work.right - pill_w - inset, work.top + inset)
        }
    };
    // Clamp into work area so off-screen saved coordinates never strand the pill.
    let scale = get_pill(hwnd.0 as usize).map(|e| pill_scale(&e)).unwrap_or(1.0);
    let margin = (8.0 * scale) as i32;
    let min_x = work.left - pill_w + margin;
    let max_x = (work.right - margin).max(min_x);
    let min_y = work.top;
    let max_y = (work.bottom - margin).max(min_y);
    let x = x.clamp(min_x, max_x);
    let y = y.clamp(min_y, max_y);
    sync_pill_exact_rect(hwnd, x, y, pill_w, pill_h, false);
}

pub fn pill_is_dragging(hwnd: HWND) -> bool {
    get_pill(hwnd.0 as usize).is_some_and(|e| e.dragging.get() && e.drag_moved.get())
}

pub fn is_foreground_fullscreen(main_hwnd: HWND, pill_hwnd: HWND) -> bool {
    // Use the same real screen-covering window detection that drives auto-hide (O10).
    fullscreen_covers_pill(main_hwnd, pill_hwnd)
}

pub fn fullscreen_covers_pill(main_hwnd: HWND, pill_hwnd: HWND) -> bool {
    if !is_main_thread() {
        return false;
    }
    // Detect another app's on-screen layer-0 window covering the entire screen.
    let _ = main_hwnd;
    let pill_win = get_pill(pill_hwnd.0 as usize).map(|e| e.window);
    let _ = pill_win;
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
    unsafe {
        // Match a window covering any NSScreen frame (origin + size), not only mainScreen.
        let screens = send_id0(cls("NSScreen"), "screens");
        let mut screen_frames: Vec<CGRect> = Vec::new();
        if !screens.is_null() {
            let count = send_isize0(screens, "count").max(0).min(16);
            for i in 0..count {
                let sc = send_id_at_index(screens, i);
                if !sc.is_null() {
                    screen_frames.push(send_rect0(sc, "frame"));
                }
            }
        }
        if screen_frames.is_empty() {
            let screen = send_id0(cls("NSScreen"), "mainScreen");
            if screen.is_null() {
                return false;
            }
            screen_frames.push(send_rect0(screen, "frame"));
        }
        let list = CGWindowListCopyWindowInfo(1, 0);
        if list.is_null() {
            return false;
        }
        let n = CFArrayGetCount(list);
        let mut covers = false;
        for i in 0..n.min(40) {
            let dict = CFArrayGetValueAtIndex(list, i);
            if dict.is_null() { continue; }
            let mut owner: i32 = -1;
            let pv = CFDictionaryGetValue(dict, kCGWindowOwnerPID);
            if pv.is_null() || !CFNumberGetValue(pv, 3, (&mut owner as *mut i32).cast()) { continue; }
            if owner == std::process::id() as i32 { continue; }
            let mut layer: i32 = 1;
            let lv = CFDictionaryGetValue(dict, kCGWindowLayer);
            if !lv.is_null() { let _ = CFNumberGetValue(lv, 3, (&mut layer as *mut i32).cast()); }
            if layer != 0 { continue; }
            let bv = CFDictionaryGetValue(dict, kCGWindowBounds);
            let mut r = CGRect::default();
            if bv.is_null() || !CGRectMakeWithDictionaryRepresentation(bv, &mut r) { continue; }
            // Screen size in points == CGWindow bounds in points for full-screen windows.
            for sf in &screen_frames {
                if (r.origin.x - sf.origin.x).abs() <= 1.0
                    && (r.origin.y - sf.origin.y).abs() <= 1.0
                    && r.size.width >= sf.size.width - 1.0
                    && r.size.height >= sf.size.height - 1.0
                {
                    covers = true;
                    break;
                }
            }
            if covers {
                break;
            }
        }
        CFRelease(list);
        covers
    }
}

// ---------- Dock / menu-bar strip geometry for taskbar readout ----------

pub fn taskbar_monitor_count() -> u8 {
    if !is_main_thread() {
        return 1;
    }
    unsafe {
        let screens = send_id0(cls("NSScreen"), "screens");
        if screens.is_null() { return 1; }
        (send_isize0(screens, "count").max(1)).min(8) as u8
    }
}

fn screen_at_index(monitor: u8) -> id {
    if !is_main_thread() {
        return std::ptr::null_mut();
    }
    unsafe {
        let screens = send_id0(cls("NSScreen"), "screens");
        if screens.is_null() {
            return send_id0(cls("NSScreen"), "mainScreen");
        }
        let f: unsafe extern "C" fn(id, SEL, isize) -> id = std::mem::transmute(objc_msgSend as *const ());
        let n = send_isize0(screens, "count");
        let idx = (monitor as isize).min((n - 1).max(0)).max(0);
        f(screens, sel("objectAtIndex:"), idx)
    }
}

pub fn query_taskbar_edge_on(_monitor: u8) -> TaskbarEdge {
    TaskbarEdge::Bottom
}

pub fn query_taskbar_edge() -> TaskbarEdge {
    TaskbarEdge::Bottom
}

pub fn query_taskbar_dpi_on(monitor: u8) -> u32 {
    unsafe {
        let s = screen_at_index(monitor);
        if s.is_null() { return 96; }
        let scale = send_f64_0(s, "backingScaleFactor");
        if scale >= 0.5 { (scale * 96.0).round() as u32 } else { 96 }
    }
}

pub fn query_taskbar_dpi() -> u32 {
    query_taskbar_dpi_on(0)
}

pub fn query_taskbar_geometry_on(monitor: u8) -> Option<TaskbarGeometry> {
    let s = screen_at_index(monitor);
    if s.is_null() {
        return None;
    }
    unsafe {
        let scale: f64 = send_f64_0(s, "backingScaleFactor").max(1.0_f64);
        let sf = send_rect0(s, "frame");
        let w_px = (sf.size.width * scale).round() as i32;
        let h_px = (sf.size.height * scale).round() as i32;
        // Reserve bottom strip above Dock (`visibleFrame` lower edge) as the taskbar strip.
        let vis = send_rect0(s, "visibleFrame");
        let dock_bottom_dip = sf.size.height - (vis.origin.y + vis.size.height) - (sf.size.height - (vis.origin.y + vis.size.height) - (sf.size.height - vis.size.height - vis.origin.y));
        // Simpler exact bottom strip height: 44 DIP above Dock / bottom screen edge.
        let bar_h_px = (44.0 * scale).round() as i32;
        let bottom_inset_px = ((vis.origin.y - sf.origin.y).max(0.0) * scale).round() as i32;
        let bar_top_px = h_px - bottom_inset_px - bar_h_px;
        let bar_bottom_px = h_px - bottom_inset_px;
        // Tray/status strip reserves a right block so the pure planner places the widget just left of it.
        let reserve_px = (140.0 * scale).round() as i32;
        let tray_rect = RECT {
            left: 0,
            top: bar_top_px,
            right: w_px,
            bottom: bar_bottom_px,
        };
        let notify_rect = RECT {
            left: (w_px - reserve_px).max(0),
            top: bar_top_px,
            right: w_px,
            bottom: bar_bottom_px,
        };
        let _ = dock_bottom_dip;
        Some(TaskbarGeometry {
            tray_rect,
            notify_rect,
            occupied_intervals: std::sync::Arc::from([]),
        })
    }
}

pub fn query_taskbar_geometry() -> Option<TaskbarGeometry> {
    query_taskbar_geometry_on(0)
}

pub fn compute_taskbar_dock_plan_on(
    monitor: u8,
    full_w: i32,
    full_h: i32,
    split_sizes: Option<((i32, i32), (i32, i32))>,
    preferred_side: TaskbarDockSide,
) -> Option<TaskbarDockLayout> {
    let geom = query_taskbar_geometry_on(monitor)?;
    compute_taskbar_dock_layout(&geom, full_w, full_h, split_sizes, preferred_side)
}

pub fn compute_taskbar_dock_plan(
    full_w: i32,
    full_h: i32,
    split_sizes: Option<((i32, i32), (i32, i32))>,
    preferred_side: TaskbarDockSide,
) -> Option<TaskbarDockLayout> {
    compute_taskbar_dock_plan_on(0, full_w, full_h, split_sizes, preferred_side)
}

pub fn compute_taskbar_dock_rect(
    pill_w: i32,
    pill_h: i32,
    preferred_side: TaskbarDockSide,
) -> Option<(i32, i32, i32, i32)> {
    match compute_taskbar_dock_plan(pill_w, pill_h, None, preferred_side)? {
        TaskbarDockLayout::Single { rect } => Some(rect),
        TaskbarDockLayout::Split { left, .. } => Some(left),
    }
}

// ---------- Pill view callbacks ----------

fn ensure_pill_class() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        let c = objc_allocateClassPair(cls("NSView"), b"VeltMacPillView\0".as_ptr().cast(), 0);
        if c.is_null() {
            return;
        }
        macro_rules! add {
            ($name:expr, $f:expr) => {
                add_method(c, $name, $f as *const c_void, b"v@:\0")
            };
        }
        add!("isFlipped", p_is_flipped as extern "C" fn(id, SEL) -> bool);
        add!("drawRect:", p_draw_rect as extern "C" fn(id, SEL, CGRect));
        add!("mouseDown:", p_mouse_down as extern "C" fn(id, SEL, id));
        add!("mouseDragged:", p_mouse_drag as extern "C" fn(id, SEL, id));
        add!("mouseUp:", p_mouse_up as extern "C" fn(id, SEL, id));
        add!("mouseMoved:", p_mouse_move as extern "C" fn(id, SEL, id));
        add!("mouseExited:", p_mouse_leave as extern "C" fn(id, SEL, id));
        // Right-click menu opens on mouse-up only (avoids double menu on a single click, O4).
        add!("rightMouseDown:", p_right_down as extern "C" fn(id, SEL, id));
        add!("rightMouseUp:", p_right_click as extern "C" fn(id, SEL, id));
        add_method(
            c,
            "hitTest:",
            p_hit_test as *const c_void,
            b"@@:{CGRect={CGPoint=dd}{CGSize=dd}}\0",
        );
        objc_registerClassPair(c);
    });
}

fn send_id_at_index(arr: id, idx: isize) -> id {
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, isize) -> id =
            std::mem::transmute(objc_msgSend as *const ());
        f(arr, sel("objectAtIndex:"), idx)
    }
}

extern "C" fn p_right_down(_v: id, _s: SEL, _e: id) {}

extern "C" fn p_hit_test(v: id, _s: SEL, point: CGPoint) -> id {
    let Some(entry) = get_pill(v as usize) else {
        return std::ptr::null_mut();
    };
    if !entry.alive.get() {
        return std::ptr::null_mut();
    }
    unsafe {
        let sup = send_id0(v, "superview");
        let f: unsafe extern "C" fn(id, SEL, CGPoint, id) -> CGPoint =
            std::mem::transmute(objc_msgSend as *const ());
        let local = f(v, sel("convertPoint:fromView:"), point, sup);
        let b = send_rect0(v, "bounds");
        if local.x < 0.0 || local.y < 0.0 || local.x > b.size.width || local.y > b.size.height {
            return std::ptr::null_mut();
        }
        if let Some((cx, cy, cw, ch)) = entry.anim_clip.get() {
            if local.x < cx || local.x > cx + cw || local.y < cy || local.y > cy + ch {
                return std::ptr::null_mut();
            }
        }
        v
    }
}

extern "C" fn p_is_flipped(_v: id, _s: SEL) -> bool {
    true
}
extern "C" fn p_draw_rect(_v: id, _s: SEL, _r: CGRect) {}

extern "C" fn p_mouse_down(v: id, _s: SEL, e: id) {
    let Some(entry) = get_pill(v as usize) else { return };
    if !entry.alive.get() {
        return;
    }
    let clicks = unsafe { send_isize0(e, "clickCount") };
    let input_blocked = entry.handler.try_borrow().map_or(false, |h| h.pill_input_blocked());
    if clicks >= 2 {
        entry.dragging.set(false);
        entry.drag_moved.set(false);
        if !input_blocked {
            let mut h = entry.handler.borrow_mut();
            h.on_pill_double_click();
        }
        request_pill_paint(v as usize);
        return;
    }
    if input_blocked {
        return;
    }
    let p = crate::shell_mac::view_point(e, v);
    let quick = {
        let mut h = entry.handler.borrow_mut();
        h.on_pill_quick_action(p.x as f32, p.y as f32)
    };
    if quick {
        request_pill_paint(v as usize);
        return;
    }
    let locked = entry.handler.try_borrow().map_or(true, |h| h.is_pill_locked());
    if !locked {
        entry.dragging.set(true);
        entry.drag_moved.set(false);
        entry.drag_start_mouse.set(unsafe { send_point0(cls("NSEvent"), "mouseLocation") });
        entry.drag_start_origin.set(unsafe { send_rect0(entry.window, "frame").origin });
    }
}

extern "C" fn p_mouse_drag(v: id, _s: SEL, e: id) {
    let Some(entry) = get_pill(v as usize) else { return };
    if !entry.dragging.get() {
        return;
    }
    let cur = unsafe { send_point0(cls("NSEvent"), "mouseLocation") };
    let start = entry.drag_start_mouse.get();
    let dx = cur.x - start.x;
    let dy = cur.y - start.y;
    if !entry.drag_moved.get() && (dx * dx + dy * dy).sqrt() < 3.0 {
        return;
    }
    entry.drag_moved.set(true);
    let orig = entry.drag_start_origin.get();
    unsafe {
        let f: unsafe extern "C" fn(id, SEL, CGPoint) =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            entry.window,
            sel("setFrameOrigin:"),
            CGPoint { x: orig.x + dx, y: orig.y + dy },
        );
    }
    let _ = e;
}

fn snap_pos_to_work(left: i32, top: i32, w: i32, h: i32, work: &RECT, snap: bool, scale: f64) -> (i32, i32) {
    if !snap {
        return (left, top);
    }
    let threshold = (SNAP_THRESHOLD_DIP as f64 * scale) as i32;
    let mut x = left;
    let mut y = top;
    if (left - work.left).abs() <= threshold {
        x = work.left;
    } else if (work.right - (left + w)).abs() <= threshold {
        x = work.right - w;
    }
    if (top - work.top).abs() <= threshold {
        y = work.top;
    } else if (work.bottom - (top + h)).abs() <= threshold {
        y = work.bottom - h;
    }
    // Keep inside work area bounds so pill never leaves screen.
    x = x.clamp(work.left.min(work.right - w), (work.right - w).max(work.left));
    y = y.clamp(work.top.min(work.bottom - h), (work.bottom - h).max(work.top));
    (x, y)
}

extern "C" fn p_mouse_up(v: id, _s: SEL, _e: id) {
    let Some(entry) = get_pill(v as usize) else { return };
    let moved = entry.dragging.replace(false) && entry.drag_moved.replace(false);
    if moved {
        let (lx, ty, w, h) = pill_frame_px(&entry);
        let work = pill_work_area(entry.hwnd).unwrap_or(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
        let snap = entry.handler.try_borrow().map_or(true, |h| h.pill_snap_edge());
        let (sx, sy) = snap_pos_to_work(lx, ty, w, h, &work, snap, pill_scale(&entry));
        if (sx, sy) != (lx, ty) {
            set_pill_frame_px(&entry, sx, sy, w, h);
        }
        {
            let mut h = entry.handler.borrow_mut();
            h.on_pill_moved(sx, sy);
        }
        request_pill_paint(v as usize);
    }
}

extern "C" fn p_mouse_move(v: id, _s: SEL, e: id) {
    pill_handle_hover(v, e);
}

extern "C" fn p_mouse_leave(v: id, _s: SEL, _e: id) {
    pill_handle_leave(v);
}

extern "C" fn p_right_click(v: id, _s: SEL, _e: id) {
    pill_handle_right_up(v);
}

pub(crate) fn pill_handle_drag_move(v: id, e: id) -> bool {
    if is_pill_view(v as usize) {
        p_mouse_drag(v, std::ptr::null(), e);
        true
    } else {
        false
    }
}

pub(crate) fn pill_handle_hover(v: id, e: id) -> bool {
    let Some(entry) = get_pill(v as usize) else { return false };
    if entry.dragging.get() || entry.drag_moved.get() {
        let _ = entry;
    }
    let p = crate::shell_mac::view_point(e, v);
    {
        let mut h = entry.handler.borrow_mut();
        h.on_pill_hover(entry.hwnd, p.x as f32, p.y as f32);
    }
    true
}

pub(crate) fn pill_handle_leave(v: id) -> bool {
    let Some(entry) = get_pill(v as usize) else { return false };
    {
        let mut h = entry.handler.borrow_mut();
        h.on_pill_mouse_leave(entry.hwnd);
    }
    true
}

pub(crate) fn pill_handle_right_click(v: id) -> bool {
    pill_handle_right_up(v)
}

pub(crate) fn pill_handle_right_up(v: id) -> bool {
    let Some(entry) = get_pill(v as usize) else { return false };
    {
        let mut h = entry.handler.borrow_mut();
        h.on_pill_right_click(entry.hwnd);
    }
    true
}
