//! Direct2D-compatible drawing surface, geometry, brush, and bitmap types backed by
//! native CoreGraphics contexts. Pixel coordinates are premultiplied BGRA, matching Velt's
//! original `DXGI_FORMAT_B8G8R8A8_UNORM` render targets.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]

pub mod Common {
    pub use super::{D2D1_FIGURE_BEGIN, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN};
    use super::*;
    use windows_numerics::Vector2;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct D2D_RECT_F {
        pub left: f32,
        pub top: f32,
        pub right: f32,
        pub bottom: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct D2D_SIZE_F {
        pub width: f32,
        pub height: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct D2D_SIZE_U {
        pub width: u32,
        pub height: u32,
    }

    macro_rules! d2d_enum {
        ($name:ident) => {
            #[repr(transparent)]
            #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
            pub struct $name(pub i32);
        };
    }

    d2d_enum!(D2D1_ALPHA_MODE);
    pub const D2D1_ALPHA_MODE_PREMULTIPLIED: D2D1_ALPHA_MODE = D2D1_ALPHA_MODE(1);

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct D2D1_PIXEL_FORMAT {
        pub format: super::DXGI_FORMAT,
        pub alphaMode: D2D1_ALPHA_MODE,
    }

    impl Default for D2D1_PIXEL_FORMAT {
        fn default() -> Self {
            Self {
                format: super::DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct D2D1_COLOR_F {
        pub r: f32,
        pub g: f32,
        pub b: f32,
        pub a: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct D2D1_BEZIER_SEGMENT {
        pub point1: Vector2,
        pub point2: Vector2,
        pub point3: Vector2,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct D2D1_GRADIENT_STOP {
        pub position: f32,
        pub color: D2D1_COLOR_F,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct D2D1_BITMAP_PROPERTIES {
        pub pixelFormat: D2D1_PIXEL_FORMAT,
        pub dpiX: f32,
        pub dpiY: f32,
    }
}

pub use Common::*;
use crate::directwrite::{IDWriteTextLayout, layout_lines};
use crate::ffi::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ops::Deref;
use std::ptr;
use std::rc::Rc;
use windows_core::{Error, Result};
use windows_numerics::{Matrix3x2, Vector2};

macro_rules! d2d_enum {
    ($name:ident) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct $name(pub i32);
    };
}

d2d_enum!(D2D1_ANTIALIAS_MODE);
d2d_enum!(D2D1_TEXT_ANTIALIAS_MODE);
d2d_enum!(D2D1_ARC_SIZE);
d2d_enum!(D2D1_BITMAP_INTERPOLATION_MODE);
d2d_enum!(D2D1_CAP_STYLE);
d2d_enum!(D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS);
d2d_enum!(D2D1_DASH_STYLE);
d2d_enum!(D2D1_DRAW_TEXT_OPTIONS);
d2d_enum!(D2D1_EXTEND_MODE);
d2d_enum!(D2D1_FACTORY_TYPE);
d2d_enum!(D2D1_FIGURE_BEGIN);
d2d_enum!(D2D1_FIGURE_END);
d2d_enum!(D2D1_GAMMA);
d2d_enum!(D2D1_LAYER_OPTIONS);
d2d_enum!(D2D1_LINE_JOIN);
d2d_enum!(D2D1_PRESENT_OPTIONS);
d2d_enum!(D2D1_RENDER_TARGET_TYPE);
d2d_enum!(D2D1_SWEEP_DIRECTION);

pub const D2D1_ANTIALIAS_MODE_ALIASED: D2D1_ANTIALIAS_MODE = D2D1_ANTIALIAS_MODE(1);
pub const D2D1_ANTIALIAS_MODE_PER_PRIMITIVE: D2D1_ANTIALIAS_MODE = D2D1_ANTIALIAS_MODE(0);
pub const D2D1_ARC_SIZE_LARGE: D2D1_ARC_SIZE = D2D1_ARC_SIZE(1);
pub const D2D1_ARC_SIZE_SMALL: D2D1_ARC_SIZE = D2D1_ARC_SIZE(0);
pub const D2D1_BITMAP_INTERPOLATION_MODE_LINEAR: D2D1_BITMAP_INTERPOLATION_MODE =
    D2D1_BITMAP_INTERPOLATION_MODE(1);
pub const D2D1_CAP_STYLE_ROUND: D2D1_CAP_STYLE = D2D1_CAP_STYLE(2);
pub const D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE: D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS =
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS(0);
pub const D2D1_DASH_STYLE_CUSTOM: D2D1_DASH_STYLE = D2D1_DASH_STYLE(5);
pub const D2D1_DRAW_TEXT_OPTIONS_CLIP: D2D1_DRAW_TEXT_OPTIONS = D2D1_DRAW_TEXT_OPTIONS(2);
pub const D2D1_EXTEND_MODE_CLAMP: D2D1_EXTEND_MODE = D2D1_EXTEND_MODE(0);
pub const D2D1_FACTORY_TYPE_SINGLE_THREADED: D2D1_FACTORY_TYPE = D2D1_FACTORY_TYPE(0);
pub const D2D1_FIGURE_BEGIN_FILLED: D2D1_FIGURE_BEGIN = D2D1_FIGURE_BEGIN(0);
pub const D2D1_FIGURE_BEGIN_HOLLOW: D2D1_FIGURE_BEGIN = D2D1_FIGURE_BEGIN(1);
pub const D2D1_FIGURE_END_CLOSED: D2D1_FIGURE_END = D2D1_FIGURE_END(1);
pub const D2D1_FIGURE_END_OPEN: D2D1_FIGURE_END = D2D1_FIGURE_END(0);
pub const D2D1_GAMMA_2_2: D2D1_GAMMA = D2D1_GAMMA(0);
pub const D2D1_LAYER_OPTIONS_NONE: D2D1_LAYER_OPTIONS = D2D1_LAYER_OPTIONS(0);
pub const D2D1_LINE_JOIN_ROUND: D2D1_LINE_JOIN = D2D1_LINE_JOIN(2);
pub const D2D1_PRESENT_OPTIONS_IMMEDIATELY: D2D1_PRESENT_OPTIONS = D2D1_PRESENT_OPTIONS(2);
pub const D2D1_RENDER_TARGET_TYPE_HARDWARE: D2D1_RENDER_TARGET_TYPE = D2D1_RENDER_TARGET_TYPE(2);
pub const D2D1_RENDER_TARGET_TYPE_SOFTWARE: D2D1_RENDER_TARGET_TYPE = D2D1_RENDER_TARGET_TYPE(1);
pub const D2D1_SWEEP_DIRECTION_CLOCKWISE: D2D1_SWEEP_DIRECTION = D2D1_SWEEP_DIRECTION(1);
pub const D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE: D2D1_SWEEP_DIRECTION = D2D1_SWEEP_DIRECTION(0);
pub const D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE: D2D1_TEXT_ANTIALIAS_MODE =
    D2D1_TEXT_ANTIALIAS_MODE(1);
pub const D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE: D2D1_TEXT_ANTIALIAS_MODE =
    D2D1_TEXT_ANTIALIAS_MODE(2);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DXGI_FORMAT(pub i32);
pub const DXGI_FORMAT_B8G8R8A8_UNORM: DXGI_FORMAT = DXGI_FORMAT(87);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D2D1_ELLIPSE {
    pub point: Vector2,
    pub radiusX: f32,
    pub radiusY: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D2D1_ROUNDED_RECT {
    pub rect: D2D_RECT_F,
    pub radiusX: f32,
    pub radiusY: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D2D1_ARC_SEGMENT {
    pub point: Vector2,
    pub size: D2D_SIZE_F,
    pub rotationAngle: f32,
    pub sweepDirection: D2D1_SWEEP_DIRECTION,
    pub arcSize: D2D1_ARC_SIZE,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
    pub startPoint: Vector2,
    pub endPoint: Vector2,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
    pub center: Vector2,
    pub gradientOriginOffset: Vector2,
    pub radiusX: f32,
    pub radiusY: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D2D1_BRUSH_PROPERTIES {
    pub opacity: f32,
    pub transform: Matrix3x2,
}

impl Default for D2D1_BRUSH_PROPERTIES {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            transform: Matrix3x2::identity(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D2D1_STROKE_STYLE_PROPERTIES {
    pub startCap: D2D1_CAP_STYLE,
    pub endCap: D2D1_CAP_STYLE,
    pub dashCap: D2D1_CAP_STYLE,
    pub lineJoin: D2D1_LINE_JOIN,
    pub miterLimit: f32,
    pub dashStyle: D2D1_DASH_STYLE,
    pub dashOffset: f32,
}

impl Default for D2D1_STROKE_STYLE_PROPERTIES {
    fn default() -> Self {
        Self {
            startCap: D2D1_CAP_STYLE(0),
            endCap: D2D1_CAP_STYLE(0),
            dashCap: D2D1_CAP_STYLE(0),
            lineJoin: D2D1_LINE_JOIN(0),
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE(0),
            dashOffset: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D2D1_RENDER_TARGET_PROPERTIES {
    pub r#type: D2D1_RENDER_TARGET_TYPE,
    pub pixelFormat: D2D1_PIXEL_FORMAT,
    pub dpiX: f32,
    pub dpiY: f32,
    pub usage: u32,
    pub minLevel: u32,
}

impl Default for D2D1_RENDER_TARGET_PROPERTIES {
    fn default() -> Self {
        Self {
            r#type: D2D1_RENDER_TARGET_TYPE_HARDWARE,
            pixelFormat: D2D1_PIXEL_FORMAT::default(),
            dpiX: 96.0,
            dpiY: 96.0,
            usage: 0,
            minLevel: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D2D1_HWND_RENDER_TARGET_PROPERTIES {
    pub hwnd: crate::Win32::Foundation::HWND,
    pub pixelSize: D2D_SIZE_U,
    pub presentOptions: D2D1_PRESENT_OPTIONS,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct D2D1_LAYER_PARAMETERS {
    pub contentBounds: D2D_RECT_F,
    pub maskAntialiasMode: D2D1_ANTIALIAS_MODE,
    pub maskTransform: Matrix3x2,
    pub opacity: f32,
    pub layerOptions: D2D1_LAYER_OPTIONS,
}

impl Default for D2D1_LAYER_PARAMETERS {
    fn default() -> Self {
        Self {
            contentBounds: D2D_RECT_F {
                left: -1.0e9,
                top: -1.0e9,
                right: 1.0e9,
                bottom: 1.0e9,
            },
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct D2D1_FACTORY_OPTIONS {
    pub debugLevel: u32,
}

pub(crate) fn invert_affine(t: CGAffineTransform) -> CGAffineTransform {
    let det = t.a * t.d - t.b * t.c;
    if det.abs() < 1.0e-12 {
        return CGAffineTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        };
    }
    let inv = 1.0 / det;
    CGAffineTransform {
        a: t.d * inv,
        b: -t.b * inv,
        c: -t.c * inv,
        d: t.a * inv,
        tx: (t.c * t.ty - t.d * t.tx) * inv,
        ty: (t.b * t.tx - t.a * t.ty) * inv,
    }
}

pub(crate) fn set_ctm(ctx: CGContextRef, t: CGAffineTransform) {
    unsafe {
        let cur = CGContextGetCTM(ctx);
        CGContextConcatCTM(ctx, invert_affine(cur));
        CGContextConcatCTM(ctx, t);
    }
}

fn logical_ctm(width: u32, height: u32, dpi: f32, m: Matrix3x2) -> CGAffineTransform {
    let s = (dpi.max(1.0) / 96.0) as f64;
    CGAffineTransform {
        a: s * m.M11 as f64,
        b: -s * m.M12 as f64,
        c: s * m.M21 as f64,
        d: -s * m.M22 as f64,
        tx: s * m.M31 as f64,
        ty: height as f64 - s * m.M32 as f64,
    }
}

fn apply_logical(ctx: CGContextRef, width: u32, height: u32, dpi: f32, m: Matrix3x2) {
    set_ctm(ctx, logical_ctm(width, height, dpi, m));
}

fn draw_image_logical(
    ctx: CGContextRef,
    width: u32,
    height: u32,
    dpi: f32,
    m: Matrix3x2,
    dest: D2D_RECT_F,
    image: CGImageRef,
    opacity: f32,
) {
    if image.is_null() || dest.right <= dest.left || dest.bottom <= dest.top {
        return;
    }
    unsafe {
        apply_logical(ctx, width, height, dpi, m);
        CGContextSaveGState(ctx);
        CGContextSetAlpha(ctx, opacity.clamp(0.0, 1.0) as f64);
        CGContextTranslateCTM(ctx, 0.0, (dest.top + dest.bottom) as f64);
        CGContextScaleCTM(ctx, 1.0, -1.0);
        CGContextDrawImage(
            ctx,
            CGRect {
                origin: CGPoint {
                    x: dest.left as f64,
                    y: dest.top as f64,
                },
                size: CGSize {
                    width: (dest.right - dest.left) as f64,
                    height: (dest.bottom - dest.top) as f64,
                },
            },
            image,
        );
        CGContextRestoreGState(ctx);
    }
}

pub(crate) fn make_surface(width: u32, height: u32, dpi: f32) -> Option<Surface> {
    let w = width.max(1);
    let h = height.max(1);
    unsafe {
        let cs = color_space();
        let ctx = CGBitmapContextCreate(ptr::null_mut(), w as usize, h as usize, 8, w as usize * 4, cs, BITMAP_INFO);
        CGColorSpaceRelease(cs);
        if ctx.is_null() {
            return None;
        }
        CGContextSetShouldAntialias(ctx, true);
        CGContextSetShouldSmoothFonts(ctx, true);
        Some(Surface {
            ctx,
            width: w,
            height: h,
            dpi,
            is_layer: false,
            opacity: 1.0,
        })
    }
}

struct Surface {
    ctx: CGContextRef,
    width: u32,
    height: u32,
    dpi: f32,
    is_layer: bool,
    opacity: f32,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.ctx) };
    }
}

struct BitmapInner {
    image: CGImageRef,
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

impl Drop for BitmapInner {
    fn drop(&mut self) {
        unsafe { CGImageRelease(self.image) };
    }
}

#[derive(Clone)]
pub struct ID2D1Bitmap(Rc<BitmapInner>);

impl ID2D1Bitmap {
    pub fn pixels_bgra(&self) -> &[u8] {
        &self.0.bgra
    }

    pub fn save_png(&self, path: &str) -> Result<()> {
        unsafe extern "C" {
            fn CFURLCreateWithFileSystemPath(
                alloc: *const c_void,
                path: *const c_void,
                style: usize,
                is_dir: bool,
            ) -> *const c_void;
            fn CFStringCreateWithCString(
                alloc: *const c_void,
                s: *const std::ffi::c_char,
                encoding: u32,
            ) -> *const c_void;
            fn CGImageDestinationCreateWithURL(
                url: *const c_void,
                uti: *const c_void,
                count: usize,
                opts: *const c_void,
            ) -> *mut c_void;
            fn CGImageDestinationAddImage(dest: *mut c_void, image: CGImageRef, props: *const c_void);
            fn CGImageDestinationFinalize(dest: *mut c_void) -> bool;
        }
        #[link(name = "ImageIO", kind = "framework")]
        unsafe extern "C" {}
        unsafe {
            let c_path = std::ffi::CString::new(path).map_err(|_| Error::from_hresult(crate::Win32::Foundation::E_FAIL))?;
            let path_str = CFStringCreateWithCString(kCFAllocatorDefault, c_path.as_ptr(), 0x0800_0100);
            let url = CFURLCreateWithFileSystemPath(kCFAllocatorDefault, path_str, 0, false);
            let c_uti = std::ffi::CString::new("public.png").unwrap();
            let uti = CFStringCreateWithCString(kCFAllocatorDefault, c_uti.as_ptr(), 0x0800_0100);
            let dest = CGImageDestinationCreateWithURL(url, uti, 1, std::ptr::null());
            if dest.is_null() {
                return Err(Error::from_hresult(crate::Win32::Foundation::E_FAIL));
            }
            CGImageDestinationAddImage(dest, self.0.image, std::ptr::null());
            let ok = CGImageDestinationFinalize(dest);
            CFRelease(dest as *const c_void);
            if !url.is_null() { CFRelease(url); }
            if !path_str.is_null() { CFRelease(path_str); }
            if !uti.is_null() { CFRelease(uti); }
            if ok { Ok(()) } else { Err(Error::from_hresult(crate::Win32::Foundation::E_FAIL)) }
        }
    }

    pub unsafe fn GetSize(&self) -> D2D_SIZE_F {
        D2D_SIZE_F {
            width: self.0.width as f32,
            height: self.0.height as f32,
        }
    }
}

struct StrokeStyleInner {
    props: D2D1_STROKE_STYLE_PROPERTIES,
    dashes: Vec<f32>,
}

#[derive(Clone)]
pub struct ID2D1StrokeStyle(Rc<StrokeStyleInner>);

#[derive(Clone)]
pub struct ID2D1GradientStopCollection(Rc<Vec<D2D1_GRADIENT_STOP>>);

#[derive(Clone)]
pub struct ID2D1Layer;

struct SolidBrushInner {
    color: Cell<D2D1_COLOR_F>,
}

#[derive(Clone)]
pub struct ID2D1SolidColorBrush(Rc<SolidBrushInner>);

#[derive(Clone)]
pub struct ID2D1LinearGradientBrush {
    props: D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    stops: ID2D1GradientStopCollection,
}

#[derive(Clone)]
pub struct ID2D1RadialGradientBrush {
    props: D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    stops: ID2D1GradientStopCollection,
}

#[doc(hidden)]
pub enum BrushKind {
    Solid(D2D1_COLOR_F),
    Linear {
        start: Vector2,
        end: Vector2,
        stops: Vec<D2D1_GRADIENT_STOP>,
    },
    Radial {
        center: Vector2,
        origin_offset: Vector2,
        rx: f32,
        ry: f32,
        stops: Vec<D2D1_GRADIENT_STOP>,
    },
}

pub trait BrushLike {
    #[doc(hidden)]
    fn brush_kind(&self) -> BrushKind;
}

impl<T: BrushLike + ?Sized> BrushLike for &T {
    fn brush_kind(&self) -> BrushKind {
        (*self).brush_kind()
    }
}

impl BrushLike for ID2D1SolidColorBrush {
    fn brush_kind(&self) -> BrushKind {
        BrushKind::Solid(self.0.color.get())
    }
}

impl BrushLike for ID2D1LinearGradientBrush {
    fn brush_kind(&self) -> BrushKind {
        BrushKind::Linear {
            start: self.props.startPoint,
            end: self.props.endPoint,
            stops: (*self.stops.0).clone(),
        }
    }
}

impl BrushLike for ID2D1RadialGradientBrush {
    fn brush_kind(&self) -> BrushKind {
        BrushKind::Radial {
            center: self.props.center,
            origin_offset: self.props.gradientOriginOffset,
            rx: self.props.radiusX,
            ry: self.props.radiusY,
            stops: (*self.stops.0).clone(),
        }
    }
}

fn gradient_collection(stops: &[D2D1_GRADIENT_STOP]) -> CGGradientRef {
    let mut sorted: Vec<D2D1_GRADIENT_STOP> = stops.to_vec();
    if sorted.is_empty() {
        sorted.push(D2D1_GRADIENT_STOP {
            position: 0.0,
            color: D2D1_COLOR_F::default(),
        });
    }
    sorted.sort_by(|a, b| a.position.total_cmp(&b.position));
    if sorted.len() == 1 {
        let mut second = sorted[0];
        second.position = 1.0;
        sorted.push(second);
    }
    let mut comps = Vec::with_capacity(sorted.len() * 4);
    let mut locs = Vec::with_capacity(sorted.len());
    for s in &sorted {
        comps.extend_from_slice(&[
            s.color.r as f64,
            s.color.g as f64,
            s.color.b as f64,
            s.color.a as f64,
        ]);
        locs.push(s.position.clamp(0.0, 1.0) as f64);
    }
    unsafe {
        let cs = color_space();
        let g =
            CGGradientCreateWithColorComponents(cs, comps.as_ptr(), locs.as_ptr(), sorted.len());
        CGColorSpaceRelease(cs);
        g
    }
}

struct TargetInner {
    surfaces: RefCell<Vec<Surface>>,
    hwnd: Cell<crate::Win32::Foundation::HWND>,
    is_window: bool,
    dpi: Cell<f32>,
    transform: RefCell<Matrix3x2>,
    text_aa: Cell<D2D1_TEXT_ANTIALIAS_MODE>,
    aa: Cell<D2D1_ANTIALIAS_MODE>,
    snapshot: RefCell<Option<ID2D1Bitmap>>,
    layer_stack: RefCell<Vec<(f32, D2D1_TEXT_ANTIALIAS_MODE)>>,
}

#[derive(Clone)]
pub struct ID2D1RenderTarget {
    inner: Rc<TargetInner>,
}

pub struct ID2D1HwndRenderTarget(ID2D1RenderTarget);

impl Deref for ID2D1HwndRenderTarget {
    type Target = ID2D1RenderTarget;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Clone)]
pub struct ID2D1BitmapRenderTarget(ID2D1RenderTarget);

impl Deref for ID2D1BitmapRenderTarget {
    type Target = ID2D1RenderTarget;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<ID2D1RenderTarget> for ID2D1BitmapRenderTarget {
    fn as_ref(&self) -> &ID2D1RenderTarget { &self.0 }
}
impl AsRef<ID2D1RenderTarget> for ID2D1HwndRenderTarget {
    fn as_ref(&self) -> &ID2D1RenderTarget { &self.0 }
}

pub(crate) fn create_compat_target(
    pw: u32,
    ph: u32,
    dpi: f32,
) -> Result<ID2D1BitmapRenderTarget> {
    let surface = make_surface(pw.max(1), ph.max(1), dpi)
        .ok_or_else(|| Error::from_hresult(crate::Win32::Foundation::E_FAIL))?;
    Ok(ID2D1BitmapRenderTarget(ID2D1RenderTarget {
        inner: Rc::new(TargetInner {
            surfaces: RefCell::new(vec![surface]),
            hwnd: Cell::new(crate::Win32::Foundation::HWND::default()),
            is_window: false,
            dpi: Cell::new(dpi),
            transform: RefCell::new(Matrix3x2::identity()),
            text_aa: Cell::new(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE),
            aa: Cell::new(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
            snapshot: RefCell::new(None),
            layer_stack: RefCell::new(Vec::new()),
        }),
    }))
}

pub struct ID2D1Factory;

impl Default for ID2D1Factory {
    fn default() -> Self {
        Self
    }
}

pub unsafe fn D2D1CreateFactory(
    _factorytype: D2D1_FACTORY_TYPE,
    _options: Option<&D2D1_FACTORY_OPTIONS>,
) -> Result<ID2D1Factory> {
    Ok(ID2D1Factory)
}

impl ID2D1Factory {
    pub unsafe fn CreateHwndRenderTarget(
        &self,
        renderTargetProperties: &D2D1_RENDER_TARGET_PROPERTIES,
        hwndRenderTargetProperties: &D2D1_HWND_RENDER_TARGET_PROPERTIES,
    ) -> Result<ID2D1HwndRenderTarget> {
        let dpi = if renderTargetProperties.dpiX > 1.0 {
            renderTargetProperties.dpiX
        } else {
            96.0
        };
        let surface = make_surface(
            hwndRenderTargetProperties.pixelSize.width.max(1),
            hwndRenderTargetProperties.pixelSize.height.max(1),
            dpi,
        )
        .ok_or_else(|| Error::from_hresult(crate::Win32::Foundation::E_FAIL))?;
        Ok(ID2D1HwndRenderTarget(ID2D1RenderTarget {
            inner: Rc::new(TargetInner {
                surfaces: RefCell::new(vec![surface]),
                hwnd: Cell::new(hwndRenderTargetProperties.hwnd),
                is_window: true,
                dpi: Cell::new(dpi),
                transform: RefCell::new(Matrix3x2::identity()),
                text_aa: Cell::new(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE),
                aa: Cell::new(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
                snapshot: RefCell::new(None),
                layer_stack: RefCell::new(Vec::new()),
            }),
        }))
    }

    pub unsafe fn CreateCompatibleRenderTarget(
        &self,
        desiredsize: Option<&D2D_SIZE_F>,
        desiredpixelsize: Option<&D2D_SIZE_U>,
        _desiredformat: Option<&D2D1_PIXEL_FORMAT>,
        _options: D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS,
    ) -> Result<ID2D1BitmapRenderTarget> {
        let (pw, ph) = if let Some(px) = desiredpixelsize {
            (px.width, px.height)
        } else if let Some(dsz) = desiredsize {
            ((dsz.width * 96.0 / 96.0).ceil().max(1.0) as u32, (dsz.height).ceil().max(1.0) as u32)
        } else {
            (256, 256)
        };
        create_compat_target(pw, ph, 96.0)
    }

    pub unsafe fn CreatePathGeometry(&self) -> Result<ID2D1PathGeometry> {
        Ok(ID2D1PathGeometry {
            cmds: Rc::new(RefCell::new(Vec::new())),
        })
    }

    pub unsafe fn CreateStrokeStyle(
        &self,
        strokestyleproperties: &D2D1_STROKE_STYLE_PROPERTIES,
        dashes: Option<&[f32]>,
    ) -> Result<ID2D1StrokeStyle> {
        Ok(ID2D1StrokeStyle(Rc::new(StrokeStyleInner {
            props: *strokestyleproperties,
            dashes: dashes.map_or_else(Vec::new, <[f32]>::to_vec),
        })))
    }
}

impl ID2D1SolidColorBrush {
    pub unsafe fn SetColor(&self, color: &D2D1_COLOR_F) {
        self.0.color.set(*color);
    }
}

impl ID2D1RenderTarget {
    pub unsafe fn BeginDraw(&self) {
        *self.inner.snapshot.borrow_mut() = None;
    }

    pub unsafe fn EndDraw(
        &self,
        _tag1: Option<*mut u64>,
        _tag2: Option<*mut u64>,
    ) -> Result<()> {
        self.flush();
        if self.inner.is_window {
            let hwnd = self.inner.hwnd.get();
            if !hwnd.0.is_null() {
                let s = self.inner.surfaces.borrow();
                if let Some(root) = s.first() {
                    let img = unsafe { CGBitmapContextCreateImage(root.ctx) };
                    if !img.is_null() {
                        unsafe {
                            present_image_to_view(hwnd, img, root.dpi / 96.0);
                            CGImageRelease(img);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn flush(&self) {
        if let Some(s) = self.inner.surfaces.borrow().last() {
            unsafe { CGContextFlush(s.ctx) };
        }
    }

    pub unsafe fn Resize(&self, size: &D2D_SIZE_U) -> Result<()> {
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let dpi = self.inner.dpi.get();
        let mut new_s = make_surface(size.width, size.height, dpi)
            .ok_or_else(|| Error::from_hresult(crate::Win32::Foundation::E_FAIL))?;
        new_s.dpi = dpi;
        let mut s = self.inner.surfaces.borrow_mut();
        if !s.is_empty() {
            s[0] = new_s;
            s.truncate(1);
        }
        Ok(())
    }

    pub unsafe fn SetDpi(&self, dpix: f32, _dpiy: f32) {
        let dpi = if dpix > 1.0 { dpix } else { 96.0 };
        self.inner.dpi.set(dpi);
        if let Some(s) = self.inner.surfaces.borrow_mut().first_mut() {
            s.dpi = dpi;
        }
    }

    pub unsafe fn GetDpi(&self, dpix: *mut f32, dpiy: *mut f32) {
        let dpi = self.inner.dpi.get();
        unsafe {
            if !dpix.is_null() {
                *dpix = dpi;
            }
            if !dpiy.is_null() {
                *dpiy = dpi;
            }
        }
    }

    pub unsafe fn Clear(&self, clearcolor: Option<&D2D1_COLOR_F>) {
        if let Some((ctx, w, h, _)) = self.current_surface_info() {
            unsafe {
                CGContextSaveGState(ctx);
                set_ctm(
                    ctx,
                    CGAffineTransform {
                        a: 1.0,
                        b: 0.0,
                        c: 0.0,
                        d: 1.0,
                        tx: 0.0,
                        ty: 0.0,
                    },
                );
                let r = CGRect {
                    origin: CGPoint { x: 0.0, y: 0.0 },
                    size: CGSize {
                        width: w as f64,
                        height: h as f64,
                    },
                };
                CGContextClearRect(ctx, r);
                if let Some(c) = clearcolor {
                    if c.a > 0.0 {
                        CGContextSetRGBFillColor(ctx, c.r as f64, c.g as f64, c.b as f64, c.a as f64);
                        CGContextFillRect(ctx, r);
                    }
                }
                CGContextRestoreGState(ctx);
            }
        }
    }

    fn current_surface_info(&self) -> Option<(CGContextRef, u32, u32, f32)> {
        let s = self.inner.surfaces.borrow();
        let top = s.last()?;
        Some((top.ctx, top.width, top.height, top.dpi))
    }

    fn current_transform(&self) -> Matrix3x2 {
        *self.inner.transform.borrow()
    }

    fn apply_aa(&self, ctx: CGContextRef) {
        let aa = self.inner.aa.get() != D2D1_ANTIALIAS_MODE_ALIASED;
        unsafe { CGContextSetShouldAntialias(ctx, aa) };
    }

    pub unsafe fn SetAntialiasMode(&self, antialiasmode: D2D1_ANTIALIAS_MODE) {
        self.inner.aa.set(antialiasmode);
        if let Some((ctx, _, _, _)) = self.current_surface_info() {
            self.apply_aa(ctx);
        }
    }

    pub unsafe fn GetAntialiasMode(&self) -> D2D1_ANTIALIAS_MODE {
        self.inner.aa.get()
    }

    pub unsafe fn SetTextAntialiasMode(&self, mode: D2D1_TEXT_ANTIALIAS_MODE) {
        self.inner.text_aa.set(mode);
    }

    pub unsafe fn GetTextAntialiasMode(&self) -> D2D1_TEXT_ANTIALIAS_MODE {
        self.inner.text_aa.get()
    }

    pub unsafe fn SetTransform(&self, transform: &Matrix3x2) {
        *self.inner.transform.borrow_mut() = *transform;
    }

    pub unsafe fn GetTransform(&self, transform: &mut Matrix3x2) {
        *transform = self.current_transform();
    }

    pub unsafe fn PushAxisAlignedClip(
        &self,
        cliprect: &D2D_RECT_F,
        _antialiasmode: D2D1_ANTIALIAS_MODE,
    ) {
        if let Some((ctx, w, h, dpi)) = self.current_surface_info() {
            unsafe {
                CGContextSaveGState(ctx);
                apply_logical(ctx, w, h, dpi, self.current_transform());
                CGContextClipToRect(ctx, to_cgrect(*cliprect));
            }
        }
    }

    pub unsafe fn PopAxisAlignedClip(&self) {
        if let Some((ctx, _, _, _)) = self.current_surface_info() {
            unsafe { CGContextRestoreGState(ctx) };
        }
    }

    pub unsafe fn CreateLayer(&self, _size: Option<&D2D_SIZE_F>) -> Result<ID2D1Layer> {
        Ok(ID2D1Layer)
    }

    pub unsafe fn PushLayer(
        &self,
        params: &D2D1_LAYER_PARAMETERS,
        _layer: Option<&ID2D1Layer>,
    ) {
        if let Some((_, w, h, dpi)) = self.current_surface_info() {
            if let Some(mut layer_surface) = make_surface(w, h, dpi) {
                layer_surface.is_layer = true;
                layer_surface.opacity = params.opacity.clamp(0.0, 1.0);
                self.inner
                    .layer_stack
                    .borrow_mut()
                    .push((layer_surface.opacity, self.inner.text_aa.get()));
                self.inner.surfaces.borrow_mut().push(layer_surface);
            }
        }
    }

    pub unsafe fn PopLayer(&self) {
        let (layer_ctx, layer_w, layer_h, layer_dpi, opacity) = {
            let mut surfaces = self.inner.surfaces.borrow_mut();
            if surfaces.len() <= 1 {
                return;
            }
            let s = surfaces.pop().unwrap();
            (s.ctx, s.width, s.height, s.dpi, s.opacity)
        };
        // Reconstruct a temporary non-owning handle to read the image before release.
        unsafe {
            CGContextFlush(layer_ctx);
            let image = CGBitmapContextCreateImage(layer_ctx);
            CGContextRelease(layer_ctx);
            if !image.is_null() {
                if let Some((pctx, _, _, pdpi)) = self.current_surface_info() {
                    let vw = self.logical_width(pctx, pdpi);
                    let vh = self.logical_height(pctx, pdpi);
                    let _ = (vw, vh);
                    let logical_w = (self.logical_root_width()) as f32;
                    let logical_h = (self.logical_root_height()) as f32;
                    let _ = (pdpi, layer_w, layer_h, layer_dpi);
                    draw_image_logical(
                        pctx,
                        self.root_pixel_width(),
                        self.root_pixel_height(),
                        self.inner.dpi.get(),
                        Matrix3x2::identity(),
                        D2D_RECT_F {
                            left: 0.0,
                            top: 0.0,
                            right: logical_w,
                            bottom: logical_h,
                        },
                        image,
                        opacity,
                    );
                }
                CGImageRelease(image);
            }
        }
        if let Some((_, prev_aa)) = self.inner.layer_stack.borrow_mut().pop() {
            self.inner.text_aa.set(prev_aa);
        }
    }

    fn root_pixel_width(&self) -> u32 {
        self.inner.surfaces.borrow().first().map_or(1, |s| s.width)
    }
    fn root_pixel_height(&self) -> u32 {
        self.inner.surfaces.borrow().first().map_or(1, |s| s.height)
    }
    fn logical_root_width(&self) -> f32 {
        self.root_pixel_width() as f32 * 96.0 / self.inner.dpi.get().max(1.0)
    }
    fn logical_root_height(&self) -> f32 {
        self.root_pixel_height() as f32 * 96.0 / self.inner.dpi.get().max(1.0)
    }
    fn logical_width(&self, _ctx: CGContextRef, _dpi: f32) -> f32 {
        self.logical_root_width()
    }
    fn logical_height(&self, _ctx: CGContextRef, _dpi: f32) -> f32 {
        self.logical_root_height()
    }

    pub unsafe fn CreateSolidColorBrush(
        &self,
        color: &D2D1_COLOR_F,
        _brushproperties: Option<&D2D1_BRUSH_PROPERTIES>,
    ) -> Result<ID2D1SolidColorBrush> {
        Ok(ID2D1SolidColorBrush(Rc::new(SolidBrushInner {
            color: Cell::new(*color),
        })))
    }

    pub unsafe fn CreateGradientStopCollection(
        &self,
        stops: &[D2D1_GRADIENT_STOP],
        _gamma: D2D1_GAMMA,
        _extendmode: D2D1_EXTEND_MODE,
    ) -> Result<ID2D1GradientStopCollection> {
        Ok(ID2D1GradientStopCollection(Rc::new(stops.to_vec())))
    }

    pub unsafe fn CreateLinearGradientBrush(
        &self,
        props: &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
        _brushprops: Option<&D2D1_BRUSH_PROPERTIES>,
        collection: &ID2D1GradientStopCollection,
    ) -> Result<ID2D1LinearGradientBrush> {
        Ok(ID2D1LinearGradientBrush {
            props: *props,
            stops: collection.clone(),
        })
    }

    pub unsafe fn CreateRadialGradientBrush(
        &self,
        props: &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
        _brushprops: Option<&D2D1_BRUSH_PROPERTIES>,
        collection: &ID2D1GradientStopCollection,
    ) -> Result<ID2D1RadialGradientBrush> {
        Ok(ID2D1RadialGradientBrush {
            props: *props,
            stops: collection.clone(),
        })
    }

    pub unsafe fn CreatePathGeometry(&self) -> Result<ID2D1PathGeometry> {
        Ok(ID2D1PathGeometry {
            cmds: Rc::new(RefCell::new(Vec::new())),
        })
    }

    pub unsafe fn CreateCompatibleRenderTarget(
        &self,
        desiredsize: Option<&D2D_SIZE_F>,
        desiredpixelsize: Option<&D2D_SIZE_U>,
        _desiredformat: Option<&D2D1_PIXEL_FORMAT>,
        _options: D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS,
    ) -> Result<ID2D1BitmapRenderTarget> {
        let dpi = self.inner.dpi.get();
        let (pw, ph) = if let Some(px) = desiredpixelsize {
            (px.width.max(1), px.height.max(1))
        } else if let Some(dsz) = desiredsize {
            (
                (dsz.width * dpi / 96.0).ceil().max(1.0) as u32,
                (dsz.height * dpi / 96.0).ceil().max(1.0) as u32,
            )
        } else {
            (self.root_pixel_width(), self.root_pixel_height())
        };
        let surface = make_surface(pw, ph, dpi)
            .ok_or_else(|| Error::from_hresult(crate::Win32::Foundation::E_FAIL))?;
        Ok(ID2D1BitmapRenderTarget(ID2D1RenderTarget {
            inner: Rc::new(TargetInner {
                surfaces: RefCell::new(vec![surface]),
                hwnd: Cell::new(crate::Win32::Foundation::HWND::default()),
                is_window: false,
                dpi: Cell::new(dpi),
                transform: RefCell::new(Matrix3x2::identity()),
                text_aa: Cell::new(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE),
                aa: Cell::new(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
                snapshot: RefCell::new(None),
                layer_stack: RefCell::new(Vec::new()),
            }),
        }))
    }

    pub unsafe fn GetBitmap(&self) -> Result<ID2D1Bitmap> {
        if let Some(b) = self.inner.snapshot.borrow().as_ref() {
            return Ok(b.clone());
        }
        let (ctx, w, h, _) = self
            .current_surface_info()
            .ok_or_else(|| Error::from_hresult(crate::Win32::Foundation::E_FAIL))?;
        unsafe {
            CGContextFlush(ctx);
            let img = CGBitmapContextCreateImage(ctx);
            if img.is_null() {
                return Err(Error::from_hresult(crate::Win32::Foundation::E_FAIL));
            }
            let raw = CGBitmapContextGetData(ctx) as *const u8;
            let bgra = if raw.is_null() {
                vec![0u8; (w * h * 4) as usize]
            } else {
                std::slice::from_raw_parts(raw, (w * h * 4) as usize).to_vec()
            };
            let b = ID2D1Bitmap(Rc::new(BitmapInner {
                image: img,
                width: w,
                height: h,
                bgra,
            }));
            *self.inner.snapshot.borrow_mut() = Some(b.clone());
            Ok(b)
        }
    }

    pub unsafe fn CreateBitmap(
        &self,
        size: D2D_SIZE_U,
        source_data: Option<*const c_void>,
        pitch: u32,
        _bitmap_properties: &D2D1_BITMAP_PROPERTIES,
    ) -> Result<ID2D1Bitmap> {
        let w = size.width.max(1);
        let h = size.height.max(1);
        unsafe {
            let cs = color_space();
            let ctx = CGBitmapContextCreate(
                ptr::null_mut(),
                w as usize,
                h as usize,
                8,
                w as usize * 4,
                cs,
                BITMAP_INFO,
            );
            CGColorSpaceRelease(cs);
            if ctx.is_null() {
                return Err(Error::from_hresult(crate::Win32::Foundation::E_FAIL));
            }
            if let Some(src) = source_data {
                let dst = CGBitmapContextGetData(ctx) as *mut u8;
                let row_bytes = (w * 4).min(pitch) as usize;
                for y in 0..h as usize {
                    ptr::copy_nonoverlapping(
                        (src as *const u8).add(y * pitch as usize),
                        dst.add(y * w as usize * 4),
                        row_bytes,
                    );
                }
            }
            CGContextFlush(ctx);
            let raw = CGBitmapContextGetData(ctx) as *const u8;
            let bgra = if raw.is_null() {
                vec![0u8; (w * h * 4) as usize]
            } else {
                std::slice::from_raw_parts(raw, (w * h * 4) as usize).to_vec()
            };
            let img = CGBitmapContextCreateImage(ctx);
            CGContextRelease(ctx);
            if img.is_null() {
                return Err(Error::from_hresult(crate::Win32::Foundation::E_FAIL));
            }
            Ok(ID2D1Bitmap(Rc::new(BitmapInner {
                image: img,
                width: w,
                height: h,
                bgra,
            })))
        }
    }

    fn fill_shape<B: BrushLike + ?Sized>(&self, brush: &B, build: impl Fn(CGContextRef)) {
        let Some((ctx, w, h, dpi)) = self.current_surface_info() else {
            return;
        };
        let m = self.current_transform();
        self.apply_aa(ctx);
        unsafe {
            CGContextSaveGState(ctx);
            apply_logical(ctx, w, h, dpi, m);
            match brush.brush_kind() {
                BrushKind::Solid(c) => {
                    build(ctx);
                    CGContextSetRGBFillColor(ctx, c.r as f64, c.g as f64, c.b as f64, c.a as f64);
                    CGContextFillPath(ctx);
                }
                BrushKind::Linear { start, end, stops } => {
                    build(ctx);
                    CGContextClip(ctx);
                    let grad = gradient_collection(&stops);
                    if !grad.is_null() {
                        CGContextDrawLinearGradient(
                            ctx,
                            grad,
                            CGPoint {
                                x: start.X as f64,
                                y: start.Y as f64,
                            },
                            CGPoint {
                                x: end.X as f64,
                                y: end.Y as f64,
                            },
                            kCGGradientDrawsBeforeStartLocation
                                | kCGGradientDrawsAfterEndLocation,
                        );
                        CGGradientRelease(grad);
                    }
                }
                BrushKind::Radial {
                    center,
                    origin_offset,
                    rx,
                    ry,
                    stops,
                } => {
                    build(ctx);
                    CGContextClip(ctx);
                    if rx > 0.0 && ry > 0.0 {
                        CGContextTranslateCTM(ctx, center.X as f64, center.Y as f64);
                        CGContextScaleCTM(ctx, rx as f64, ry as f64);
                        let grad = gradient_collection(&stops);
                        if !grad.is_null() {
                            CGContextDrawRadialGradient(
                                ctx,
                                grad,
                                CGPoint {
                                    x: (origin_offset.X / rx) as f64,
                                    y: (origin_offset.Y / ry) as f64,
                                },
                                0.0,
                                CGPoint { x: 0.0, y: 0.0 },
                                1.0,
                                kCGGradientDrawsBeforeStartLocation
                                    | kCGGradientDrawsAfterEndLocation,
                            );
                            CGGradientRelease(grad);
                        }
                    }
                }
            }
            CGContextRestoreGState(ctx);
        }
    }

    fn stroke_shape(
        &self,
        brush: &ID2D1SolidColorBrush,
        width: f32,
        style: Option<&ID2D1StrokeStyle>,
        build: impl Fn(CGContextRef),
    ) {
        let Some((ctx, w, h, dpi)) = self.current_surface_info() else {
            return;
        };
        let m = self.current_transform();
        self.apply_aa(ctx);
        unsafe {
            CGContextSaveGState(ctx);
            apply_logical(ctx, w, h, dpi, m);
            build(ctx);
            apply_stroke(ctx, brush.0.color.get(), width, style.map(|s| &*s.0));
            CGContextStrokePath(ctx);
            CGContextRestoreGState(ctx);
        }
    }

    pub unsafe fn FillRectangle<B: BrushLike + ?Sized>(
        &self,
        rect: &D2D_RECT_F,
        brush: &B,
    ) {
        let r = *rect;
        self.fill_shape(brush, move |ctx| unsafe { CGContextAddRect(ctx, to_cgrect(r)) });
    }

    pub unsafe fn DrawRectangle(
        &self,
        rect: &D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
        strokewidth: f32,
        strokestyle: Option<&ID2D1StrokeStyle>,
    ) {
        let r = *rect;
        self.stroke_shape(brush, strokewidth, strokestyle, move |ctx| unsafe {
            CGContextAddRect(ctx, to_cgrect(r))
        });
    }

    pub unsafe fn FillRoundedRectangle<B: BrushLike + ?Sized>(
        &self,
        roundedrect: &D2D1_ROUNDED_RECT,
        brush: &B,
    ) {
        let rr = *roundedrect;
        self.fill_shape(brush, move |ctx| add_rounded_rect(ctx, rr));
    }

    pub unsafe fn DrawRoundedRectangle(
        &self,
        roundedrect: &D2D1_ROUNDED_RECT,
        brush: &ID2D1SolidColorBrush,
        strokewidth: f32,
        strokestyle: Option<&ID2D1StrokeStyle>,
    ) {
        let rr = *roundedrect;
        self.stroke_shape(brush, strokewidth, strokestyle, move |ctx| {
            add_rounded_rect(ctx, rr)
        });
    }

    pub unsafe fn FillEllipse<B: BrushLike + ?Sized>(
        &self,
        ellipse: &D2D1_ELLIPSE,
        brush: &B,
    ) {
        let e = *ellipse;
        self.fill_shape(brush, move |ctx| unsafe {
            CGContextAddEllipseInRect(ctx, ellipse_cgrect(e));
        });
    }

    pub unsafe fn DrawEllipse(
        &self,
        ellipse: &D2D1_ELLIPSE,
        brush: &ID2D1SolidColorBrush,
        strokewidth: f32,
        strokestyle: Option<&ID2D1StrokeStyle>,
    ) {
        let e = *ellipse;
        self.stroke_shape(brush, strokewidth, strokestyle, move |ctx| unsafe {
            CGContextAddEllipseInRect(ctx, ellipse_cgrect(e));
        });
    }

    pub unsafe fn DrawLine(
        &self,
        point0: Vector2,
        point1: Vector2,
        brush: &ID2D1SolidColorBrush,
        strokewidth: f32,
        strokestyle: Option<&ID2D1StrokeStyle>,
    ) {
        self.stroke_shape(brush, strokewidth, strokestyle, move |ctx| unsafe {
            CGContextMoveToPoint(ctx, point0.X as f64, point0.Y as f64);
            CGContextAddLineToPoint(ctx, point1.X as f64, point1.Y as f64);
        });
    }

    pub unsafe fn DrawGeometry(
        &self,
        geometry: &ID2D1PathGeometry,
        brush: &ID2D1SolidColorBrush,
        strokewidth: f32,
        strokestyle: Option<&ID2D1StrokeStyle>,
    ) {
        let path = geometry.to_cgpath();
        if path.is_null() {
            return;
        }
        self.stroke_shape(brush, strokewidth, strokestyle, move |ctx| unsafe {
            CGContextAddPath(ctx, path);
            CGPathRelease(path);
        });
    }

    pub unsafe fn FillGeometry<B: BrushLike + ?Sized>(
        &self,
        geometry: &ID2D1PathGeometry,
        brush: &B,
        _opacitybrush: Option<&ID2D1SolidColorBrush>,
    ) {
        let path = geometry.to_cgpath();
        if path.is_null() {
            return;
        }
        self.fill_shape(brush, move |ctx| unsafe {
            CGContextAddPath(ctx, path);
            CGPathRelease(path);
        });
    }

    pub unsafe fn DrawBitmap(
        &self,
        bitmap: &ID2D1Bitmap,
        destinationrectangle: Option<&D2D_RECT_F>,
        opacity: f32,
        _interpolationmode: D2D1_BITMAP_INTERPOLATION_MODE,
        _sourcerectangle: Option<&D2D_RECT_F>,
    ) {
        if let Some((ctx, w, h, dpi)) = self.current_surface_info() {
            let m = self.current_transform();
            let dest = destinationrectangle.copied().unwrap_or(D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: bitmap.0.width as f32 * 96.0 / dpi,
                bottom: bitmap.0.height as f32 * 96.0 / dpi,
            });
            unsafe { CGContextSetInterpolationQuality(ctx, 3) };
            draw_image_logical(
                ctx,
                w,
                h,
                dpi,
                m,
                dest,
                bitmap.0.image,
                opacity,
            );
        }
    }

    pub unsafe fn DrawTextLayout(
        &self,
        origin: Vector2,
        textlayout: &IDWriteTextLayout,
        defaultfillbrush: &ID2D1SolidColorBrush,
        options: D2D1_DRAW_TEXT_OPTIONS,
    ) {
        let Some((ctx, w, h, dpi)) = self.current_surface_info() else {
            return;
        };
        let color = defaultfillbrush.0.color.get();
        let lines = layout_lines(textlayout, Some(color));
        if lines.is_empty() {
            return;
        }
        let m = self.current_transform();
        let s = (dpi / 96.0) as f64;
        unsafe {
            CGContextSaveGState(ctx);
            if options.0 & D2D1_DRAW_TEXT_OPTIONS_CLIP.0 != 0 {
                apply_logical(ctx, w, h, dpi, m);
                let (lw, lh) = textlayout.box_size();
                CGContextClipToRect(
                    ctx,
                    to_cgrect(D2D_RECT_F {
                        left: origin.X,
                        top: origin.Y,
                        right: origin.X + lw,
                        bottom: origin.Y + lh,
                    }),
                );
            }
            for line in &lines {
                let lx = origin.X + line.x;
                let ly = origin.Y + line.baseline_from_top;
                let bx = m.M11 * lx + m.M21 * ly + m.M31;
                let by = m.M12 * lx + m.M22 * ly + m.M32;
                let tm = CGAffineTransform {
                    a: s * m.M11 as f64,
                    b: -s * m.M12 as f64,
                    c: -s * m.M21 as f64,
                    d: s * m.M22 as f64,
                    tx: s * bx as f64,
                    ty: h as f64 - s * by as f64,
                };
                set_ctm(ctx, tm);
                CGContextSetTextMatrix(
                    ctx,
                    CGAffineTransform {
                        a: 1.0,
                        b: 0.0,
                        c: 0.0,
                        d: 1.0,
                        tx: 0.0,
                        ty: 0.0,
                    },
                );
                CGContextSetTextPosition(ctx, 0.0, 0.0);
                CGContextSetRGBFillColor(
                    ctx,
                    color.r as f64,
                    color.g as f64,
                    color.b as f64,
                    color.a as f64,
                );
                CTLineDraw(line.line.0, ctx);
            }
            CGContextRestoreGState(ctx);
        }
    }
}

fn apply_stroke(
    ctx: CGContextRef,
    color: D2D1_COLOR_F,
    width: f32,
    style: Option<&StrokeStyleInner>,
) {
    unsafe {
        CGContextSetRGBStrokeColor(ctx, color.r as f64, color.g as f64, color.b as f64, color.a as f64);
        CGContextSetLineWidth(ctx, width.max(0.1) as f64);
        let mut dash_lengths: Vec<f64> = Vec::new();
        if let Some(s) = style {
            CGContextSetLineCap(
                ctx,
                if s.props.startCap == D2D1_CAP_STYLE_ROUND {
                    1
                } else {
                    0
                },
            );
            CGContextSetLineJoin(
                ctx,
                if s.props.lineJoin == D2D1_LINE_JOIN_ROUND {
                    1
                } else {
                    0
                },
            );
            CGContextSetMiterLimit(ctx, s.props.miterLimit.max(1.0) as f64);
            if !s.dashes.is_empty() {
                dash_lengths = s
                    .dashes
                    .iter()
                    .map(|d| (d.max(0.01) * width) as f64)
                    .collect();
            }
        } else {
            CGContextSetLineCap(ctx, 0);
            CGContextSetLineJoin(ctx, 0);
        }
        if dash_lengths.is_empty() {
            CGContextSetLineDash(ctx, 0.0, ptr::null(), 0);
        } else {
            CGContextSetLineDash(
                ctx,
                0.0,
                dash_lengths.as_ptr(),
                dash_lengths.len(),
            );
        }
    }
}

fn to_cgrect(r: D2D_RECT_F) -> CGRect {
    CGRect {
        origin: CGPoint {
            x: r.left as f64,
            y: r.top as f64,
        },
        size: CGSize {
            width: (r.right - r.left).max(0.0) as f64,
            height: (r.bottom - r.top).max(0.0) as f64,
        },
    }
}

fn ellipse_cgrect(e: D2D1_ELLIPSE) -> CGRect {
    CGRect {
        origin: CGPoint {
            x: (e.point.X - e.radiusX) as f64,
            y: (e.point.Y - e.radiusY) as f64,
        },
        size: CGSize {
            width: (e.radiusX * 2.0).max(0.0) as f64,
            height: (e.radiusY * 2.0).max(0.0) as f64,
        },
    }
}

fn add_rounded_rect(ctx: CGContextRef, rr: D2D1_ROUNDED_RECT) {
    let x0 = rr.rect.left as f64;
    let y0 = rr.rect.top as f64;
    let w = (rr.rect.right - rr.rect.left).max(0.0) as f64;
    let h = (rr.rect.bottom - rr.rect.top).max(0.0) as f64;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = (rr.radiusX.min(rr.radiusY) as f64).min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.05 {
        unsafe { CGContextAddRect(ctx, to_cgrect(rr.rect)) };
        return;
    }
    let k = 0.552_284_749_830_793_6;
    let x1 = x0 + w;
    let y1 = y0 + h;
    unsafe {
        CGContextMoveToPoint(ctx, x0 + r, y0);
        CGContextAddLineToPoint(ctx, x1 - r, y0);
        CGContextAddCurveToPoint(
            ctx,
            x1 - r + r * k,
            y0,
            x1,
            y0 + r - r * k,
            x1,
            y0 + r,
        );
        CGContextAddLineToPoint(ctx, x1, y1 - r);
        CGContextAddCurveToPoint(
            ctx,
            x1,
            y1 - r + r * k,
            x1 - r + r * k,
            y1,
            x1 - r,
            y1,
        );
        CGContextAddLineToPoint(ctx, x0 + r, y1);
        CGContextAddCurveToPoint(
            ctx,
            x0 + r - r * k,
            y1,
            x0,
            y1 - r + r * k,
            x0,
            y1 - r,
        );
        CGContextAddLineToPoint(ctx, x0, y0 + r);
        CGContextAddCurveToPoint(
            ctx,
            x0,
            y0 + r - r * k,
            x0 + r - r * k,
            y0,
            x0 + r,
            y0,
        );
        CGContextClosePath(ctx);
    }
}

#[derive(Clone)]
enum PathCmd {
    Move(Vector2),
    Line(Vector2),
    Cubic(Vector2, Vector2, Vector2),
    Arc(Vector2, D2D1_ARC_SEGMENT),
    Close,
}

pub struct ID2D1PathGeometry {
    cmds: Rc<RefCell<Vec<PathCmd>>>,
}

impl Clone for ID2D1PathGeometry {
    fn clone(&self) -> Self {
        Self {
            cmds: Rc::clone(&self.cmds),
        }
    }
}

impl ID2D1PathGeometry {
    pub unsafe fn Open(&self) -> Result<ID2D1GeometrySink> {
        self.cmds.borrow_mut().clear();
        Ok(ID2D1GeometrySink {
            cmds: Rc::clone(&self.cmds),
            current: Cell::new(Vector2::default()),
        })
    }

    fn to_cgpath(&self) -> CGPathRef {
        unsafe {
            let path = CGPathCreateMutable();
            if path.is_null() {
                return path;
            }
            let cmds = self.cmds.borrow();
            let mut cur = (0.0_f64, 0.0_f64);
            for cmd in cmds.iter() {
                match *cmd {
                    PathCmd::Move(p) => {
                        cur = (p.X as f64, p.Y as f64);
                        CGPathMoveToPoint(path, ptr::null(), cur.0, cur.1);
                    }
                    PathCmd::Line(p) => {
                        cur = (p.X as f64, p.Y as f64);
                        CGPathAddLineToPoint(path, ptr::null(), cur.0, cur.1);
                    }
                    PathCmd::Cubic(p1, p2, p3) => {
                        CGPathAddCurveToPoint(
                            path,
                            ptr::null(),
                            p1.X as f64,
                            p1.Y as f64,
                            p2.X as f64,
                            p2.Y as f64,
                            p3.X as f64,
                            p3.Y as f64,
                        );
                        cur = (p3.X as f64, p3.Y as f64);
                    }
                    PathCmd::Arc(_, seg) => {
                        let curves = arc_cubics(cur, seg);
                        for (c1, c2, end) in curves {
                            CGPathAddCurveToPoint(path, ptr::null(), c1.0, c1.1, c2.0, c2.1, end.0, end.1);
                            cur = end;
                        }
                    }
                    PathCmd::Close => {
                        CGPathCloseSubpath(path);
                    }
                }
            }
            path
        }
    }
}

pub struct ID2D1GeometrySink {
    cmds: Rc<RefCell<Vec<PathCmd>>>,
    current: Cell<Vector2>,
}

impl ID2D1GeometrySink {
    pub fn BeginFigure(&self, point: Vector2, _figurebegin: D2D1_FIGURE_BEGIN) {
        self.cmds.borrow_mut().push(PathCmd::Move(point));
        self.current.set(point);
    }

    pub fn AddLine(&self, point: Vector2) {
        self.cmds.borrow_mut().push(PathCmd::Line(point));
        self.current.set(point);
    }

    pub fn AddBezier(&self, bezier: &D2D1_BEZIER_SEGMENT) {
        self.cmds
            .borrow_mut()
            .push(PathCmd::Cubic(bezier.point1, bezier.point2, bezier.point3));
        self.current.set(bezier.point3);
    }

    pub fn AddArc(&self, arc: &D2D1_ARC_SEGMENT) {
        let from = self.current.get();
        self.cmds.borrow_mut().push(PathCmd::Arc(from, *arc));
        self.current.set(arc.point);
    }

    pub fn EndFigure(&self, figureend: D2D1_FIGURE_END) {
        if figureend == D2D1_FIGURE_END_CLOSED {
            self.cmds.borrow_mut().push(PathCmd::Close);
        }
    }

    pub fn Close(&self) -> Result<()> {
        Ok(())
    }
}

fn arc_cubics(from: (f64, f64), seg: D2D1_ARC_SEGMENT) -> Vec<((f64, f64), (f64, f64), (f64, f64))> {
    let (x0, y0) = from;
    let (x1, y1) = (seg.point.X as f64, seg.point.Y as f64);
    let mut rx = (seg.size.width as f64).abs();
    let mut ry = (seg.size.height as f64).abs();
    let end = (x1, y1);
    if (x1 - x0).abs() < 1e-9 && (y1 - y0).abs() < 1e-9 {
        return Vec::new();
    }
    if rx < 1e-6 || ry < 1e-6 {
        return vec![((x0, y0), (x1, y1), end)];
    }
    let phi = (seg.rotationAngle as f64).to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx2 = (x0 - x1) * 0.5;
    let dy2 = (y0 - y1) * 0.5;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
    let den = (rx * rx * y1p * y1p + ry * ry * x1p * x1p).max(1e-12);
    let large = seg.arcSize == D2D1_ARC_SIZE_LARGE;
    let sweep = seg.sweepDirection == D2D1_SWEEP_DIRECTION_CLOCKWISE;
    let sign = if large != sweep { 1.0 } else { -1.0 };
    let coef = sign * (num / den).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);
    let cx = cos_phi * cxp - sin_phi * cyp + (x0 + x1) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (y0 + y1) * 0.5;

    let angle_of = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let theta1 = angle_of(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let mut dtheta = angle_of(
        (x1p - cxp) / rx,
        (y1p - cyp) / ry,
        (-x1p - cxp) / rx,
        (-y1p - cyp) / ry,
    );
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f64::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f64::consts::TAU;
    }
    let segments = (dtheta.abs() / (std::f64::consts::FRAC_PI_2 + 1e-6)).ceil() as usize;
    let segments = segments.max(1);
    let delta = dtheta / segments as f64;
    let alpha = 4.0 / 3.0 * (delta / 4.0).tan();
    let map_pt = |lx: f64, ly: f64| -> (f64, f64) {
        let ex = lx * rx;
        let ey = ly * ry;
        (cx + cos_phi * ex - sin_phi * ey, cy + sin_phi * ex + cos_phi * ey)
    };
    let mut out = Vec::with_capacity(segments);
    let mut a0 = theta1;
    for _ in 0..segments {
        let a1 = a0 + delta;
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        let p1 = map_pt(c0 - alpha * s0, s0 + alpha * c0);
        let p2 = map_pt(c1 + alpha * s1, s1 - alpha * c1);
        let pe = map_pt(c1, s1);
        out.push((p1, p2, pe));
        a0 = a1;
    }
    out
}

unsafe fn present_image_to_view(hwnd: crate::Win32::Foundation::HWND, image: CGImageRef, scale: f32) {
    unsafe {
        if crate::windowing::is_synthetic_hwnd(hwnd) {
            return;
        }
        let view = hwnd.0 as id;
        if view.is_null() {
            return;
        }
        msg_bool_arg(view, b"setWantsLayer:\0", true);
        let layer = msg0_ret(view, b"layer\0");
        if layer.is_null() {
            return;
        }
        let cls = objc_getClass(b"CATransaction\0".as_ptr().cast());
        msg_bool_arg(cls, b"setDisableActions:\0", true);
        msg_f64_arg(layer, b"setContentsScale:\0", (scale as f64).max(0.1));
        msg_id_arg(layer, b"setContents:\0", image as id);
        msg0_void(cls, b"commit\0");
    }
}
