//! Motorsport Digital Cluster HUD rendered with SDF anti-aliased `gfx::Canvas`.
//! Features smooth radial tachometer arc, glowing shift strip, steering angle bar,
//! modular pedal/FFB bars, 4-corner tire grip diagram, circular G-map & dynamic sizing.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRoundRectRgn, DeleteObject, EndPaint, HDC, InvalidateRect,
    PAINTSTRUCT, SelectObject, SetBkMode, SetTextAlign, SetTextColor, SetWindowRgn, TA_CENTER,
    TA_LEFT, TA_TOP, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GWL_EXSTYLE, GetClientRect,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, LWA_ALPHA, MSG, PM_REMOVE, PeekMessageW,
    PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOWNA,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, ShowWindow, TranslateMessage,
    WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::core::PCWSTR;

use crate::DRIVING_ACTIVE;
use crate::config::{Config, TransmissionMode, get_config, save_config, update_config};
use crate::gearbox::{SHOWN_GEAR, SHOWN_RPM, SHOWN_TOP_RPM, is_cranking, is_grinding, is_stalled};
use crate::gfx::{Canvas, lerp_rgb, rgb_to_cref};
use crate::menu::{
    CRUISE_ACTIVE, FFB_HIST, FFB_HIST_IDX, FFB_HIST_LEN, LIVE_ABS_ACTIVE, LIVE_BRAKE_BITS,
    LIVE_CLIP_PCT_BITS, LIVE_CLUTCH_BITS, LIVE_DRIFT_COMBO, LIVE_DRIFT_DEG_BITS, LIVE_DRIFT_SCORE,
    LIVE_FFB_BITS, LIVE_G_LAT_BITS, LIVE_G_LON_BITS, LIVE_GAS_BITS, LIVE_LAUNCH_S_BITS,
    LIVE_LAUNCH_STATE, LIVE_PEAK_G_BITS, LIVE_QMILE_S_BITS, LIVE_QMILE_TRAP_BITS,
    LIVE_SIGNAL_STATE, LIVE_SPEED_BITS, LIVE_STEER_BITS, LIVE_TC_ACTIVE, LIVE_TIRE_STATES,
    LIVE_VEH_CLASS, LIVE_VMAX_BITS, MENU_OPEN,
};

// Palette in standard 0xRRGGBB hex
const RGB_BG_TOP: u32 = 0x161920;
const RGB_BG_BOT: u32 = 0x0B0D12;
const RGB_HEADER_TOP: u32 = 0x1F242E;
const RGB_HEADER_BOT: u32 = 0x14181F;
const RGB_CARD_TOP: u32 = 0x1C2028;
const RGB_CARD_BOT: u32 = 0x12151B;
const RGB_BORDER: u32 = 0x343B48;
const RGB_BORDER_SOFT: u32 = 0x262B35;
const RGB_TRACK: u32 = 0x232833;
const RGB_TXT: u32 = 0xF2F5F9;
const RGB_MUTED: u32 = 0x8B94A4;
const RGB_DIM: u32 = 0x5A6272;
const RGB_ACCENT: u32 = 0xFF9F1C;   // motorsport amber
const RGB_BLUE: u32 = 0x38BDF8;     // electric sky blue
const RGB_CYAN: u32 = 0x22E5FF;     // shift flash cyan
const RGB_GREEN: u32 = 0x2EE57D;    // emerald grip/gas
const RGB_RED: u32 = 0xFF3B4E;      // crimson redline/brake
const RGB_GOLD: u32 = 0xFACC15;     // clutch gold

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[derive(Clone, Copy)]
struct Theme {
    bg_top: u32,
    bg_bot: u32,
    hdr_top: u32,
    hdr_bot: u32,
    card_top: u32,
    card_bot: u32,
    border: u32,
    border_soft: u32,
    track: u32,
    txt: u32,
    muted: u32,
    accent: u32,
    blue: u32,
    cyan: u32,
    green: u32,
    red: u32,
}

fn pick_theme(id: u8) -> Theme {
    match id {
        1 => Theme { // Vice Neon
            bg_top: 0x1A102B,
            bg_bot: 0x0C0716,
            hdr_top: 0x2B1542,
            hdr_bot: 0x170D28,
            card_top: 0x221438,
            card_bot: 0x120A20,
            border: 0x6D2D8A,
            border_soft: 0x3C1D56,
            track: 0x29183D,
            txt: 0xFAF5FF,
            muted: 0xC1A8D9,
            accent: 0xFF2EA6,
            blue: 0x00E5FF,
            cyan: 0x38F9D7,
            green: 0x00F5A0,
            red: 0xFF2E63,
        },
        2 => Theme { // GT3 Pro (high-contrast race cluster)
            bg_top: 0x121417,
            bg_bot: 0x08090B,
            hdr_top: 0x1B1F24,
            hdr_bot: 0x101216,
            card_top: 0x181B20,
            card_bot: 0x0E1014,
            border: 0x525B66,
            border_soft: 0x2B313A,
            track: 0x20252C,
            txt: 0xFFFFFF,
            muted: 0x9AA5B1,
            accent: 0xC6FF00,
            blue: 0x00B8FF,
            cyan: 0x00FFD1,
            green: 0x00E676,
            red: 0xFF1744,
        },
        _ => Theme { // Obsidian Carbon (default) + Compact Pill palette
            bg_top: RGB_BG_TOP,
            bg_bot: RGB_BG_BOT,
            hdr_top: RGB_HEADER_TOP,
            hdr_bot: RGB_HEADER_BOT,
            card_top: RGB_CARD_TOP,
            card_bot: RGB_CARD_BOT,
            border: RGB_BORDER,
            border_soft: RGB_BORDER_SOFT,
            track: RGB_TRACK,
            txt: RGB_TXT,
            muted: RGB_MUTED,
            accent: RGB_ACCENT,
            blue: RGB_BLUE,
            cyan: RGB_CYAN,
            green: RGB_GREEN,
            red: RGB_RED,
        },
    }
}

