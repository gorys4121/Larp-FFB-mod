//! Lightweight SDF anti-aliased 32-bit BGRA surface renderer for HUD & F8 Menu.
//! Zero external dependencies; renders smooth rounded cards, gradients, glowing arcs & ticks
//! directly into a `CreateDIBSection` bitmap, while keeping crisp ClearType GDI text on top.

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HALFTONE, HDC, HGDIOBJ, SRCCOPY,
    SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt,
};

/// Converts `0xRRGGBB` to Win32 GDI `COLORREF` (`0x00BBGGRR`).
#[inline]
pub const fn rgb_to_cref(rgb: u32) -> u32 {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    (b << 16) | (g << 8) | r
}

#[inline]
pub fn lerp_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ar = ((a >> 16) & 0xFF) as f32;
    let ag = ((a >> 8) & 0xFF) as f32;
    let ab = (a & 0xFF) as f32;
    let br = ((b >> 16) & 0xFF) as f32;
    let bg = ((b >> 8) & 0xFF) as f32;
    let bb = (b & 0xFF) as f32;
    let r = (ar + (br - ar) * t).round() as u32;
    let g = (ag + (bg - ag) * t).round() as u32;
    let bl = (ab + (bb - ab) * t).round() as u32;
    (r << 16) | (g << 8) | bl
}

#[inline]
fn blend_px(dst: u32, src_rgb: u32, a: f32) -> u32 {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.002 {
        return dst;
    }
    if a >= 0.998 {
        return 0xFF00_0000 | (src_rgb & 0x00FF_FFFF);
    }
    let inv = 1.0 - a;
    let dr = ((dst >> 16) & 0xFF) as f32;
    let dg = ((dst >> 8) & 0xFF) as f32;
    let db = (dst & 0xFF) as f32;
    let sr = ((src_rgb >> 16) & 0xFF) as f32;
    let sg = ((src_rgb >> 8) & 0xFF) as f32;
    let sb = (src_rgb & 0xFF) as f32;
    let r = (dr * inv + sr * a).round().clamp(0.0, 255.0) as u32;
    let g = (dg * inv + sg * a).round().clamp(0.0, 255.0) as u32;
    let b = (db * inv + sb * a).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh).max(0.0);
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

#[inline]
fn sd_segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let wx = px - x0;
    let wy = py - y0;
    let len2 = (vx * vx + vy * vy).max(1e-6);
    let t = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
    let dx = wx - vx * t;
    let dy = wy - vy * t;
    (dx * dx + dy * dy).sqrt()
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    hdc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u32,
}

