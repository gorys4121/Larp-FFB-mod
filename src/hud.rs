//! Non-intrusive bottom-right RPM Counter, Gear & Digital Speedometer HUD (KM/H or MPH).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FillRect, HDC, InvalidateRect,
    PAINTSTRUCT, PS_SOLID, RoundRect, SRCCOPY, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetSystemMetrics, MSG,
    PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE,
    SW_SHOWNA, ShowWindow, TranslateMessage, WM_DESTROY, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::DRIVING_ACTIVE;
use crate::config::get_config;
use crate::gearbox::{SHOWN_GEAR, SHOWN_RPM, SHOWN_TOP_RPM, is_grinding, is_stalled};
use crate::menu::{
    CRUISE_ACTIVE, LIVE_BRAKE_BITS, LIVE_CLUTCH_BITS, LIVE_FFB_BITS, LIVE_G_LAT_BITS,
    LIVE_G_LON_BITS, LIVE_GAS_BITS, LIVE_SPEED_BITS, LIVE_TIRE_STATES, MENU_OPEN,
};

const HUD_W: i32 = 304;
const HUD_H: i32 = 96;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fill_rect(hdc: HDC, l: i32, t: i32, r: i32, b: i32, color: u32) {
    let rc = RECT { left: l, top: t, right: r, bottom: b };
    unsafe {
        let br = CreateSolidBrush(COLORREF(color));
        FillRect(hdc, &rc, br);
        let _ = DeleteObject(br.into());
    }
}

fn draw_box(hdc: HDC, l: i32, t: i32, r: i32, b: i32, fill: u32, border: u32) {
    unsafe {
        let br = CreateSolidBrush(COLORREF(fill));
        let pen = CreatePen(PS_SOLID, 1, COLORREF(border));
        let old_br = SelectObject(hdc, br.into());
        let old_pen = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, l, t, r, b, 8, 8);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_br);
        let _ = DeleteObject(pen.into());
        let _ = DeleteObject(br.into());
    }
}

fn draw_text(hdc: HDC, x: i32, y: i32, text: &str, color: u32) {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let _ = SetTextColor(hdc, COLORREF(color));
        let _ = TextOutW(hdc, x, y, &w);
    }
}