fn hud_dimensions(cfg: &Config) -> (i32, i32) {
    if cfg.hud_theme == 3 {
        return (236, 70); // Compact Pill
    }
    let mut telem_w = 0;
    if cfg.hud_telemetry {
        if cfg.hud_pedals { telem_w += 68; }
        if cfg.hud_tires { telem_w += 48; }
        if cfg.hud_g_meter { telem_w += 58; }
        if cfg.hud_ffb_graph { telem_w += 72; }
    }
    let w = if telem_w > 0 { 262 + telem_w } else { 248 };
    let base_h = if cfg.hud_shift_strip { 142 } else { 118 };
    let h = if cfg.hud_stats { base_h + 22 } else { base_h };
    (w, h)
}

fn hud_scaled_dims(cfg: &Config) -> (i32, i32, i32, i32) {
    let (bw, bh) = hud_dimensions(cfg);
    let sc = cfg.hud_scale.clamp(0.75, 1.50);
    (bw, bh, ((bw as f32) * sc).round() as i32, ((bh as f32) * sc).round() as i32)
}

fn hud_origin(cfg: &Config, sw: i32, sh: i32, w: i32, h: i32) -> (i32, i32) {
    if cfg.hud_custom_x >= 0 && cfg.hud_custom_y >= 0 {
        return (
            cfg.hud_custom_x.clamp(0, (sw - w).max(0)),
            cfg.hud_custom_y.clamp(0, (sh - h).max(0)),
        );
    }
    match cfg.hud_pos {
        1 => (28, sh - h - 36),           // Bottom-Left
        2 => (sw - w - 28, 28),           // Top-Right
        3 => (28, 28),                    // Top-Left
        4 => ((sw - w) / 2, sh - h - 28), // Bottom-Center
        5 => ((sw - w) / 2, 24),          // Top-Center
        _ => (sw - w - 28, sh - h - 36),  // Bottom-Right
    }
}

static DRAGGING: AtomicBool = AtomicBool::new(false);
static DRAG_OFF_X: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static DRAG_OFF_Y: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

fn make_font(face: &str, size: i32, weight: i32, italic: bool) -> windows::Win32::Graphics::Gdi::HFONT {
    let name = to_wide(face);
    unsafe {
        CreateFontW(
            size,
            0,
            0,
            0,
            weight,
            u32::from(italic),
            0,
            0,
            windows::Win32::Graphics::Gdi::FONT_CHARSET(0),
            windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_QUALITY(5),
            0,
            PCWSTR(name.as_ptr()),
        )
    }
}

fn draw_text(hdc: HDC, x: i32, y: i32, text: &str, rgb: u32) {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let _ = SetTextColor(hdc, COLORREF(rgb_to_cref(rgb)));
        let _ = TextOutW(hdc, x, y, &w);
    }
}

fn draw_text_centered(hdc: HDC, cx: i32, y: i32, text: &str, rgb: u32) {
    unsafe {
        SetTextAlign(hdc, TA_CENTER | TA_TOP);
        draw_text(hdc, cx, y, text, rgb);
        SetTextAlign(hdc, TA_LEFT | TA_TOP);
    }
}

#[inline]
fn rpm_ramp(t: f32) -> u32 {
    if t < 0.58 {
        lerp_rgb(RGB_GREEN, RGB_ACCENT, t / 0.58)
    } else {
        lerp_rgb(RGB_ACCENT, RGB_RED, (t - 0.58) / 0.42)
    }
}

