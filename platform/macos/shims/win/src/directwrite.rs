//! DirectWrite-compatible text formats and layouts backed by CoreText / NSFont.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]

use crate::ffi::*;
use std::cell::{Cell, OnceCell};
use std::ffi::c_void;
use std::rc::Rc;
use windows_core::{BOOL, PCWSTR, Result};

macro_rules! dwrite_enum {
    ($name:ident) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name(pub i32);
    };
}

dwrite_enum!(DWRITE_FONT_WEIGHT);
dwrite_enum!(DWRITE_FONT_STYLE);
dwrite_enum!(DWRITE_FONT_STRETCH);
dwrite_enum!(DWRITE_FONT_STRETCH_TYPE);
dwrite_enum!(DWRITE_PARAGRAPH_ALIGNMENT);
dwrite_enum!(DWRITE_TEXT_ALIGNMENT);
dwrite_enum!(DWRITE_WORD_WRAPPING);
dwrite_enum!(DWRITE_TRIMMING_GRANULARITY);
dwrite_enum!(DWRITE_FACTORY_TYPE);
dwrite_enum!(DWRITE_MEASURING_MODE);

pub const DWRITE_FONT_STRETCH_NORMAL: DWRITE_FONT_STRETCH = DWRITE_FONT_STRETCH(5);
pub const DWRITE_FONT_STYLE_NORMAL: DWRITE_FONT_STYLE = DWRITE_FONT_STYLE(0);
pub const DWRITE_FONT_WEIGHT_MEDIUM: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT(500);
pub const DWRITE_FONT_WEIGHT_REGULAR: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT(400);
pub const DWRITE_FONT_WEIGHT_SEMI_BOLD: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT(600);
pub const DWRITE_PARAGRAPH_ALIGNMENT_CENTER: DWRITE_PARAGRAPH_ALIGNMENT =
    DWRITE_PARAGRAPH_ALIGNMENT(2);
pub const DWRITE_PARAGRAPH_ALIGNMENT_NEAR: DWRITE_PARAGRAPH_ALIGNMENT = DWRITE_PARAGRAPH_ALIGNMENT(0);
pub const DWRITE_TEXT_ALIGNMENT_CENTER: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT(2);
pub const DWRITE_TEXT_ALIGNMENT_LEADING: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT(0);
pub const DWRITE_TEXT_ALIGNMENT_TRAILING: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT(1);
pub const DWRITE_TRIMMING_GRANULARITY_CHARACTER: DWRITE_TRIMMING_GRANULARITY =
    DWRITE_TRIMMING_GRANULARITY(1);
