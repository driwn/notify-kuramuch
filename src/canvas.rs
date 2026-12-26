//! A picture in memory drawn by Direct2D in software mode: colour emoji for about 4 MB, the GPU mode
//! takes about 30 MB.
use crate::layout::Rect;
use std::{cell::Cell, ffi::c_void, mem::size_of};
use windows::{
    core::*,
    Foundation::Numerics::Matrix3x2,
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::*, Direct2D::*, DirectWrite::*, Dxgi::Common::*, Gdi::*},
    },
};

pub type Rgb = u32;
pub type Font = IDWriteTextFormat;

pub const STILL: Matrix3x2 = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 };

pub struct Canvas {
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    write: IDWriteFactory,
    round: ID2D1StrokeStyle,
    /// One for everything: a new brush for every line would be hundreds of them in each frame.
    ink: ID2D1SolidColorBrush,
    pub dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    /// Applied after every other transform: small copies of the cat.
    base: Cell<Matrix3x2>,
    /// Opacity of everything drawn at the moment.
    pub alpha: Cell<f32>,
    pub scale: f32,
    /// Size in real pixels.
    pub size: (i32, i32),
}

/// Applies `a` first, then `b`.
pub fn then(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

pub fn pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn edges(r: &Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

impl Canvas {
    /// The size is in units of 1/96 inch, `scale` is how many pixels there are in one.
    pub fn new(width: f32, height: f32, scale: f32) -> Result<Self> {
        let size = ((width * scale).ceil() as i32, (height * scale).ceil() as i32);
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.0,
                    biHeight: -size.1,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                ..Default::default()
            })?;
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.0,
                    ..Default::default()
                },
                None,
            )?;
            let ink = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(HDC::default(), &info, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0)?;
            let dc = CreateCompatibleDC(HDC::default());
            SelectObject(dc, HGDIOBJ(bitmap.0));
            Ok(Self {
                factory,
                target,
                write,
                round,
                ink,
                dc,
                bitmap,
                bits: bits as *mut u8,
                base: Cell::new(STILL),
                alpha: Cell::new(1.0),
                scale,
                size,
            })
        }
    }

    pub fn font(&self, bold: bool, px: f32, wrap: bool) -> Result<Font> {
        let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        unsafe {
            let f =
                self.write.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, px, w!("ru-ru"))?;
            if !wrap {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            let dots = self.write.CreateEllipsisTrimmingSign(&f)?;
            f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &dots)?;
            Ok(f)
        }
    }

    /// Premultiplied BGRA rows of the whole picture.
    pub fn pixels(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, (self.size.0 * self.size.1 * 4) as usize)
        }
    }

    /// Runs the drawing. With `only`, everything outside of that part stays as it is.
    pub fn draw(&self, only: Option<Rect>, f: impl FnOnce() -> Result<()>) -> Result<()> {
        let t = &self.target;
        unsafe {
            t.BindDC(self.dc, &RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 })?;
            t.BeginDraw();
            t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            if let Some(r) = &only {
                t.PushAxisAlignedClip(&edges(r), D2D1_ANTIALIAS_MODE_ALIASED);
            }
            t.Clear(Some(&D2D1_COLOR_F::default()));
            let done = f();
            self.alpha.set(1.0);
            if only.is_some() {
                t.PopAxisAlignedClip();
            }
            t.EndDraw(None, None).and(done)
        }
    }

    pub fn transform(&self, m: Matrix3x2) {
        unsafe { self.target.SetTransform(&then(m, self.base.get())) };
    }

    /// Draws something `k` times its size, with its corner at the given point.
    pub fn sized(&self, k: f32, x: f32, y: f32, f: impl FnOnce() -> Result<()>) -> Result<()> {
        self.base.set(Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y });
        self.transform(STILL);
        let done = f();
        self.base.set(STILL);
        self.transform(STILL);
        done
    }

    fn brush(&self, c: Rgb) -> &ID2D1SolidColorBrush {
        let part = |shift: u32| (c >> shift & 255) as f32 / 255.0;
        unsafe { self.ink.SetColor(&D2D1_COLOR_F { r: part(16), g: part(8), b: part(0), a: self.alpha.get() }) };
        &self.ink
    }

    fn rounded(r: &Rect, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: edges(r), radiusX: radius, radiusY: radius }
    }

    pub fn fill(&self, r: &Rect, radius: f32, c: Rgb) -> Result<()> {
        unsafe { self.target.FillRoundedRectangle(&Self::rounded(r, radius), self.brush(c)) };
        Ok(())
    }

    /// Filled, without softened edges.
    pub fn block(&self, r: &Rect, c: Rgb) -> Result<()> {
        unsafe {
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            self.target.FillRectangle(&edges(r), self.brush(c));
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        Ok(())
    }

    /// Filled, with a thin border.
    pub fn panel(&self, r: &Rect, radius: f32, c: Rgb, border: Rgb, width: f32) -> Result<()> {
        self.fill(r, radius, c)?;
        self.outline(r, radius, border, width)
    }

    pub fn outline(&self, r: &Rect, radius: f32, c: Rgb, width: f32) -> Result<()> {
        unsafe { self.target.DrawRoundedRectangle(&Self::rounded(r, radius), self.brush(c), width, &self.round) };
        Ok(())
    }

    pub fn text(&self, s: &str, f: &Font, r: Rect, c: Rgb) -> Result<()> {
        let u: Vec<u16> = s.encode_utf16().collect();
        let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP;
        unsafe { self.target.DrawText(&u, f, &edges(&r), self.brush(c), options, DWRITE_MEASURING_MODE_NATURAL) };
        Ok(())
    }

    /// Width and height that the text takes when it is not wider than `width`.
    pub fn measure(&self, s: &str, f: &Font, width: f32) -> Result<(f32, f32)> {
        let u: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.write.CreateTextLayout(&u, f, width, 10_000.0)?.GetMetrics(&mut m)? };
        Ok((m.width.ceil(), m.height.ceil()))
    }

    pub fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: Rgb) -> Result<()> {
        unsafe { self.target.DrawLine(pt(a.0, a.1), pt(b.0, b.1), self.brush(c), w, &self.round) };
        Ok(())
    }

    pub fn oval(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgb) -> Result<()> {
        unsafe { self.target.FillEllipse(&D2D1_ELLIPSE { point: pt(cx, cy), radiusX: rx, radiusY: ry }, self.brush(c)) };
        Ok(())
    }

    /// Puts ready pixels, premultiplied BGRA, into the rectangle.
    pub fn picture(&self, r: &Rect, (w, h): (usize, usize), pixels: &[u8]) -> Result<()> {
        let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
        let about = D2D1_BITMAP_PROPERTIES { pixelFormat: format, dpiX: 96.0, dpiY: 96.0 };
        assert_eq!(pixels.len(), w * h * 4);
        unsafe {
            let size = D2D_SIZE_U { width: w as u32, height: h as u32 };
            let b = self.target.CreateBitmap(size, Some(pixels.as_ptr().cast()), w as u32 * 4, &about)?;
            self.target.DrawBitmap(&b, Some(&edges(r)), self.alpha.get(), D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
        Ok(())
    }

    /// How many real pixels one unit takes now.
    pub fn density(&self) -> f32 {
        self.scale * self.base.get().M11
    }

    /// Filled polygon; `round` is how wide its rounded border is.
    pub fn shape(&self, points: &[(f32, f32)], round: f32, c: Rgb) -> Result<()> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let s = g.Open()?;
            s.BeginFigure(pt(points[0].0, points[0].1), D2D1_FIGURE_BEGIN_FILLED);
            for q in &points[1..] {
                s.AddLine(pt(q.0, q.1));
            }
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            s.Close()?;
            let b = self.brush(c);
            self.target.FillGeometry(&g, b, None);
            self.target.DrawGeometry(&g, b, round, &self.round);
        }
        Ok(())
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
        }
    }
}