unsafe extern "system" fn hud_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let screen_hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let cfg = get_config();
            let (w, h) = hud_dimensions(&cfg);
            let dst_w = rc.right.max(1);
            let dst_h = rc.bottom.max(1);

            let Some(mut cv) = Canvas::new(screen_hdc, w, h) else {
                unsafe { let _ = EndPaint(hwnd, &ps); }
                return LRESULT(0);
            };
            let speed_ms = f32::from_bits(LIVE_SPEED_BITS.load(Relaxed));
            let speed_val = if cfg.hud_mph {
                (speed_ms * 2.236_94).round() as i32
            } else {
                (speed_ms * 3.6).round() as i32
            };
            let unit = if cfg.hud_mph { "MPH" } else { "KM/H" };

            let rpm = f32::from_bits(SHOWN_RPM.load(Relaxed)).max(0.0);
            let top_rpm = f32::from_bits(SHOWN_TOP_RPM.load(Relaxed)).max(6500.0);
            let rpm_frac = (rpm / top_rpm).clamp(0.0, 1.0);

            let gear_str = match SHOWN_GEAR.load(Relaxed) {
                0 => "R".to_owned(),
                -1 => "N".to_owned(),
                g if g > 0 => format!("{g}"),
                _ => "A".to_owned(),
            };

            let stalled = is_stalled();
            let grinding = is_grinding();
            let cranking = is_cranking();
            let shift_flash = rpm_frac >= 0.88
                && !stalled
                && !grinding
                && ((std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() / 80)
                    .unwrap_or(0))
                    % 2
                    == 0);

            let th = pick_theme(cfg.hud_theme);
            let blink_on = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() / 380)
                .unwrap_or(0))
                % 2
                == 0;
            let sig = LIVE_SIGNAL_STATE.load(Relaxed);

            // Compact Pill Mode (Theme 3): ultra-clean minimal floating cluster.
            if cfg.hud_theme == 3 {
                cv.clear(th.bg_bot);
                cv.round_rect_grad_v(0.5, 0.5, w as f32 - 0.5, h as f32 - 0.5, 16.0, th.bg_top, th.bg_bot, th.border, 1.2, 0.09);
                let pod_c = if stalled || grinding { th.red } else if shift_flash { th.cyan } else { th.accent };
                cv.glow_circle(34.0, 32.0, 26.0, pod_c, 0.25);
                cv.circle(34.0, 32.0, 21.0, 0x0E1117, 0.96, pod_c, 1.8);
                let segs = 12;
                let seg_w = (w as f32 - 24.0 - 3.0 * (segs - 1) as f32) / segs as f32;
                let lit = ((rpm_frac * segs as f32).round() as i32).clamp(0, segs);
                for i in 0..segs {
                    let sx = 12.0 + i as f32 * (seg_w + 3.0);
                    let col = if shift_flash { th.cyan } else if i < lit { rpm_ramp(i as f32 / (segs - 1) as f32) } else { th.track };
                    cv.round_rect(sx, 58.0, sx + seg_w, 63.0, 2.0, col, 1.0, 0, 0.0);
                }
                let hdc = cv.hdc();
                let f_gear = make_font("Bahnschrift", 32, 700, false);
                let f_speed = make_font("Bahnschrift", 42, 700, false);
                let f_sm = make_font("Segoe UI", 12, 700, false);
                let old = unsafe {
                    let _ = SetBkMode(hdc, TRANSPARENT);
                    SelectObject(hdc, f_gear.into())
                };
                draw_text_centered(hdc, 34, 15, &gear_str, if stalled || grinding { th.red } else { th.txt });
                unsafe { SelectObject(hdc, f_speed.into()) };
                draw_text(hdc, 68, 10, &format!("{speed_val:3}"), th.txt);
                unsafe { SelectObject(hdc, f_sm.into()) };
                draw_text(hdc, 138, 18, unit, th.muted);
                draw_text(hdc, 138, 34, &format!("{:.0} RPM", rpm), if shift_flash { th.cyan } else { th.accent });
                if blink_on {
                    if sig == 1 || sig == 3 { draw_text_centered(hdc, 206, 16, "\u{25C0}", th.green); }
                    if sig == 2 || sig == 3 { draw_text_centered(hdc, 222, 16, "\u{25B6}", th.green); }
                }
                unsafe {
                    SelectObject(hdc, old);
                    let _ = DeleteObject(f_gear.into());
                    let _ = DeleteObject(f_speed.into());
                    let _ = DeleteObject(f_sm.into());
                }
                cv.present_scaled(screen_hdc, dst_w, dst_h);
                unsafe { let _ = EndPaint(hwnd, &ps); }
                return LRESULT(0);
            }

            // Outer themed glass card with subtle top specular sheen
            cv.clear(th.bg_bot);
            cv.round_rect_grad_v(
                0.5,
                0.5,
                w as f32 - 0.5,
                h as f32 - 0.5,
                14.0,
                th.bg_top,
                th.bg_bot,
                th.border,
                1.2,
                0.08,
            );
            // Subtle header strip
            cv.round_rect_grad_v(
                2.0,
                2.0,
                w as f32 - 2.0,
                28.0,
                12.0,
                th.hdr_top,
                th.hdr_bot,
                th.border_soft,
                0.0,
                0.05,
            );
            cv.fill_grad_v(2, 16, w - 2, 28, lerp_rgb(th.hdr_top, th.hdr_bot, 14.0 / 26.0), th.hdr_bot);
            cv.fill_grad_h(10, 27, w - 10, 28, th.bg_bot, th.accent, 0.35);

            // Accent ambient glow behind the tachometer pod on high RPM / shift
            let tcx = 64.0f32;
            let tcy = 74.0f32;
            let pod_accent = if stalled || grinding {
                th.red
            } else if shift_flash {
                th.cyan
            } else if rpm_frac > 0.80 {
                th.red
            } else {
                th.accent
            };
            let glow_a = if shift_flash { 0.34 } else { 0.08 + rpm_frac * 0.14 };
            cv.glow_circle(tcx, tcy, 52.0, pod_accent, glow_a);

            // Left Pod: Smooth SDF Circular Radial Tachometer + Gear Center
            if cfg.hud_tach {
                cv.circle(tcx, tcy, 41.5, 0x0E1117, 0.90, th.border_soft, 1.0);
                // Full track arc (240 deg sweep clockwise from 150 deg)
                cv.ring_arc_grad(tcx, tcy, 34.5, 6.5, 150.0, 240.0, 1.0, 1.0, |_| RGB_TRACK);
                // Active glowing RPM arc
                if rpm_frac > 0.01 {
                    let active_fn = |t: f32| -> u32 {
                        if shift_flash { RGB_CYAN } else { rpm_ramp(t) }
                    };
                    cv.ring_arc_grad(tcx, tcy, 34.5, 9.5, 150.0, 240.0, rpm_frac, 0.18, active_fn);
                    cv.ring_arc_grad(tcx, tcy, 34.5, 6.5, 150.0, 240.0, rpm_frac, 1.0, active_fn);
                }
                // Subtle tick marks around outer perimeter
                for i in 0..=8 {
                    let frac = i as f32 / 8.0;
                    let rad = (150.0 + frac * 240.0).to_radians();
                    let inner = 39.0;
                    let outer = if i % 2 == 0 { 42.5 } else { 41.0 };
                    let tc = if i >= 7 { RGB_RED } else { RGB_DIM };
                    cv.line_aa(
                        tcx + rad.cos() * inner,
                        tcy + rad.sin() * inner,
                        tcx + rad.cos() * outer,
                        tcy + rad.sin() * outer,
                        if i % 2 == 0 { 1.4 } else { 1.0 },
                        tc,
                        0.85,
                    );
                }
                // Inner gear circle
                cv.circle(tcx, tcy, 23.0, 0x12151C, 0.96, pod_accent, 1.8);
            } else {
                cv.round_rect_grad_v(
                    26.0, 42.0, 102.0, 106.0, 14.0, RGB_CARD_TOP, RGB_CARD_BOT, pod_accent, 1.6, 0.08,
                );
            }

            // Top bar pills
            cv.round_rect(10.0, 6.0, 60.0, 23.0, 6.0, th.track, 1.0, th.border, 1.0);
            if blink_on {
                if sig == 1 || sig == 3 {
                    cv.glow_circle(144.0, 14.5, 9.0, th.green, 0.48);
                }
                if sig == 2 || sig == 3 {
                    cv.glow_circle(160.0, 14.5, 9.0, th.green, 0.48);
                }
            }
            if cranking {
                cv.round_rect(66.0, 6.0, 132.0, 23.0, 6.0, 0x2D2212, 1.0, RGB_ACCENT, 1.0);
            } else if stalled || grinding {
                cv.round_rect(66.0, 6.0, 132.0, 23.0, 6.0, 0x35141A, 1.0, RGB_RED, 1.0);
            } else if CRUISE_ACTIVE.load(Relaxed) {
                cv.round_rect(66.0, 6.0, 122.0, 23.0, 6.0, 0x122E1E, 1.0, RGB_GREEN, 1.0);
            } else if cfg.speed_limiter_kmh >= 20.0 {
                cv.round_rect(66.0, 6.0, 132.0, 23.0, 6.0, 0x2D2212, 1.0, RGB_ACCENT, 1.0);
            }

            // Top-right steering capsule bar
            let steer_norm = f32::from_bits(LIVE_STEER_BITS.load(Relaxed)).clamp(-1.0, 1.0);
            let steer_deg = (steer_norm * cfg.lock_angle * 0.5).round() as i32;
            let bar_r = w as f32 - 12.0;
            let bar_l = (bar_r - 86.0).max(198.0);
            if cfg.hud_steer_bar {
                cv.round_rect(bar_l, 11.0, bar_r, 18.0, 3.5, RGB_TRACK, 1.0, RGB_BORDER_SOFT, 1.0);
                let mid_x = (bar_l + bar_r) * 0.5;
                let half = (bar_r - bar_l - 4.0) * 0.5;
                let sx = mid_x + steer_norm * half;
                let (sl, sr) = if sx >= mid_x { (mid_x, sx) } else { (sx, mid_x) };
                if sr - sl > 1.5 {
                    cv.round_rect(sl, 12.0, sr, 17.0, 2.5, RGB_BLUE, 1.0, RGB_BLUE, 0.0);
                }
                cv.fill_rect(mid_x.round() as i32, 9, mid_x.round() as i32 + 2, 20, RGB_TXT, 0.65);
            }

            // Right Panel: Modular Telemetry Card
            let glat_raw = f32::from_bits(LIVE_G_LAT_BITS.load(Relaxed));
            let glon_raw = f32::from_bits(LIVE_G_LON_BITS.load(Relaxed));
            let show_telem = cfg.hud_telemetry
                && (cfg.hud_pedals || cfg.hud_tires || cfg.hud_g_meter || cfg.hud_ffb_graph);
            if show_telem {
                cv.round_rect_grad_v(
                    246.0,
                    34.0,
                    w as f32 - 10.0,
                    112.0,
                    10.0,
                    RGB_CARD_TOP,
                    RGB_CARD_BOT,
                    RGB_BORDER_SOFT,
                    1.0,
                    0.05,
                );
                let mut cx = 256.0f32;
                if cfg.hud_pedals {
                    let gas = f32::from_bits(LIVE_GAS_BITS.load(Relaxed)).clamp(0.0, 1.0);
                    let brk = f32::from_bits(LIVE_BRAKE_BITS.load(Relaxed)).clamp(0.0, 1.0);
                    let clt = f32::from_bits(LIVE_CLUTCH_BITS.load(Relaxed)).clamp(0.0, 1.0);
                    let ffb = f32::from_bits(LIVE_FFB_BITS.load(Relaxed)).abs().clamp(0.0, 1.0);
                    let bars = [
                        (clt, RGB_GOLD),
                        (brk, RGB_RED),
                        (gas, RGB_GREEN),
                        (ffb, if ffb >= 0.96 { RGB_RED } else { RGB_ACCENT }),
                    ];
                    for (bi, (val, col)) in bars.iter().enumerate() {
                        let bx = cx + bi as f32 * 15.0;
                        let top = 42.0;
                        let bot = 94.0;
                        cv.round_rect(bx, top, bx + 9.0, bot, 4.0, RGB_TRACK, 1.0, 0, 0.0);
                        let fill_h = (*val) * (bot - top);
                        if fill_h > 2.0 {
                            let dim = lerp_rgb(RGB_TRACK, *col, 0.55);
                            cv.round_rect_grad_v(
                                bx + 1.0,
                                bot - fill_h,
                                bx + 8.0,
                                bot,
                                3.0,
                                *col,
                                dim,
                                0,
                                0.0,
                                0.16,
                            );
                        }
                    }
                    cx += 68.0;
                }
                if cfg.hud_tires {
                    let tire_col = |st: u32| -> u32 {
                        match st {
                            1 => th.green,
                            2 => th.accent,
                            3 | 4 => th.red,
                            5 => th.blue, // cold tire
                            _ => 0x3A404D,
                        }
                    };
                    // Chassis lines
                    cv.line_aa(cx + 8.0, 52.0, cx + 28.0, 52.0, 2.0, th.border, 1.0);
                    cv.line_aa(cx + 8.0, 82.0, cx + 28.0, 82.0, 2.0, th.border, 1.0);
                    cv.line_aa(cx + 18.0, 52.0, cx + 18.0, 82.0, 2.0, th.border, 1.0);
                    let t_coords = [(cx, 42.0), (cx + 27.0, 42.0), (cx, 72.0), (cx + 27.0, 72.0)];
                    for (ti, (tx, ty)) in t_coords.iter().enumerate() {
                        let st = LIVE_TIRE_STATES[ti].load(Relaxed);
                        let c = tire_col(st);
                        if st == 4 {
                            // Burst / missing tire: flashing hollow red rim
                            if blink_on {
                                cv.glow_circle(*tx + 4.5, *ty + 9.0, 12.0, th.red, 0.42);
                            }
                            cv.round_rect(*tx, *ty, *tx + 9.0, *ty + 18.0, 3.0, 0x1E0B0F, 1.0, th.red, 1.6);
                        } else {
                            if st == 2 || st == 3 {
                                cv.glow_circle(*tx + 4.5, *ty + 9.0, 11.0, c, 0.25);
                            }
                            cv.round_rect(*tx, *ty, *tx + 9.0, *ty + 18.0, 3.0, c, 1.0, th.bg_bot, 1.0);
                        }
                    }
                    cx += 48.0;
                }
                if cfg.hud_g_meter {
                    let gcx = cx + 24.0;
                    let gcy = 67.0;
                    let gr = 22.0;
                    cv.circle(gcx, gcy, gr, 0x0E1117, 0.95, RGB_BORDER, 1.2);
                    cv.circle(gcx, gcy, gr * 0.52, 0, 0.0, RGB_TRACK, 1.0);
                    cv.line_aa(gcx - gr + 3.0, gcy, gcx + gr - 3.0, gcy, 1.0, RGB_TRACK, 1.0);
                    cv.line_aa(gcx, gcy - gr + 3.0, gcx, gcy + gr - 3.0, 1.0, RGB_TRACK, 1.0);
                    let glat = (glat_raw / 1.5).clamp(-1.0, 1.0);
                    let glon = (glon_raw / 1.5).clamp(-1.0, 1.0);
                    let dx = gcx + glat * (gr - 5.0);
                    let dy = gcy - glon * (gr - 5.0);
                    cv.glow_circle(dx, dy, 9.0, RGB_ACCENT, 0.42);
                    cv.circle(dx, dy, 3.5, RGB_ACCENT, 1.0, RGB_TXT, 0.9);
                    cx += 58.0;
                }
                if cfg.hud_ffb_graph {
                    let gx0 = cx + 2.0;
                    let gy0 = 42.0;
                    let gw = 62.0;
                    let gh = 52.0;
                    let mid_y = gy0 + gh * 0.5;
                    cv.round_rect(gx0, gy0, gx0 + gw, gy0 + gh, 5.0, 0x0E1117, 0.95, RGB_BORDER_SOFT, 1.0);
                    cv.line_aa(gx0 + 2.0, mid_y, gx0 + gw - 2.0, mid_y, 1.0, RGB_TRACK, 1.0);
                    let head = FFB_HIST_IDX.load(Relaxed) as usize;
                    let mut prev_pt: Option<(f32, f32)> = None;
                    for si in 0..FFB_HIST_LEN {
                        let ri = (head + si) % FFB_HIST_LEN;
                        let val = f32::from_bits(FFB_HIST[ri].load(Relaxed)).clamp(-1.0, 1.0);
                        let px = gx0 + 3.0 + (si as f32 / (FFB_HIST_LEN - 1) as f32) * (gw - 6.0);
                        let py = mid_y - val * (gh * 0.44);
                        let col = if val.abs() >= 0.94 {
                            RGB_RED
                        } else if val.abs() >= 0.72 {
                            RGB_ACCENT
                        } else {
                            RGB_BLUE
                        };
                        if let Some((ox, oy)) = prev_pt {
                            cv.line_aa(ox, oy, px, py, 1.6, col, 0.95);
                        }
                        prev_pt = Some((px, py));
                    }
                }
            }

            // Bottom Full-Width Glowing LED Shift Strip
            if cfg.hud_shift_strip {
                let usable = (w - 24).max(80);
                let segs = (usable / 17).clamp(8, 24);
                let gap = 4.0f32;
                let seg_w = (usable as f32 - gap * (segs - 1) as f32) / segs as f32;
                let lit = ((rpm_frac * segs as f32).round() as i32).clamp(0, segs);
                for i in 0..segs {
                    let sx = 12.0 + i as f32 * (seg_w + gap);
                    let t = i as f32 / (segs - 1).max(1) as f32;
                    let col = if shift_flash {
                        RGB_CYAN
                    } else if i < lit {
                        rpm_ramp(t)
                    } else {
                        RGB_TRACK
                    };
                    if i < lit || shift_flash {
                        cv.glow_circle(sx + seg_w * 0.5, 126.0, 9.0, col, if shift_flash { 0.30 } else { 0.16 });
                    }
                    cv.round_rect(sx, 121.0, sx + seg_w, 131.0, 3.0, col, 1.0, 0, 0.0);
                }
            }

            // Crisp ClearType Typography rendered on top of the AA surface
            let hdc = cv.hdc();
            let f_micro = make_font("Segoe UI", 12, 700, false);
            let f_small = make_font("Segoe UI", 14, 600, false);
            let f_gear = make_font("Bahnschrift", 38, 700, false);
            let f_speed = make_font("Bahnschrift", 52, 700, false);
            let old = unsafe {
                let _ = SetBkMode(hdc, TRANSPARENT);
                SelectObject(hdc, f_micro.into())
            };

            let trans_txt = match cfg.transmission {
                TransmissionMode::Automatic => "AUTO",
                TransmissionMode::Sequential => "SEQ",
                TransmissionMode::HShifter => "H-SHFT",
            };
            draw_text_centered(hdc, 35, 8, trans_txt, RGB_MUTED);

            let lang = crate::i18n::Language::from_i32(cfg.language);
            if cranking {
                draw_text_centered(hdc, 99, 8, crate::i18n::ui(lang, "CRANKING"), RGB_ACCENT);
            } else if stalled {
                draw_text_centered(hdc, 99, 8, crate::i18n::ui(lang, "STALLED"), RGB_RED);
            } else if grinding {
                draw_text_centered(hdc, 99, 8, crate::i18n::ui(lang, "GRIND"), RGB_RED);
            } else if CRUISE_ACTIVE.load(Relaxed) {
                draw_text_centered(hdc, 94, 8, crate::i18n::ui(lang, "CRUISE"), RGB_GREEN);
            } else if cfg.speed_limiter_kmh >= 20.0 {
                draw_text_centered(hdc, 99, 8, &format!("LIM {:.0}", cfg.speed_limiter_kmh), RGB_ACCENT);
            }
            if blink_on {
                if sig == 1 || sig == 3 {
                    draw_text_centered(hdc, 144, 8, "\u{25C0}", RGB_GREEN);
                }
                if sig == 2 || sig == 3 {
                    draw_text_centered(hdc, 160, 8, "\u{25B6}", RGB_GREEN);
                }
            }

            if cfg.hud_steer_bar {
                let lbl_x = (bar_l as i32) - 64;
                draw_text(hdc, lbl_x, 8, &format!("STR {:+4}\u{00B0}", steer_deg), RGB_MUTED);
            }

            unsafe { SelectObject(hdc, f_gear.into()) };
            draw_text_centered(
                hdc,
                tcx as i32,
                tcy as i32 - 20,
                &gear_str,
                if stalled || grinding { RGB_RED } else { RGB_TXT },
            );

            // Speedometer readout
            unsafe { SelectObject(hdc, f_speed.into()) };
            draw_text(hdc, 116, 36, &format!("{speed_val:3}"), RGB_TXT);

            unsafe { SelectObject(hdc, f_small.into()) };
            draw_text(hdc, 198, 60, unit, RGB_MUTED);

            let rpm_txt = if shift_flash {
                format!("{}  {:.0}", crate::i18n::ui(lang, "SHIFT"), rpm)
            } else if stalled {
                crate::i18n::ui(lang, "CLUTCH_CRANK").to_owned()
            } else if grinding {
                crate::i18n::ui(lang, "PRESS_CLUTCH").to_owned()
            } else {
                format!("{:.0} RPM", rpm)
            };
            let rpm_col = if stalled || grinding {
                RGB_RED
            } else if shift_flash {
                RGB_CYAN
            } else if rpm_frac > 0.88 {
                RGB_RED
            } else {
                RGB_TXT
            };
            draw_text(hdc, 120, 92, &rpm_txt, rpm_col);

            unsafe { SelectObject(hdc, f_micro.into()) };
            if cfg.hud_g_meter {
                let total_g = (glat_raw * glat_raw + glon_raw * glon_raw).sqrt().min(3.5);
                draw_text(hdc, 198, 40, &format!("{total_g:.1}G"), th.blue);
            }
            if cfg.hud_perf {
                let drift_deg = f32::from_bits(LIVE_DRIFT_DEG_BITS.load(Relaxed));
                let drift_pts = LIVE_DRIFT_SCORE.load(Relaxed);
                let drift_mul = LIVE_DRIFT_COMBO.load(Relaxed).max(1);
                let lstate = LIVE_LAUNCH_STATE.load(Relaxed);
                let lsec = f32::from_bits(LIVE_LAUNCH_S_BITS.load(Relaxed));
                let qsec = f32::from_bits(LIVE_QMILE_S_BITS.load(Relaxed));
                let qtrap = f32::from_bits(LIVE_QMILE_TRAP_BITS.load(Relaxed));
                if drift_pts > 0 && (drift_deg >= 10.0 || speed_ms > 4.0) {
                    draw_text(hdc, 190, 78, &format!("{drift_pts} x{drift_mul}"), th.accent);
                } else if drift_deg >= 8.0 && speed_ms > 5.0 {
                    draw_text(hdc, 194, 78, &format!("DRF {drift_deg:.0}\u{00B0}"), th.accent);
                } else if lstate == 4 && qsec > 0.5 {
                    let trap_v = if cfg.hud_mph { qtrap * 2.23694 } else { qtrap * 3.6 };
                    draw_text(hdc, 186, 78, &format!("1/4 {qsec:.1}s {trap_v:.0}"), th.green);
                } else if lstate == 2 || lstate == 3 {
                    let lbl = if cfg.hud_mph { "0-60" } else { "0-100" };
                    draw_text(hdc, 194, 78, &format!("{lbl} {lsec:.2}s"), if lstate == 3 { th.green } else { th.cyan });
                } else {
                    let cls_s = match LIVE_VEH_CLASS.load(Relaxed) {
                        1 => "SUPER",
                        2 => "SPORT",
                        3 => "SEDAN",
                        4 => "SUV",
                        5 => "TRUCK",
                        6 => "BOAT",
                        _ => "",
                    };
                    if !cls_s.is_empty() {
                        draw_text(hdc, 198, 78, cls_s, th.muted);
                    }
                }
            }

            if show_telem {
                let mut cx = 256;
                if cfg.hud_pedals {
                    for (bi, lbl) in ["C", "B", "T", "F"].iter().enumerate() {
                        draw_text_centered(hdc, cx + bi as i32 * 15 + 4, 96, lbl, RGB_MUTED);
                    }
                    cx += 68;
                }
                if cfg.hud_tires {
                    draw_text_centered(hdc, cx + 18, 96, crate::i18n::ui(lang, "GRIP"), RGB_MUTED);
                    cx += 48;
                }
                if cfg.hud_g_meter {
                    draw_text_centered(hdc, cx + 24, 96, crate::i18n::ui(lang, "GMAP"), RGB_MUTED);
                    cx += 58;
                }
                if cfg.hud_ffb_graph {
                    draw_text_centered(hdc, cx + 33, 96, crate::i18n::ui(lang, "FFB_TRACE"), RGB_MUTED);
                }
            }

            // TC / ABS / Zone live pills along bottom edge of header
            let tc_on = LIVE_TC_ACTIVE.load(Relaxed);
            let abs_on = LIVE_ABS_ACTIVE.load(Relaxed);
            if tc_on {
                draw_text(hdc, 174, 8, "TC", th.accent);
            }
            if abs_on {
                draw_text(hdc, 194, 8, "ABS", th.red);
            }

            // Optional Session & Lifetime Stats strip
            if cfg.hud_stats {
                let sy = h - 18;
                let vmax_ms = f32::from_bits(LIVE_VMAX_BITS.load(Relaxed));
                let vmax_v = if cfg.hud_mph { vmax_ms * 2.23694 } else { vmax_ms * 3.6 };
                let peak_g = f32::from_bits(LIVE_PEAK_G_BITS.load(Relaxed));
                let clip_pct = f32::from_bits(LIVE_CLIP_PCT_BITS.load(Relaxed));
                let z_state = crate::zones::ZONE_STATE.load(Relaxed);
                let z_time = f32::from_bits(crate::zones::ZONE_TIME_BITS.load(Relaxed));
                let stats_txt = if z_state == 2 || z_state == 3 {
                    let zd = crate::zones::ZONE_DRIFT_SCORE.load(Relaxed);
                    format!("ZONE {z_time:.1}s  DRF {zd}  |  VMAX {vmax_v:.0}  {peak_g:.1}G  CLIP {clip_pct:.0}%")
                } else {
                    let b100 = if cfg.best_0_100 > 0.0 { format!("{:.2}s", cfg.best_0_100) } else { "-".to_owned() };
                    format!(
                        "VMAX {vmax_v:.0}  {peak_g:.1}G  0-100 {b100}  DRF {}  CLIP {clip_pct:.0}%  {:.1}km",
                        cfg.best_drift_score, cfg.odometer_km
                    )
                };
                draw_text(hdc, 12, sy, &stats_txt, RGB_MUTED);
            }

            unsafe {
                SelectObject(hdc, old);
                let _ = DeleteObject(f_micro.into());
                let _ = DeleteObject(f_small.into());
                let _ = DeleteObject(f_gear.into());
                let _ = DeleteObject(f_speed.into());
            }

            cv.present_scaled(screen_hdc, dst_w, dst_h);
            unsafe { let _ = EndPaint(hwnd, &ps); }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if MENU_OPEN.load(Relaxed) {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                DRAG_OFF_X.store(cx, Relaxed);
                DRAG_OFF_Y.store(cy, Relaxed);
                DRAGGING.store(true, Relaxed);
                unsafe { let _ = SetCapture(hwnd); }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if DRAGGING.load(Relaxed) {
                let mut wr = RECT::default();
                let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let nx = wr.left + cx - DRAG_OFF_X.load(Relaxed);
                let ny = wr.top + cy - DRAG_OFF_Y.load(Relaxed);
                let _ = unsafe { SetWindowPos(hwnd, None, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if DRAGGING.swap(false, Relaxed) {
                unsafe { let _ = ReleaseCapture(); }
                let mut wr = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                    update_config(|c| {
                        c.hud_custom_x = wr.left.max(0);
                        c.hud_custom_y = wr.top.max(0);
                    });
                    save_config(&get_config());
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run_hud_thread(stop: &'static AtomicBool) {
    let Ok(hinst) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };
    let cls_name = to_wide("WheelFFBHudClass");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(hud_wnd_proc),
        hInstance: HINSTANCE(hinst.0),
        lpszClassName: PCWSTR(cls_name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
    let init_cfg = get_config();
    let (_, _, mut cur_w, mut cur_h) = hud_scaled_dims(&init_cfg);
    let mut cur_pos = init_cfg.hud_pos;
    let mut cur_cx = init_cfg.hud_custom_x;
    let mut cur_cy = init_cfg.hud_custom_y;
    let mut cur_alpha = (init_cfg.hud_alpha.clamp(0.40, 1.0) * 255.0).round() as u8;
    let (init_x, init_y) = hud_origin(&init_cfg, sw, sh, cur_w, cur_h);
    let title = to_wide("WheelFFB HUD");
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            init_x,
            init_y,
            cur_w,
            cur_h,
            None,
            None,
            Some(HINSTANCE(hinst.0)),
            None,
        )
    }) else {
        return;
    };
    unsafe {
        let rgn = CreateRoundRectRgn(0, 0, cur_w + 1, cur_h + 1, 28, 28);
        let _ = SetWindowRgn(hwnd, Some(rgn), true);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), cur_alpha, LWA_ALPHA);
    }

    let mut visible = false;
    let mut was_draggable = false;
    while !stop.load(Relaxed) {
        let cfg = get_config();
        let (_, _, want_w, want_h) = hud_scaled_dims(&cfg);
        let want_alpha = (cfg.hud_alpha.clamp(0.40, 1.0) * 255.0).round() as u8;
        let menu_now = MENU_OPEN.load(Relaxed);
        if menu_now != was_draggable {
            was_draggable = menu_now;
            unsafe {
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                let new_ex = if menu_now {
                    ex & !(WS_EX_TRANSPARENT.0)
                } else {
                    ex | WS_EX_TRANSPARENT.0
                };
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, new_ex as i32);
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
        }
        if want_w != cur_w || want_h != cur_h || cfg.hud_pos != cur_pos || cfg.hud_custom_x != cur_cx || cfg.hud_custom_y != cur_cy {
            cur_w = want_w;
            cur_h = want_h;
            cur_pos = cfg.hud_pos;
            cur_cx = cfg.hud_custom_x;
            cur_cy = cfg.hud_custom_y;
            if !DRAGGING.load(Relaxed) {
                let (nx, ny) = hud_origin(&cfg, sw, sh, cur_w, cur_h);
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        cur_w,
                        cur_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let rgn = CreateRoundRectRgn(0, 0, cur_w + 1, cur_h + 1, 28, 28);
                    let _ = SetWindowRgn(hwnd, Some(rgn), true);
                }
            }
        }
        if want_alpha != cur_alpha {
            cur_alpha = want_alpha;
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), cur_alpha, LWA_ALPHA);
            }
        }

        let should_show = cfg.hud_enabled && (DRIVING_ACTIVE.load(Relaxed) || menu_now);
        if should_show != visible {
            visible = should_show;
            let _ = unsafe { ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE }) };
        }
        if visible {
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }

        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(33));
    }
}