pub const DWRITE_WORD_WRAPPING_NO_WRAP: DWRITE_WORD_WRAPPING = DWRITE_WORD_WRAPPING(1);
pub const DWRITE_WORD_WRAPPING_WRAP: DWRITE_WORD_WRAPPING = DWRITE_WORD_WRAPPING(0);
pub const DWRITE_FACTORY_TYPE_SHARED: DWRITE_FACTORY_TYPE = DWRITE_FACTORY_TYPE(0);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWRITE_TRIMMING {
    pub granularity: DWRITE_TRIMMING_GRANULARITY,
    pub delimiter: u32,
    pub delimiterCount: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWRITE_TEXT_METRICS {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub layoutWidth: f32,
    pub layoutHeight: f32,
    pub maxHeight: f32,
    pub layoutWidthIncludingTrailingWhitespace: f32,
    pub widthIncludingTrailingWhitespace: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DWRITE_HIT_TEST_METRICS {
    pub textPosition: u32,
    pub length: u32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub struct IDWriteFontCollection;

pub(crate) struct TextFormatData {
    family: String,
    #[allow(dead_code)]
    locale: String,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
    wrap: Cell<bool>,
    paragraph_alignment: Cell<DWRITE_PARAGRAPH_ALIGNMENT>,
    font: OnceCell<usize>,
}

impl Drop for TextFormatData {
    fn drop(&mut self) {
        if let Some(&font) = self.font.get() {
            unsafe { CFRelease(font as CFTypeRef) };
        }
    }
}

impl TextFormatData {
    pub fn font(&self) -> CTFontRef {
        let &cached = self.font.get_or_init(|| {
            unsafe {
                let cls = objc_getClass(b"NSFont\0".as_ptr().cast());
                let sel = if self.family.to_ascii_lowercase().contains("mono") {
                    sel_registerName(b"monospacedSystemFontOfSize:weight:\0".as_ptr().cast())
                } else {
                    sel_registerName(b"systemFontOfSize:weight:\0".as_ptr().cast())
                };
                let weight = match self.weight.0 {
                    w if w >= 600 => 0.30_f64,
                    w if w >= 500 => 0.23_f64,
                    _ => 0.0_f64,
                };
                let f: unsafe extern "C" fn(id, SEL, f64, f64) -> id =
                    std::mem::transmute(objc_msgSend as *const ());
                let nsfont = f(cls, sel, self.size as f64, weight);
                CFRetain(nsfont as CFTypeRef) as usize
            }
        });
        cached as CTFontRef
    }
}

#[derive(Clone)]
pub struct IDWriteTextFormat(pub(crate) Rc<TextFormatData>);

#[derive(Clone)]
pub struct IDWriteInlineObject;

pub struct IDWriteFactory;

impl Default for IDWriteFactory {
    fn default() -> Self {
        Self
    }
}

pub unsafe fn DWriteCreateFactory(_factory_type: DWRITE_FACTORY_TYPE) -> Result<IDWriteFactory> {
    Ok(IDWriteFactory)
}

impl IDWriteFactory {
    pub unsafe fn CreateTextFormat(
        &self,
        fontfamilyname: PCWSTR,
        _fontcollection: Option<&IDWriteFontCollection>,
        fontweight: DWRITE_FONT_WEIGHT,
        _fontstyle: DWRITE_FONT_STYLE,
        _fontstretch: DWRITE_FONT_STRETCH,
        fontsize: f32,
        localename: PCWSTR,
    ) -> Result<IDWriteTextFormat> {
        Ok(IDWriteTextFormat(Rc::new(TextFormatData {
            family: pcwstr_string(fontfamilyname),
            locale: pcwstr_string(localename),
            weight: fontweight,
            size: fontsize,
            wrap: Cell::new(false),
            paragraph_alignment: Cell::new(DWRITE_PARAGRAPH_ALIGNMENT_NEAR),
            font: OnceCell::new(),
        })))
    }

    pub unsafe fn CreateEllipsisTrimmingSign(
        &self,
        _textformat: &IDWriteTextFormat,
    ) -> Result<IDWriteInlineObject> {
        Ok(IDWriteInlineObject)
    }

    pub unsafe fn CreateTextLayout(
        &self,
        string: &[u16],
        textformat: &IDWriteTextFormat,
        maxwidth: f32,
        maxheight: f32,
    ) -> Result<IDWriteTextLayout> {
        Ok(IDWriteTextLayout {
            inner: Rc::new(TextLayoutData {
                text: String::from_utf16_lossy(string),
                format: textformat.clone(),
                width: maxwidth.max(1.0),
                height: maxheight.max(1.0),
                text_alignment: Cell::new(DWRITE_TEXT_ALIGNMENT_LEADING),
            }),
        })
    }
}

pub(crate) struct TextLayoutData {
    text: String,
    format: IDWriteTextFormat,
    width: f32,
    height: f32,
    text_alignment: Cell<DWRITE_TEXT_ALIGNMENT>,
}

#[derive(Clone)]
pub struct IDWriteTextLayout {
    inner: Rc<TextLayoutData>,
}

impl IDWriteTextFormat {
    pub fn SetParagraphAlignment(
        &self,
        paragraphalignment: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Result<()> {
        self.0.paragraph_alignment.set(paragraphalignment);
        Ok(())
    }

    pub fn SetWordWrapping(&self, wordwrapping: DWRITE_WORD_WRAPPING) -> Result<()> {
        self.0.wrap.set(wordwrapping == DWRITE_WORD_WRAPPING_WRAP);
        Ok(())
    }

    pub unsafe fn SetTrimming(
        &self,
        _trimmingoptions: &DWRITE_TRIMMING,
        _trimmingsign: Option<&IDWriteInlineObject>,
    ) -> Result<()> {
        Ok(())
    }
}

pub(crate) struct OwnedLine(pub CTLineRef);

impl Drop for OwnedLine {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0 as CFTypeRef) };
    }
}

pub(crate) struct PositionedLine {
    pub line: OwnedLine,
    pub x: f32,
    pub baseline_from_top: f32,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

fn make_color_ref(color: crate::direct2d::D2D1_COLOR_F) -> CGColorRef {
    cg_color(color.r, color.g, color.b, color.a)
}

fn make_attributed(
    text: &str,
    font: CTFontRef,
    color: Option<crate::direct2d::D2D1_COLOR_F>,
    paragraph: Option<CTParagraphStyleRef>,
) -> CFAttributedStringRef {
    unsafe {
        let cf_text = cfstring_from_str(text);
        let mut keys: Vec<*const c_void> = Vec::with_capacity(3);
        let mut vals: Vec<*const c_void> = Vec::with_capacity(3);
        let mut color_ref: CGColorRef = std::ptr::null();
        keys.push(kCTFontAttributeName as *const c_void);
        vals.push(font as *const c_void);
        if let Some(c) = color {
            color_ref = make_color_ref(c);
            keys.push(kCTForegroundColorAttributeName as *const c_void);
            vals.push(color_ref as *const c_void);
        }
        if let Some(p) = paragraph {
            keys.push(kCTParagraphStyleAttributeName as *const c_void);
            vals.push(p as *const c_void);
        }
        let dict = CFDictionaryCreate(
            kCFAllocatorDefault,
            keys.as_ptr(),
            vals.as_ptr(),
            keys.len() as isize,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast::<c_void>(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast::<c_void>(),
        );
        let attr = CFAttributedStringCreate(
            kCFAllocatorDefault,
            cf_text,
            dict,
        );
        if !dict.is_null() {
            CFRelease(dict as CFTypeRef);
        }
        if !color_ref.is_null() {
            CGColorRelease(color_ref);
        }
        CFRelease(cf_text as CFTypeRef);
        attr
    }
}

fn line_metrics(line: CTLineRef) -> (f32, f32, f32, f32) {
    unsafe {
        let mut ascent = 0.0_f64;
        let mut descent = 0.0_f64;
        let mut leading = 0.0_f64;
        let width = CTLineGetTypographicBounds(
            line,
            &mut ascent,
            &mut descent,
            &mut leading,
        );
        (width as f32, ascent as f32, descent as f32, leading as f32)
    }
}

fn horizontal_offset(align: DWRITE_TEXT_ALIGNMENT, box_width: f32, line_width: f32) -> f32 {
    if align == DWRITE_TEXT_ALIGNMENT_CENTER {
        (box_width - line_width) * 0.5
    } else if align == DWRITE_TEXT_ALIGNMENT_TRAILING {
        box_width - line_width
    } else {
        0.0
    }
}

pub(crate) fn layout_lines(
    layout: &IDWriteTextLayout,
    color: Option<crate::direct2d::D2D1_COLOR_F>,
) -> Vec<PositionedLine> {
    let d = &*layout.inner;
    let fmt = &*d.format.0;
    if d.text.is_empty() || d.width <= 0.0 || d.height <= 0.0 {
        return Vec::new();
    }
    let font = fmt.font();
    let align = d.text_alignment.get();
    if !fmt.wrap.get() {
        unsafe {
            let text = d.text.split(['\r', '\n']).next().unwrap_or("");
            if text.is_empty() {
                return Vec::new();
            }
            let attr = make_attributed(text, font, color, None);
            let full = CTLineCreateWithAttributedString(attr);
            CFRelease(attr as CFTypeRef);
            if full.is_null() {
                return Vec::new();
            }
            let full_width = line_metrics(full).0;
            let line = if full_width > d.width && d.width > 1.0 {
                let ell_attr = make_attributed("…", font, color, None);
                let ell = CTLineCreateWithAttributedString(ell_attr);
                CFRelease(ell_attr as CFTypeRef);
                let trunc = CTLineCreateTruncatedLine(full, d.width as f64, 1, ell);
                if !ell.is_null() {
                    CFRelease(ell as CFTypeRef);
                }
                if trunc.is_null() {
                    full
                } else {
                    CFRelease(full as CFTypeRef);
                    trunc
                }
            } else {
                full
            };
            let (lw, ascent, descent, leading) = line_metrics(line);
            let line_h = (ascent + descent + leading).max(fmt.size * 1.15);
            let baseline = if fmt.paragraph_alignment.get() == DWRITE_PARAGRAPH_ALIGNMENT_CENTER {
                (d.height - line_h) * 0.5 + ascent + leading * 0.5
            } else {
                ascent + leading * 0.5
            };
            return vec![PositionedLine {
                line: OwnedLine(line),
                x: horizontal_offset(align, d.width, lw),
                baseline_from_top: baseline,
                width: lw,
                ascent,
                descent,
            }];
        }
    }

    unsafe {
        // kCTLineBreakByWordWrapping = 0 (uint8_t value).
        let break_mode: u8 = 0;
        let settings = [CTParagraphStyleSetting {
            spec: 6, // kCTParagraphStyleSpecifierLineBreakMode
            valueSize: std::mem::size_of::<u8>(),
            value: (&raw const break_mode).cast(),
        }];
        let para = CTParagraphStyleCreate(settings.as_ptr(), settings.len());
        let attr = make_attributed(&d.text, font, color, Some(para));
        if !para.is_null() {
            CFRelease(para as CFTypeRef);
        }
        let framesetter = CTFramesetterCreateWithAttributedString(attr);
        CFRelease(attr as CFTypeRef);
        if framesetter.is_null() {
            return Vec::new();
        }
        let path = CGPathCreateWithRect(
            CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: d.width as f64,
                    height: d.height as f64,
                },
            },
            std::ptr::null(),
        );
        let frame = CTFramesetterCreateFrame(
            framesetter,
            CFRange {
                location: 0,
                length: 0,
            },
            path,
            std::ptr::null(),
        );
        let mut out = Vec::new();
        if !frame.is_null() {
            let lines_arr = CTFrameGetLines(frame);
            let count = if lines_arr.is_null() {
                0
            } else {
                CFArrayGetCount(lines_arr).max(0)
            };
            if count > 0 {
                let mut origins = vec![CGPoint::default(); count as usize];
                CTFrameGetLineOrigins(
                    frame,
                    CFRange {
                        location: 0,
                        length: count,
                    },
                    origins.as_mut_ptr(),
                );
                for i in 0..count as isize {
                    let raw_line = CFArrayGetValueAtIndex(lines_arr, i) as CTLineRef;
                    if raw_line.is_null() {
                        continue;
                    }
                    CFRetain(raw_line as CFTypeRef);
                    let (lw, ascent, descent, _) = line_metrics(raw_line);
                    let y_bottom = origins[i as usize].y;
                    out.push(PositionedLine {
                        line: OwnedLine(raw_line),
                        x: horizontal_offset(align, d.width, lw),
                        baseline_from_top: (d.height as f64 - y_bottom) as f32,
                        width: lw,
                        ascent,
                        descent,
                    });
                }
            }
        }
        if !frame.is_null() {
            CFRelease(frame as CFTypeRef);
        }
        if !path.is_null() {
            CGPathRelease(path as CGPathRef);
        }
        CFRelease(framesetter as CFTypeRef);
        out
    }
}

impl IDWriteTextLayout {
    pub(crate) fn box_size(&self) -> (f32, f32) {
        (self.inner.width, self.inner.height)
    }

    pub fn SetTextAlignment(&self, textalignment: DWRITE_TEXT_ALIGNMENT) -> Result<()> {
        self.inner.text_alignment.set(textalignment);
        Ok(())
    }

    pub unsafe fn GetMetrics(&self, textmetrics: *mut DWRITE_TEXT_METRICS) -> Result<()> {
        if textmetrics.is_null() {
            return Ok(());
        }
        let lines = layout_lines(self, None);
        let mut min_top = f32::MAX;
        let mut max_bottom = f32::MIN;
        let mut max_w = 0.0_f32;
        for l in &lines {
            min_top = min_top.min(l.baseline_from_top - l.ascent);
            max_bottom = max_bottom.max(l.baseline_from_top + l.descent);
            max_w = max_w.max(l.width);
        }
        let height = if lines.is_empty() {
            0.0
        } else {
            (max_bottom - min_top).max(0.0)
        };
        // SAFETY: caller supplied a valid writable metrics struct.
        unsafe {
            *textmetrics = DWRITE_TEXT_METRICS {
                left: 0.0,
                top: if lines.is_empty() { 0.0 } else { min_top },
                width: max_w,
                height,
                layoutWidth: self.inner.width,
                layoutHeight: self.inner.height,
                maxHeight: self.inner.height,
                layoutWidthIncludingTrailingWhitespace: max_w,
                widthIncludingTrailingWhitespace: max_w,
            };
        }
        Ok(())
    }

    pub unsafe fn HitTestPoint(
        &self,
        pointx: f32,
        _pointy: f32,
        istrailinghit: *mut BOOL,
        isinside: *mut BOOL,
        hittestmetrics: *mut DWRITE_HIT_TEST_METRICS,
    ) -> Result<()> {
        let d = &*self.inner;
        if d.text.is_empty() {
            if !istrailinghit.is_null() {
                unsafe { *istrailinghit = BOOL(0) };
            }
            if !isinside.is_null() {
                unsafe { *isinside = BOOL(1) };
            }
            if !hittestmetrics.is_null() {
                unsafe { *hittestmetrics = DWRITE_HIT_TEST_METRICS::default() };
            }
            return Ok(());
        }
        unsafe {
            let attr = make_attributed(&d.text, d.format.0.font(), None, None);
            let line = CTLineCreateWithAttributedString(attr);
            CFRelease(attr as CFTypeRef);
            if line.is_null() {
                return Ok(());
            }
            let lw = line_metrics(line).0;
            let rel = pointx.clamp(0.0, lw.max(0.0));
            let idx = CTLineGetStringIndexForPosition(
                line,
                CGPoint {
                    x: rel as f64,
                    y: 0.0,
                },
            )
            .max(0) as u32;
            CFRelease(line as CFTypeRef);
            if !istrailinghit.is_null() {
                *istrailinghit = BOOL(0);
            }
            if !isinside.is_null() {
                *isinside = BOOL::from(pointx >= 0.0 && pointx <= lw);
            }
            if !hittestmetrics.is_null() {
                *hittestmetrics = DWRITE_HIT_TEST_METRICS {
                    textPosition: idx,
                    length: 0,
                    left: 0.0,
                    top: 0.0,
                    width: lw,
                    height: d.height,
                };
            }
        }
        Ok(())
    }
}