impl Canvas {
    pub fn new(screen_hdc: HDC, w: i32, h: i32) -> Option<Self> {
        let w = w.max(1);
        let h = h.max(1);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mem_dc = CreateCompatibleDC(Some(screen_hdc));
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            if bits.is_null() {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                return None;
            }
            let old = SelectObject(mem_dc, bmp.into());
            Some(Self {
                w,
                h,
                hdc: mem_dc,
                bmp,
                old,
                pixels: bits.cast::<u32>(),
            })
        }
    }

    #[inline]
    pub fn hdc(&self) -> HDC {
        self.hdc
    }

    pub fn present(&self, screen_hdc: HDC) {
        unsafe {
            let _ = BitBlt(screen_hdc, 0, 0, self.w, self.h, Some(self.hdc), 0, 0, SRCCOPY);
        }
    }

    pub fn present_scaled(&self, screen_hdc: HDC, dst_w: i32, dst_h: i32) {
        if dst_w == self.w && dst_h == self.h {
            self.present(screen_hdc);
            return;
        }
        unsafe {
            let _ = SetStretchBltMode(screen_hdc, HALFTONE);
            let _ = SetBrushOrgEx(screen_hdc, 0, 0, None);
            let _ = StretchBlt(
                screen_hdc,
                0,
                0,
                dst_w.max(1),
                dst_h.max(1),
                Some(self.hdc),
                0,
                0,
                self.w,
                self.h,
                SRCCOPY,
            );
        }
    }

    #[inline]
    fn put(&mut self, x: i32, y: i32, rgb: u32, alpha: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || alpha <= 0.002 {
            return;
        }
        unsafe {
            let p = self.pixels.add((y * self.w + x) as usize);
            *p = blend_px(*p, rgb, alpha);
        }
    }

    pub fn clear(&mut self, rgb: u32) {
        let px = 0xFF00_0000 | (rgb & 0x00FF_FFFF);
        let n = (self.w * self.h) as usize;
        unsafe {
            std::slice::from_raw_parts_mut(self.pixels, n).fill(px);
        }
    }

    pub fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32, alpha: f32) {
        let l = x0.max(0);
        let t = y0.max(0);
        let r = x1.min(self.w);
        let b = y1.min(self.h);
        for y in t..b {
            for x in l..r {
                self.put(x, y, rgb, alpha);
            }
        }
    }

    pub fn fill_grad_v(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, top: u32, bot: u32) {
        let l = x0.max(0);
        let t = y0.max(0);
        let r = x1.min(self.w);
        let b = y1.min(self.h);
        let span = (y1 - y0).max(1) as f32;
        for y in t..b {
            let c = lerp_rgb(top, bot, (y - y0) as f32 / span);
            let px = 0xFF00_0000 | (c & 0x00FF_FFFF);
            for x in l..r {
                unsafe {
                    *self.pixels.add((y * self.w + x) as usize) = px;
                }
            }
        }
    }

    pub fn fill_grad_h(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, left: u32, right: u32, alpha: f32) {
        let l = x0.max(0);
        let t = y0.max(0);
        let r = x1.min(self.w);
        let b = y1.min(self.h);
        let span = (x1 - x0).max(1) as f32;
        for x in l..r {
            let c = lerp_rgb(left, right, (x - x0) as f32 / span);
            for y in t..b {
                self.put(x, y, c, alpha);
            }
        }
    }

    pub fn round_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        fill: u32,
        fill_alpha: f32,
        border: u32,
        border_w: f32,
    ) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let l = ((x0 - border_w - 2.0).floor() as i32).max(0);
        let t = ((y0 - border_w - 2.0).floor() as i32).max(0);
        let r = ((x1 + border_w + 2.0).ceil() as i32).min(self.w);
        let b = ((y1 + border_w + 2.0).ceil() as i32).min(self.h);
        for y in t..b {
            let py = y as f32 + 0.5;
            for x in l..r {
                let px = x as f32 + 0.5;
                let d = sd_round_box(px, py, cx, cy, hw, hh, radius);
                let fill_cov = (0.5 - d).clamp(0.0, 1.0) * fill_alpha;
                if fill_cov > 0.002 {
                    self.put(x, y, fill, fill_cov);
                }
                if border_w > 0.01 {
                    let bd = (d + border_w * 0.5).abs() - border_w * 0.5;
                    let b_cov = (0.5 - bd).clamp(0.0, 1.0);
                    if b_cov > 0.002 {
                        self.put(x, y, border, b_cov);
                    }
                }
            }
        }
    }

    pub fn round_rect_grad_v(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        top: u32,
        bot: u32,
        border: u32,
        border_w: f32,
        sheen_alpha: f32,
    ) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let span = (y1 - y0).max(1.0);
        let l = ((x0 - border_w - 2.0).floor() as i32).max(0);
        let t = ((y0 - border_w - 2.0).floor() as i32).max(0);
        let r = ((x1 + border_w + 2.0).ceil() as i32).min(self.w);
        let b = ((y1 + border_w + 2.0).ceil() as i32).min(self.h);
        for y in t..b {
            let py = y as f32 + 0.5;
            let ty = ((py - y0) / span).clamp(0.0, 1.0);
            let col = lerp_rgb(top, bot, ty);
            let sheen = if sheen_alpha > 0.001 && ty < 0.25 {
                sheen_alpha * (1.0 - ty / 0.25)
            } else {
                0.0
            };
            for x in l..r {
                let px = x as f32 + 0.5;
                let d = sd_round_box(px, py, cx, cy, hw, hh, radius);
                let fill_cov = (0.5 - d).clamp(0.0, 1.0);
                if fill_cov > 0.002 {
                    self.put(x, y, col, fill_cov);
                    if sheen > 0.002 {
                        self.put(x, y, 0xFFFFFF, fill_cov * sheen);
                    }
                }
                if border_w > 0.01 {
                    let bd = (d + border_w * 0.5).abs() - border_w * 0.5;
                    let b_cov = (0.5 - bd).clamp(0.0, 1.0);
                    if b_cov > 0.002 {
                        self.put(x, y, border, b_cov);
                    }
                }
            }
        }
    }

    pub fn circle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        fill: u32,
        fill_alpha: f32,
        border: u32,
        border_w: f32,
    ) {
        let l = ((cx - radius - border_w - 2.0).floor() as i32).max(0);
        let t = ((cy - radius - border_w - 2.0).floor() as i32).max(0);
        let r = ((cx + radius + border_w + 2.0).ceil() as i32).min(self.w);
        let b = ((cy + radius + border_w + 2.0).ceil() as i32).min(self.h);
        for y in t..b {
            let py = y as f32 + 0.5 - cy;
            for x in l..r {
                let px = x as f32 + 0.5 - cx;
                let d = (px * px + py * py).sqrt() - radius;
                let fill_cov = (0.5 - d).clamp(0.0, 1.0) * fill_alpha;
                if fill_cov > 0.002 {
                    self.put(x, y, fill, fill_cov);
                }
                if border_w > 0.01 {
                    let bd = (d + border_w * 0.5).abs() - border_w * 0.5;
                    let b_cov = (0.5 - bd).clamp(0.0, 1.0);
                    if b_cov > 0.002 {
                        self.put(x, y, border, b_cov);
                    }
                }
            }
        }
    }

    pub fn glow_circle(&mut self, cx: f32, cy: f32, radius: f32, color: u32, peak_alpha: f32) {
        let l = ((cx - radius).floor() as i32).max(0);
        let t = ((cy - radius).floor() as i32).max(0);
        let r = ((cx + radius).ceil() as i32).min(self.w);
        let b = ((cy + radius).ceil() as i32).min(self.h);
        let inv_r = 1.0 / radius.max(1.0);
        for y in t..b {
            let py = y as f32 + 0.5 - cy;
            for x in l..r {
                let px = x as f32 + 0.5 - cx;
                let dist = (px * px + py * py).sqrt() * inv_r;
                if dist < 1.0 {
                    let fall = (1.0 - dist) * (1.0 - dist);
                    self.put(x, y, color, fall * peak_alpha);
                }
            }
        }
    }

    pub fn line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, color: u32, alpha: f32) {
        let hr = thick * 0.5;
        let l = ((x0.min(x1) - hr - 2.0).floor() as i32).max(0);
        let t = ((y0.min(y1) - hr - 2.0).floor() as i32).max(0);
        let r = ((x0.max(x1) + hr + 2.0).ceil() as i32).min(self.w);
        let b = ((y0.max(y1) + hr + 2.0).ceil() as i32).min(self.h);
        for y in t..b {
            let py = y as f32 + 0.5;
            for x in l..r {
                let px = x as f32 + 0.5;
                let d = sd_segment(px, py, x0, y0, x1, y1) - hr;
                let cov = (0.5 - d).clamp(0.0, 1.0) * alpha;
                if cov > 0.002 {
                    self.put(x, y, color, cov);
                }
            }
        }
    }

    /// Anti-aliased circular arc sweeping clockwise from `start_deg` (0° = right, 90° = down).
    /// Supports per-angle color callback `color_fn(t)` where `t ∈ [0, 1]` along the full sweep.
    pub fn ring_arc_grad(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thick: f32,
        start_deg: f32,
        sweep_deg: f32,
        fill_frac: f32,
        alpha: f32,
        color_fn: impl Fn(f32) -> u32,
    ) {
        let hr = thick * 0.5;
        let max_r = radius + hr + 2.0;
        let l = ((cx - max_r).floor() as i32).max(0);
        let t = ((cy - max_r).floor() as i32).max(0);
        let r = ((cx + max_r).ceil() as i32).min(self.w);
        let b = ((cy + max_r).ceil() as i32).min(self.h);
        let active_sweep = sweep_deg * fill_frac.clamp(0.0, 1.0);
        if active_sweep <= 0.1 {
            return;
        }
        let s_rad = start_deg.to_radians();
        let e_rad = (start_deg + active_sweep).to_radians();
        let sx = cx + s_rad.cos() * radius;
        let sy = cy + s_rad.sin() * radius;
        let ex = cx + e_rad.cos() * radius;
        let ey = cy + e_rad.sin() * radius;

        for y in t..b {
            let py = y as f32 + 0.5 - cy;
            for x in l..r {
                let px = x as f32 + 0.5 - cx;
                let dist = (px * px + py * py).sqrt();
                let rad_d = (dist - radius).abs() - hr;
                if rad_d > 1.5 {
                    continue;
                }
                let mut ang = py.atan2(px).to_degrees();
                // Normalize angle relative to start_deg into [0, 360)
                let mut rel = (ang - start_deg).rem_euclid(360.0);
                if rel > 358.0 && active_sweep < 350.0 {
                    rel -= 360.0;
                }
                let cov = if rel >= 0.0 && rel <= active_sweep {
                    (0.5 - rad_d).clamp(0.0, 1.0)
                } else {
                    // Rounded caps at start & end
                    let ds = ((x as f32 + 0.5 - sx).powi(2) + (y as f32 + 0.5 - sy).powi(2)).sqrt() - hr;
                    let de = ((x as f32 + 0.5 - ex).powi(2) + (y as f32 + 0.5 - ey).powi(2)).sqrt() - hr;
                    (0.5 - ds.min(de)).clamp(0.0, 1.0)
                };
                if cov > 0.002 {
                    ang = (rel / sweep_deg).clamp(0.0, 1.0);
                    self.put(x, y, color_fn(ang), cov * alpha);
                }
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.hdc);
        }
    }
}
