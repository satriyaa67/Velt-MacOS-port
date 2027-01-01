//! Native macOS application icon extraction via `NSWorkspace iconForFile:` into RGBA pixels.

pub use crate::macos::models::IconPixels;

use crate::macos::ffi::*;
use std::collections::HashMap;
use std::sync::Arc;

const ICON_SIZE: usize = 64;

#[derive(Default)]
pub struct IconCache {
    entries: HashMap<String, Option<Arc<IconPixels>>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_extract(&mut self, exe_path: &str) -> Option<Arc<IconPixels>> {
        let key = exe_path.to_ascii_lowercase();
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        let extracted = extract_exe_icon(exe_path).map(Arc::new);
        self.entries.insert(key, extracted.clone());
        extracted
    }

    pub fn get_cached(&self, exe_path: &str) -> Option<Option<Arc<IconPixels>>> {
        self.entries.get(&exe_path.to_ascii_lowercase()).cloned()
    }

    pub fn get_cached_key(&self, lowercase_path: &str) -> Option<Option<Arc<IconPixels>>> {
        self.entries.get(lowercase_path).cloned()
    }

    pub fn insert(&mut self, exe_path: &str, pixels: Option<IconPixels>) {
        self.entries
            .insert(exe_path.to_ascii_lowercase(), pixels.map(Arc::new));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn ffi_app_bundle_or_self(exe_path: &str) -> String {
    crate::macos::ffi::app_bundle_for_exe(exe_path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| exe_path.to_owned())
}

pub fn extract_exe_icon(exe_path: &str) -> Option<IconPixels> {
    if exe_path.is_empty() {
        return None;
    }
    unsafe {
        let pool = autorelease_pool_new();
        let ws = msg_id0(
            objc_getClass(b"NSWorkspace\0".as_ptr().cast()),
            b"sharedWorkspace\0",
        );
        if ws.is_null() {
            msg_void0(pool, b"drain\0");
            return None;
        }
        let icon_target = ffi_app_bundle_or_self(exe_path);
        let icon = msg_id1_id(ws, b"iconForFile:\0", nsstring(&icon_target));
        if icon.is_null() {
            msg_void0(pool, b"drain\0");
            return None;
        }

        // Build a 64x64 RGBA non-premultiplied NSBitmapImageRep and draw the icon into it.
        let rep_cls = objc_getClass(b"NSBitmapImageRep\0".as_ptr().cast());
        let rep_alloc = msg_id0(rep_cls, b"alloc\0");
        let init_sel = sel_registerName(
            b"initWithBitmapDataPlanes:pixelsWide:pixelsHigh:bitsPerSample:samplesPerPixel:hasAlpha:isPlanar:colorSpaceName:bitmapFormat:bytesPerRow:bitsPerPixel:\0"
                .as_ptr()
                .cast(),
        );
        let f_init: unsafe extern "C" fn(
            id,
            SEL,
            *mut *mut u8,
            isize,
            isize,
            isize,
            isize,
            bool,
            bool,
            id,
            usize,
            isize,
            isize,
        ) -> id = std::mem::transmute(objc_msgSend as *const ());
        let color_space_name = nsstring("NSCalibratedRGBColorSpace");
        let rep = f_init(
            rep_alloc,
            init_sel,
            std::ptr::null_mut(),
            ICON_SIZE as isize,
            ICON_SIZE as isize,
            8,
            4,
            true,
            false,
            color_space_name,
            2, // NSBitmapFormatAlphaNonpremultiplied (alpha last -> RGBA byte order)
            (ICON_SIZE * 4) as isize,
            32,
        );
        if rep.is_null() {
            msg_void0(pool, b"drain\0");
            return None;
        }

        let ctx_cls = objc_getClass(b"NSGraphicsContext\0".as_ptr().cast());
        let ctx = msg_id1_id(ctx_cls, b"graphicsContextWithBitmapImageRep:\0", rep);
        if ctx.is_null() {
            msg_void0(rep, b"release\0");
            msg_void0(pool, b"drain\0");
            return None;
        }
        let old_ctx = msg_id0(ctx_cls, b"currentContext\0");
        if !old_ctx.is_null() {
            CFRetain(old_ctx);
        }
        msg_id1_id(ctx_cls, b"setCurrentContext:\0", ctx);

        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: ICON_SIZE as f64,
                height: ICON_SIZE as f64,
            },
        };
        let from = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: 0.0,
                height: 0.0,
            },
        };
        let draw_f: unsafe extern "C" fn(id, SEL, CGRect, CGRect, usize, f64) =
            std::mem::transmute(objc_msgSend as *const ());
        draw_f(
            icon,
            sel_registerName(b"drawInRect:fromRect:operation:fraction:\0".as_ptr().cast()),
            rect,
            from,
            2, // NSCompositingOperationSourceOver
            1.0,
        );
        let flush_f: unsafe extern "C" fn(id, SEL) = std::mem::transmute(objc_msgSend as *const ());
        flush_f(ctx, sel_registerName(b"flushGraphics\0".as_ptr().cast()));

        msg_id1_id(ctx_cls, b"setCurrentContext:\0", old_ctx);
        if !old_ctx.is_null() {
            CFRelease(old_ctx);
        }

        let data_ptr = msg_id0(rep, b"bitmapData\0") as *const u8;
        let result = if data_ptr.is_null() {
            None
        } else {
            let rgba = std::slice::from_raw_parts(data_ptr, ICON_SIZE * ICON_SIZE * 4).to_vec();
            // Verify non-empty visible pixels.
            if rgba.chunks_exact(4).any(|p| p[3] > 0) {
                Some(IconPixels {
                    width: ICON_SIZE as u32,
                    height: ICON_SIZE as u32,
                    rgba,
                })
            } else {
                None
            }
        };
        msg_void0(rep, b"release\0");
        msg_void0(pool, b"drain\0");
        result
    }
}
