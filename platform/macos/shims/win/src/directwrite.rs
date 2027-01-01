//! DirectWrite-compatible text formats and layouts backed by CoreText / NSFont.

#![allow(
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals,
    dead_code
)]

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
pub const DWRITE_PARAGRAPH_ALIGNMENT_NEAR: DWRITE_PARAGRAPH_ALIGNMENT =
    DWRITE_PARAGRAPH_ALIGNMENT(0);
pub const DWRITE_PARAGRAPH_ALIGNMENT_FAR: DWRITE_PARAGRAPH_ALIGNMENT =
    DWRITE_PARAGRAPH_ALIGNMENT(1);
pub const DWRITE_TEXT_ALIGNMENT_CENTER: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT(2);
pub const DWRITE_TEXT_ALIGNMENT_LEADING: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT(0);
pub const DWRITE_TEXT_ALIGNMENT_TRAILING: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT(1);
pub const DWRITE_TRIMMING_GRANULARITY_CHARACTER: DWRITE_TRIMMING_GRANULARITY =
    DWRITE_TRIMMING_GRANULARITY(1);
pub const DWRITE_TRIMMING_GRANULARITY_NONE: DWRITE_TRIMMING_GRANULARITY =
    DWRITE_TRIMMING_GRANULARITY(0);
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
    italic: bool,
    size: f32,
    wrap: Cell<bool>,
    /// Stored SetTrimming options: (granularity, delimiter, delimiterCount); None = no trimming.
    trim: Cell<Option<(i32, u32, u32)>>,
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
                let weight = match self.weight.0 {
                    w if w >= 600 => 0.30_f64,
                    w if w >= 500 => 0.23_f64,
                    _ => 0.0_f64,
                };
                let fam_trimmed = self.family.trim();
                let fam_lc = fam_trimmed.to_ascii_lowercase();
                let is_mono = fam_lc.contains("mono")
                    || fam_lc == "consolas"
                    || fam_lc.starts_with("cascadia");
                let is_system = fam_lc.is_empty()
                    || fam_lc == "segoe ui"
                    || fam_lc == "system-ui"
                    || fam_lc == ".sf ns";
                let system_font = |mono: bool| -> id {
                    let sel = if mono {
                        sel_registerName(b"monospacedSystemFontOfSize:weight:\0".as_ptr().cast())
                    } else {
                        sel_registerName(b"systemFontOfSize:weight:\0".as_ptr().cast())
                    };
                    let f: unsafe extern "C" fn(id, SEL, f64, f64) -> id =
                        std::mem::transmute(objc_msgSend as *const ());
                    f(cls, sel, self.size as f64, weight)
                };

                let nsfont = if is_system {
                    system_font(is_mono)
                } else {
                    // Honor the requested font family via NSFontManager (family + traits + weight).
                    let mgr_cls = objc_getClass(b"NSFontManager\0".as_ptr().cast());
                    let f0: unsafe extern "C" fn(id, SEL) -> id =
                        std::mem::transmute(objc_msgSend as *const ());
                    let manager = f0(
                        mgr_cls,
                        sel_registerName(b"sharedFontManager\0".as_ptr().cast()),
                    );
                    let mut resolved: id = std::ptr::null_mut();
                    if !manager.is_null() {
                        let fam_cf = cfstring_from_str(fam_trimmed);
                        // NSFontItalicTrait = 1 << 0; NSFontManager weight scale 0..15 (5=regular, 9=bold).
                        let traits: usize = if self.italic { 1 } else { 0 };
                        let mgr_weight: isize = (((self.weight.0 as f64 - 100.0) * 14.0 / 900.0)
                            .round() as isize)
                            .clamp(1, 14);
                        let f: unsafe extern "C" fn(id, SEL, id, usize, isize, f64) -> id =
                            std::mem::transmute(objc_msgSend as *const ());
                        resolved = f(
                            manager,
                            sel_registerName(
                                b"fontWithFamily:traits:weight:size:\0".as_ptr().cast(),
                            ),
                            fam_cf as id,
                            traits,
                            mgr_weight,
                            self.size as f64,
                        );
                        if !fam_cf.is_null() {
                            CFRelease(fam_cf as CFTypeRef);
                        }
                    }
                    if resolved.is_null() {
                        let fname_cf = cfstring_from_str(fam_trimmed);
                        let f: unsafe extern "C" fn(id, SEL, id, f64) -> id =
                            std::mem::transmute(objc_msgSend as *const ());
                        resolved = f(
                            cls,
                            sel_registerName(b"fontWithName:size:\0".as_ptr().cast()),
                            fname_cf as id,
                            self.size as f64,
                        );
                        if !fname_cf.is_null() {
                            CFRelease(fname_cf as CFTypeRef);
                        }
                    }
                    if resolved.is_null() {
                        system_font(is_mono)
                    } else {
                        resolved
                    }
                };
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
        fontstyle: DWRITE_FONT_STYLE,
        _fontstretch: DWRITE_FONT_STRETCH,
        fontsize: f32,
        localename: PCWSTR,
    ) -> Result<IDWriteTextFormat> {
        Ok(IDWriteTextFormat(Rc::new(TextFormatData {
            family: pcwstr_string(fontfamilyname),
            locale: pcwstr_string(localename),
            weight: fontweight,
            italic: fontstyle.0 != 0,
            size: fontsize,
            wrap: Cell::new(false),
            trim: Cell::new(None),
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
        trimmingoptions: &DWRITE_TRIMMING,
        _trimmingsign: Option<&IDWriteInlineObject>,
    ) -> Result<()> {
        if trimmingoptions.granularity.0 == 0 {
            self.0.trim.set(None);
        } else {
            self.0.trim.set(Some((
                trimmingoptions.granularity.0,
                trimmingoptions.delimiter,
                trimmingoptions.delimiterCount,
            )));
        }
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
    /// Offset to add to CTLine's string index to obtain a UTF-16 index in the layout text.
    pub char_start: u32,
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
        let attr = CFAttributedStringCreate(kCFAllocatorDefault, cf_text, dict);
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
        let width = CTLineGetTypographicBounds(line, &mut ascent, &mut descent, &mut leading);
        (width as f32, ascent as f32, descent as f32, leading as f32)
    }
}

/// Creates a CTLine for `text`, applying stored DirectWrite trimming options when enabled
/// and the text overflows `max_width`. Returned reference is owned (+1) by the caller.
unsafe fn create_line_with_optional_trim(
    text: &str,
    font: CTFontRef,
    color: Option<crate::direct2d::D2D1_COLOR_F>,
    paragraph: Option<CTParagraphStyleRef>,
    max_width: f32,
    trim: Option<(i32, u32, u32)>,
) -> CTLineRef {
    if text.is_empty() {
        return std::ptr::null();
    }
    let attr = make_attributed(text, font, color, paragraph);
    let full = CTLineCreateWithAttributedString(attr);
    if !attr.is_null() {
        CFRelease(attr as CFTypeRef);
    }
    if full.is_null() {
        return std::ptr::null();
    }
    let full_width = line_metrics(full).0;
    let Some((granularity, delimiter, _delimiter_count)) = trim else {
        return full;
    };
    if granularity == 0 || full_width <= max_width || max_width <= 1.0 {
        return full;
    }
    let sign_text = if delimiter != 0 {
        char::from_u32(delimiter)
            .map(|c| c.to_string())
            .unwrap_or_else(|| "…".to_owned())
    } else {
        "…".to_owned()
    };
    let ell_attr = make_attributed(&sign_text, font, color, None);
    let ell = if ell_attr.is_null() {
        std::ptr::null()
    } else {
        CTLineCreateWithAttributedString(ell_attr)
    };
    if !ell_attr.is_null() {
        CFRelease(ell_attr as CFTypeRef);
    }
    let trunc = if ell.is_null() {
        std::ptr::null()
    } else {
        // kCTLineTruncationEnd = 1.
        CTLineCreateTruncatedLine(full, max_width as f64, 1, ell)
    };
    if !ell.is_null() {
        CFRelease(ell as CFTypeRef);
    }
    if trunc.is_null() {
        full
    } else {
        CFRelease(full as CFTypeRef);
        trunc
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
            // NO_WRAP still renders every '\n'-separated line (DirectWrite paragraph breaks),
            // limited to the layout box height and aligned per paragraph_alignment (O-section4).
            struct RawLine {
                line: CTLineRef,
                char_start: u32,
                line_h: f32,
                lw: f32,
                ascent: f32,
                descent: f32,
                leading: f32,
            }
            let mut raw: Vec<RawLine> = Vec::new();
            let mut utf16_cursor: u32 = 0;
            for part in d.text.split('\n') {
                let clean = part.strip_suffix('\r').unwrap_or(part);
                let char_start = utf16_cursor;
                utf16_cursor = utf16_cursor.saturating_add(part.encode_utf16().count() as u32 + 1);
                if clean.is_empty() {
                    // Empty paragraph still consumes a line box of font height.
                    let font_h = {
                        let a = CTFontGetAscent(font) as f32;
                        let dsc = CTFontGetDescent(font) as f32;
                        let ld = CTFontGetLeading(font) as f32;
                        (a + dsc + ld).max(fmt.size * 1.15)
                    };
                    raw.push(RawLine {
                        line: std::ptr::null(),
                        char_start,
                        line_h: font_h,
                        lw: 0.0,
                        ascent: font_h * 0.8,
                        descent: font_h * 0.2,
                        leading: 0.0,
                    });
                    continue;
                }
                let line = create_line_with_optional_trim(
                    clean,
                    font,
                    color,
                    None,
                    d.width,
                    fmt.trim.get(),
                );
                if line.is_null() {
                    continue;
                }
                let (lw, ascent, descent, leading) = line_metrics(line);
                let line_h = (ascent + descent + leading).max(fmt.size * 1.15);
                raw.push(RawLine {
                    line,
                    char_start,
                    line_h,
                    lw,
                    ascent,
                    descent,
                    leading,
                });
            }

            // Keep lines that fit inside layout height (always allow the first line).
            let mut kept: Vec<RawLine> = Vec::new();
            let mut acc_h = 0.0_f32;
            for r in raw {
                if kept.is_empty() || acc_h + r.line_h <= d.height + 1.0 {
                    acc_h += r.line_h;
                    kept.push(r);
                } else if !r.line.is_null() {
                    CFRelease(r.line as CFTypeRef);
                }
            }
            let block_h = kept.iter().map(|r| r.line_h).sum::<f32>();
            let palign = fmt.paragraph_alignment.get();
            let block_top = if palign == DWRITE_PARAGRAPH_ALIGNMENT_CENTER {
                (d.height - block_h).max(0.0) * 0.5
            } else if palign == DWRITE_PARAGRAPH_ALIGNMENT_FAR {
                (d.height - block_h).max(0.0)
            } else {
                0.0
            };
            let mut out = Vec::with_capacity(kept.len());
            let mut top_cursor = block_top;
            for r in kept {
                if !r.line.is_null() {
                    out.push(PositionedLine {
                        line: OwnedLine(r.line),
                        x: horizontal_offset(align, d.width, r.lw),
                        baseline_from_top: top_cursor + r.ascent + r.leading * 0.5,
                        width: r.lw,
                        ascent: r.ascent,
                        descent: r.descent,
                        char_start: r.char_start,
                    });
                }
                top_cursor += r.line_h;
            }
            return out;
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
                    // CTLine from CTFramesetter returns string indices in full layout string.
                    out.push(PositionedLine {
                        line: OwnedLine(raw_line),
                        x: horizontal_offset(align, d.width, lw),
                        baseline_from_top: (d.height as f64 - y_bottom) as f32,
                        width: lw,
                        ascent,
                        descent,
                        char_start: 0,
                    });
                }
            }
        }
        // When trimming is enabled and text overflowed the frame vertically, append an
        // ellipsis to the last visible line rather than silently dropping the remainder.
        if let Some(trim_opts) = fmt.trim.get() {
            let total_u16 = d.text.encode_utf16().count();
            if let Some(last) = out.last() {
                let r = CTLineGetStringRange(last.line.0);
                if r.length > 0
                    && (r.location + r.length) >= 0
                    && (r.location + r.length) < total_u16 as isize
                {
                    let start_u16 = (r.location.max(0) as usize).min(total_u16);
                    let u16s: Vec<u16> = d.text.encode_utf16().skip(start_u16).collect();
                    let tail = String::from_utf16_lossy(&u16s);
                    if !tail.is_empty() {
                        let clean_tail = tail.replace(['\n', '\r'], " ");
                        let new_line = create_line_with_optional_trim(
                            &clean_tail,
                            font,
                            color,
                            None,
                            d.width,
                            Some(trim_opts),
                        );
                        if !new_line.is_null() {
                            let (lw, ascent, descent, _) = line_metrics(new_line);
                            let baseline = last.baseline_from_top;
                            let char_start = start_u16 as u32;
                            if let Some(slot) = out.last_mut() {
                                *slot = PositionedLine {
                                    line: OwnedLine(new_line),
                                    x: horizontal_offset(align, d.width, lw),
                                    baseline_from_top: baseline,
                                    width: lw,
                                    ascent,
                                    descent,
                                    char_start,
                                };
                            } else {
                                CFRelease(new_line as CFTypeRef);
                            }
                        }
                    }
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
        pointy: f32,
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
        let lines = layout_lines(self, None);
        if lines.is_empty() {
            if !istrailinghit.is_null() {
                unsafe { *istrailinghit = BOOL(0) };
            }
            if !isinside.is_null() {
                unsafe { *isinside = BOOL(0) };
            }
            if !hittestmetrics.is_null() {
                unsafe { *hittestmetrics = DWRITE_HIT_TEST_METRICS::default() };
            }
            return Ok(());
        }
        // Select the visual line containing pointy (or nearest line when outside vertically),
        // honoring paragraph alignment, text alignment, and line x-offset.
        let mut best_idx = 0usize;
        let mut best_dist = f32::MAX;
        for (i, l) in lines.iter().enumerate() {
            let top = l.baseline_from_top - l.ascent;
            let bottom = l.baseline_from_top + l.descent;
            if pointy >= top && pointy <= bottom {
                best_idx = i;
                break;
            }
            let center = (top + bottom) * 0.5;
            let dist = (pointy - center).abs();
            if dist < best_dist {
                best_dist = dist;
                best_idx = i;
            }
        }
        let l = &lines[best_idx];
        unsafe {
            let rel_x = (pointx - l.x).max(0.0);
            let idx_local = CTLineGetStringIndexForPosition(
                l.line.0,
                CGPoint {
                    x: rel_x as f64,
                    y: 0.0,
                },
            )
            .max(0);
            let mut secondary = 0.0_f64;
            CTLineGetOffsetForStringIndex(l.line.0, idx_local, &mut secondary);
            if !istrailinghit.is_null() {
                *istrailinghit = BOOL::from(secondary != 0.0);
            }
            if !isinside.is_null() {
                let in_x = pointx >= l.x && pointx <= l.x + l.width;
                let in_y = pointy >= (l.baseline_from_top - l.ascent)
                    && pointy <= (l.baseline_from_top + l.descent);
                *isinside = BOOL::from(in_x && in_y);
            }
            if !hittestmetrics.is_null() {
                *hittestmetrics = DWRITE_HIT_TEST_METRICS {
                    textPosition: l.char_start.saturating_add(idx_local as u32),
                    length: if secondary != 0.0 { 1 } else { 0 },
                    left: l.x,
                    top: l.baseline_from_top - l.ascent,
                    width: l.width,
                    height: l.ascent + l.descent,
                };
            }
        }
        Ok(())
    }
}