fn make_font(size: i32, weight: i32) -> windows::Win32::Graphics::Gdi::HFONT {
    let name = to_wide("Segoe UI");
    unsafe {
        CreateFontW(
            size,
            0,
            0,
            0,
            weight,
            0,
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
            let mem_dc = unsafe { CreateCompatibleDC(Some(screen_hdc)) };
            let mem_bmp = unsafe { CreateCompatibleBitmap(screen_hdc, rc.right.max(1), rc.bottom.max(1)) };
            let old_bmp = unsafe { SelectObject(mem_dc, mem_bmp.into()) };
            let hdc = mem_dc;

            fill_rect(hdc, 0, 0, rc.right, rc.bottom, 0x00100E0C);
            draw_box(hdc, 0, 0, rc.right, rc.bottom, 0x00161311, 0x0045403B);
            unsafe { let _ = SetBkMode(hdc, TRANSPARENT); }

            let cfg = get_config();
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

            // Gear Box (left)
            let gear_bg = if stalled || grinding { 0x00242468 } else { 0x0024201D };
            let gear_bd = if stalled || grinding { 0x004545EE } else { 0x0030A0FF };
            draw_box(hdc, 10, 10, 74, 68, gear_bg, gear_bd);

            let f_gear = make_font(38, 700);
            let f_speed = make_font(34, 700);
            let f_small = make_font(14, 600);

            let old = unsafe { SelectObject(hdc, f_gear.into()) };
            let gx = if gear_str.len() > 1 { 26 } else { 30 };
            draw_text(
                hdc,
                gx,
                19,
                &gear_str,
                if stalled || grinding { 0x006060FF } else { 0x00FFFFFF },
            );

            // Speedometer (right)
            unsafe { SelectObject(hdc, f_speed.into()) };
            draw_text(hdc, 88, 12, &format!("{speed_val:3}"), 0x00F4F4F4);

            unsafe { SelectObject(hdc, f_small.into()) };
            draw_text(hdc, 158, 26, unit, 0x00A09C98);

            let cranking = crate::gearbox::is_cranking();
            let eng_off = crate::gearbox::is_manually_off();
            let shift_flash = rpm_frac >= 0.88 && !stalled && !grinding
                && ((std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() / 85)
                    .unwrap_or(0))
                    % 2 == 0);
            let status_txt = if cranking {
                "CRANKING...".to_owned()
            } else if stalled {
                "STALL - CLUTCH".to_owned()
            } else if eng_off {
                "ENGINE OFF".to_owned()
            } else if grinding {
                "GRIND - CLUTCH!".to_owned()
            } else if shift_flash {
                format!("SHIFT! {:.0}", rpm)
            } else {
                format!("{:.0} RPM", rpm)
            };
            let status_col = if cranking {
                0x0030A8FF
            } else if stalled || grinding {
                0x006060FF
            } else if shift_flash {
                0x00FFFF40
            } else if rpm_frac > 0.88 {
                0x004545FF
            } else {
                0x00D0D0D0
            };
            draw_text(hdc, 88, 50, &status_txt, status_col);

            // Segmented RPM Bar along bottom (flashes cyan/red at shift point)
            let segs = 16;
            let lit = ((rpm_frac * segs as f32).round() as i32).clamp(0, segs);
            for i in 0..segs {
                let sx = 10 + i * 14 + 2;
                let col = if shift_flash {
                    0x00FFCC30
                } else if i < lit {
                    if i >= 13 {
                        0x004040FF // redline
                    } else if i >= 10 {
                        0x0030A8FF // amber
                    } else {
                        0x0045D060 // green
                    }
                } else {
                    0x002C2825
                };
                fill_rect(hdc, sx, 76, sx + 11, 86, col);
            }

            // Assetto-style mini Pedal & FFB telemetry bars + Cruise/Limiter indicator
            if cfg.hud_telemetry {
                let gas = f32::from_bits(LIVE_GAS_BITS.load(Relaxed)).clamp(0.0, 1.0);
                let brk = f32::from_bits(LIVE_BRAKE_BITS.load(Relaxed)).clamp(0.0, 1.0);
                let clt = f32::from_bits(LIVE_CLUTCH_BITS.load(Relaxed)).clamp(0.0, 1.0);
                let ffb = f32::from_bits(LIVE_FFB_BITS.load(Relaxed)).abs().clamp(0.0, 1.0);
                let bars = [
                    (clt, 0x00F0C040u32),
                    (brk, 0x004545FFu32),
                    (gas, 0x0045D060u32),
                    (ffb, if ffb >= 0.96 { 0x003030FFu32 } else { 0x00289EFFu32 }),
                ];
                for (bi, (val, col)) in bars.iter().enumerate() {
                    let bx = 196 + bi as i32 * 10;
                    let top = 12;
                    let bot = 66;
                    fill_rect(hdc, bx, top, bx + 7, bot, 0x0024201D);
                    let h = ((*val) * (bot - top) as f32).round() as i32;
                    if h > 0 {
                        fill_rect(hdc, bx + 1, bot - h, bx + 6, bot, *col);
                    }
                }

                // 4-Corner Tire Grip & G-Force Ball (x = 244..294)
                let tire_col = |st: u32| -> u32 {
                    match st {
                        1 => 0x0045D060, // grip (green)
                        2 => 0x0030A8FF, // sliding (amber)
                        3 => 0x004040FF, // lockup / offroad (red)
                        _ => 0x00383430, // airborne / inactive
                    }
                };
                let t_coords = [(245, 12), (255, 12), (245, 25), (255, 25)];
                for (ti, (tx, ty)) in t_coords.iter().enumerate() {
                    let st = LIVE_TIRE_STATES[ti].load(Relaxed);
                    fill_rect(hdc, *tx, *ty, *tx + 7, *ty + 10, tire_col(st));
                }

                // G-Force Box + Dot (below tires)
                let gx = 245;
                let gy = 40;
                let gs = 26;
                draw_box(hdc, gx, gy, gx + gs, gy + gs, 0x001E1A17, 0x0048433E);
                let glat = f32::from_bits(LIVE_G_LAT_BITS.load(Relaxed)).clamp(-1.5, 1.5) / 1.5;
                let glon = f32::from_bits(LIVE_G_LON_BITS.load(Relaxed)).clamp(-1.5, 1.5) / 1.5;
                let dx = gx + gs / 2 + (glat * 9.0).round() as i32;
                let dy = gy + gs / 2 - (glon * 9.0).round() as i32;
                fill_rect(hdc, dx - 2, dy - 2, dx + 3, dy + 3, 0x00289EFF);
            }
            if CRUISE_ACTIVE.load(Relaxed) {
                draw_text(hdc, 158, 10, "CRU", 0x0045D060);
            } else if cfg.speed_limiter_kmh >= 20.0 {
                draw_text(hdc, 158, 10, "LIM", 0x0030A8FF);
            }

            unsafe {
                SelectObject(hdc, old);
                let _ = DeleteObject(f_gear.into());
                let _ = DeleteObject(f_speed.into());
                let _ = DeleteObject(f_small.into());
                let _ = BitBlt(screen_hdc, 0, 0, rc.right, rc.bottom, Some(mem_dc), 0, 0, SRCCOPY);
                SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(mem_bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = EndPaint(hwnd, &ps);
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
    let title = to_wide("WheelFFB HUD");
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            sw - HUD_W - 32,
            sh - HUD_H - 44,
            HUD_W,
            HUD_H,
            None,
            None,
            Some(HINSTANCE(hinst.0)),
            None,
        )
    }) else {
        return;
    };

    let mut visible = false;
    while !stop.load(Relaxed) {
        let cfg = get_config();
        let should_show = cfg.hud_enabled && DRIVING_ACTIVE.load(Relaxed) && !MENU_OPEN.load(Relaxed);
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
