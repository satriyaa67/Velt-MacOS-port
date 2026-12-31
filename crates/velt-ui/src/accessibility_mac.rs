//! Native AppKit NSAccessibility metadata bridge for Velt's custom-drawn view.
//! Exposes role, title and live summary strings to VoiceOver / Accessibility Inspector.

use super::{AppState, VeltUi};
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};

#[derive(Debug)]
pub(super) struct Feed {
    pub(super) hwnd: isize,
    pub(super) element: usize,
}

type Id = *mut c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    fn sel_registerName(name: *const std::ffi::c_char) -> *const c_void;
}

fn set_accessibility_string(view: Id, selector: &[u8], value: &str) {
    if view.is_null() {
        return;
    }
    unsafe {
        let ns = nsstring(value);
        let f: unsafe extern "C" fn(Id, *const c_void, Id) =
            std::mem::transmute(objc_msgSend as *const ());
        f(view, sel_registerName(selector.as_ptr().cast()), ns);
    }
}

fn nsstring(s: &str) -> Id {
    unsafe {
        let cls: Id = {
            unsafe extern "C" {
                fn objc_getClass(name: *const std::ffi::c_char) -> Id;
            }
            objc_getClass(b"NSString\0".as_ptr().cast())
        };
        let c = std::ffi::CString::new(s.replace('\0', " ")).unwrap_or_default();
        let f: unsafe extern "C" fn(Id, *const c_void, *const std::ffi::c_char) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            cls,
            sel_registerName(b"stringWithUTF8String:\0".as_ptr().cast()),
            c.as_ptr(),
        )
    }
}

impl VeltUi {
    pub(super) fn publish_accessibility(&mut self, hwnd: HWND, state: &AppState) {
        if hwnd.0.is_null() || windows::Win32::Foundation::is_synthetic_hwnd(hwnd) {
            return;
        }
        let tab_name = self.active_tab.title();
        let summary = if let Some(snap) = &state.latest {
            format!(
                "{} processes, CPU {:.0}%, Memory {:.0}%",
                snap.processes.len(),
                snap.summary.total_cpu_percent,
                if snap.summary.memory_total_bytes > 0 {
                    snap.summary.memory_used_bytes as f64 / snap.summary.memory_total_bytes as f64 * 100.0
                } else {
                    0.0
                }
            )
        } else {
            tab_name.to_owned()
        };
        unsafe {
            let f_bool: unsafe extern "C" fn(Id, *const c_void, bool) =
                std::mem::transmute(objc_msgSend as *const ());
            f_bool(
                hwnd.0 as Id,
                sel_registerName(b"setAccessibilityElement:\0".as_ptr().cast()),
                true,
            );
        }
        set_accessibility_string(hwnd.0 as Id, b"setAccessibilityLabel:\0", tab_name);
        set_accessibility_string(hwnd.0 as Id, b"setAccessibilityValue:\0", &summary);
    }

    pub fn uia_object(
        &mut self,
        hwnd: HWND,
        _wp: WPARAM,
        lp: LPARAM,
        state: &AppState,
    ) -> Option<LRESULT> {
        // Matches Win32 `WM_GETOBJECT` + `UiaRootObjectId` (-25) contract using
        // AppKit's native NSAccessibility element handle for the view.
        const UIA_ROOT_OBJECT_ID: i32 = -25;
        if lp.0 as i32 != UIA_ROOT_OBJECT_ID || hwnd.0.is_null() {
            return None;
        }
        if self.ax_feed.as_ref().is_none_or(|f| f.hwnd != hwnd.0 as isize) {
            self.ax_feed = Some(std::sync::Arc::new(Feed {
                hwnd: hwnd.0 as isize,
                element: hwnd.0 as usize,
            }));
        }
        self.publish_accessibility(hwnd, state);
        let element = self.ax_feed.as_ref()?.element;
        Some(LRESULT(element as isize))
    }
}
