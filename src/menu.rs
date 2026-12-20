//! GTA 5 / GTA 6 Trainer-style Win32 in-game settings overlay (`F8` to toggle).
//! Uses a topmost double-buffered Win32 GDI window so it never touches D3D12 / DLSS Frame Gen.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION,
    FONT_OUTPUT_PRECISION, FONT_QUALITY, FillRect, HDC, InvalidateRect, PAINTSTRUCT, PS_SOLID,
    RoundRect, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F8,
    VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetForegroundWindow, GetWindowThreadProcessId, HHOOK, IDC_ARROW, KBDLLHOOKSTRUCT, LoadCursorW, MSG, PM_REMOVE,
    PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOW, SetForegroundWindow,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_RBUTTONDOWN, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::camera;
use crate::config::{
    AxisBind, ButtonBind, CameraFollowMode, Config, TransmissionMode, get_config, save_config,
    update_config,
};
use crate::dinput::{DEV_NAMES, LEARN_MODE, LearnTarget};
use crate::gearbox::{SHOWN_GEAR, SHOWN_RPM, is_grinding, is_hooked, is_manually_off, is_stalled};

pub static MENU_OPEN: AtomicBool = AtomicBool::new(false);
pub static LIVE_STEER_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_GAS_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_BRAKE_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_CLUTCH_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_SPEED_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_FFB_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_G_LAT_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_G_LON_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_TIRE_STATES: [AtomicU32; 4] = [
    AtomicU32::new(1),
    AtomicU32::new(1),
    AtomicU32::new(1),
    AtomicU32::new(1),
];
pub static CRUISE_ACTIVE: AtomicBool = AtomicBool::new(false);
pub static CRUISE_TOGGLE_REQ: AtomicBool = AtomicBool::new(false);
pub static RESCAN_REQ: AtomicBool = AtomicBool::new(false);

pub fn take_rescan_req() -> bool {
    RESCAN_REQ.swap(false, Relaxed)
}

pub static PENDING_LEARN: AtomicI32 = AtomicI32::new(-1);
static WIZARD_STEP: AtomicI32 = AtomicI32::new(-1); // 0..=6 = R, 1..6

// Submenu pages: 0 = Main, 1 = FFB & Steering, 2 = Gearbox & Clutch, 3 = Camera & HUD, 4 = Bindings
static PAGE_ID: AtomicI32 = AtomicI32::new(0);
static SEL_ROW: AtomicI32 = AtomicI32::new(0);
static SCROLL_TOP: AtomicI32 = AtomicI32::new(0);
static PRESET_IDX: AtomicI32 = AtomicI32::new(0);
static SAVED_FLASH: AtomicI32 = AtomicI32::new(0);
static DRAG_ROW: AtomicI32 = AtomicI32::new(-1);

static LL_UP: AtomicBool = AtomicBool::new(false);
static LL_DN: AtomicBool = AtomicBool::new(false);
static LL_LT: AtomicBool = AtomicBool::new(false);
static LL_RT: AtomicBool = AtomicBool::new(false);
static LL_ENT: AtomicBool = AtomicBool::new(false);
static LL_BKS: AtomicBool = AtomicBool::new(false);
static LL_DEL: AtomicBool = AtomicBool::new(false);
static LL_PGU: AtomicBool = AtomicBool::new(false);
static LL_PGD: AtomicBool = AtomicBool::new(false);

fn is_our_process_foreground() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

unsafe extern "system" fn ll_kb_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && MENU_OPEN.load(Relaxed) && is_our_process_foreground() {
        let is_down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
        // Always pass key-ups so held keys (like W/S) never stick when opening F8.
        if is_down {
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let vk = kb.vkCode as u16;
            let block = matches!(
                vk,
                v if v == VK_UP.0
                    || v == VK_DOWN.0
                    || v == VK_LEFT.0
                    || v == VK_RIGHT.0
                    || v == VK_RETURN.0
                    || v == VK_BACK.0
                    || v == VK_ESCAPE.0
                    || v == VK_DELETE.0
                    || v == VK_PRIOR.0
                    || v == VK_NEXT.0
                    || v == 0x57 // W
                    || v == 0x41 // A
                    || v == 0x53 // S
                    || v == 0x44 // D
                    || v == 0x46 // F
                    || v == 0x20 // Space
            );
            if vk == VK_UP.0 { LL_UP.store(true, Relaxed); }
            else if vk == VK_DOWN.0 { LL_DN.store(true, Relaxed); }
            else if vk == VK_LEFT.0 { LL_LT.store(true, Relaxed); }
            else if vk == VK_RIGHT.0 { LL_RT.store(true, Relaxed); }
            else if vk == VK_RETURN.0 { LL_ENT.store(true, Relaxed); }
            else if vk == VK_BACK.0 || vk == VK_ESCAPE.0 { LL_BKS.store(true, Relaxed); }
            else if vk == VK_DELETE.0 { LL_DEL.store(true, Relaxed); }
            else if vk == VK_PRIOR.0 { LL_PGU.store(true, Relaxed); }
            else if vk == VK_NEXT.0 { LL_PGD.store(true, Relaxed); }
            if block {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None::<HHOOK>, code, wparam, lparam) }
}

const WIN_W: i32 = 396;
const WIN_H: i32 = 608;
const BANNER_H: i32 = 78;
const CRUMB_H: i32 = 26;
const LIST_Y: i32 = BANNER_H + CRUMB_H;
const ROW_H: i32 = 31;
const VISIBLE_ROWS: i32 = 11;
const LIST_H: i32 = ROW_H * VISIBLE_ROWS; // 341
const DESC_Y: i32 = LIST_Y + LIST_H; // 445
const DESC_H: i32 = 52;
const FOOT_Y: i32 = DESC_Y + DESC_H; // 497

// BGR colors (0x00BBGGRR)
const C_BG: u32 = 0x0012100E;
const C_BANNER: u32 = 0x00241A12;
const C_CRUMB: u32 = 0x000B0A09;
const C_ROW_A: u32 = 0x00181513;
const C_ROW_B: u32 = 0x001D1916;
const C_SEL_BG: u32 = 0x00F2F2F2;
const C_SEL_TXT: u32 = 0x00101010;
const C_TXT: u32 = 0x00EAE6E1;
const C_MUTED: u32 = 0x0096908A;
const C_ACCENT: u32 = 0x00289EFF; // GTA gold-amber
const C_GREEN: u32 = 0x0066D966;
const C_RED: u32 = 0x005555EE;
const C_CYAN: u32 = 0x00F0C040;
const C_BORDER: u32 = 0x00332D28;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main = 0,
    Ffb = 1,
    Gearbox = 2,
    CameraHud = 3,
    Bindings = 4,
    Fun = 5,
}

impl Page {
    fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Ffb,
            2 => Self::Gearbox,
            3 => Self::CameraHud,
            4 => Self::Bindings,
            5 => Self::Fun,
            _ => Self::Main,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Main => "MAIN MENU",
            Self::Ffb => "MAIN > FFB & STEERING",
            Self::Gearbox => "MAIN > GEARBOX & CLUTCH",
            Self::CameraHud => "MAIN > CAMERA & HUD",
            Self::Bindings => "MAIN > DEVICE BINDINGS",
            Self::Fun => "MAIN > FUN & ASSISTS",
        }
    }
}

enum RowKind {
    Submenu(Page),
    Toggle(bool),
    Value { text: String, frac: f32 },
    Action,
    Binding { text: String, learn_idx: i32, learning: bool },
}

struct MenuItem {
    id: i32,
    label: &'static str,
    desc: &'static str,
    kind: RowKind,
}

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
        let _ = RoundRect(hdc, l, t, r, b, 6, 6);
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

fn draw_text_right(hdc: HDC, right_x: i32, y: i32, text: &str, color: u32, approx_char_w: i32) {
    let x = right_x - (text.chars().count() as i32 * approx_char_w);
    draw_text(hdc, x.max(8), y, text, color);
}

fn fmt_axis_bind(b: Option<AxisBind>) -> String {
    match b {
        Some(a) => format!("D{} {}{}", a.dev, a.axis.name(), if a.invert { "-" } else { "+" }),
        None => "Unbound".to_string(),
    }
}

fn fmt_btn_bind(b: Option<ButtonBind>) -> String {
    match b {
        Some(btn) => match btn.btn {
            128 => format!("D{} D-Up", btn.dev),
            129 => format!("D{} D-Right", btn.dev),
            130 => format!("D{} D-Down", btn.dev),
            131 => format!("D{} D-Left", btn.dev),
            _ => format!("D{} B{}", btn.dev, btn.btn + 1),
        },
        None => "Unbound".to_string(),
    }
}

fn learn_target_from_idx(idx: i32) -> Option<LearnTarget> {
    Some(match idx {
        0 => LearnTarget::Steer,
        1 => LearnTarget::Gas,
        2 => LearnTarget::Brake,
        3 => LearnTarget::Clutch,
        4 => LearnTarget::ShiftUp,
        5 => LearnTarget::ShiftDown,
        6 => LearnTarget::Handbrake,
        7 => LearnTarget::ClutchBtn,
        8..=14 => LearnTarget::Gear((idx - 8) as usize),
        15 => LearnTarget::Starter,
        16 => LearnTarget::Horn,
        17 => LearnTarget::Lights,
        18 => LearnTarget::Cruise,
        19 => LearnTarget::CenterView,
        20 => LearnTarget::AutoReverse,
        _ => return None,
    })
}

pub fn take_pending_learn() -> Option<LearnTarget> {
    let idx = PENDING_LEARN.swap(-1, Relaxed);
    if idx < 0 {
        None
    } else {
        learn_target_from_idx(idx)
    }
}

fn start_shifter_wizard() {
    WIZARD_STEP.store(0, Relaxed);
    PENDING_LEARN.store(8, Relaxed);
}

pub fn cancel_learn() {
    WIZARD_STEP.store(-1, Relaxed);
    PENDING_LEARN.store(-1, Relaxed);
    if let Ok(mut g) = LEARN_MODE.lock() {
        *g = None;
    }
}

pub fn on_learn_completed(target: LearnTarget) {
    let step = WIZARD_STEP.load(Relaxed);
    if step >= 0 && matches!(target, LearnTarget::Gear(_)) {
        let next = step + 1;
        if next <= 6 {
            WIZARD_STEP.store(next, Relaxed);
            PENDING_LEARN.store(8 + next, Relaxed);
        } else {
            WIZARD_STEP.store(-1, Relaxed);
        }
    }
}

fn apply_preset(idx: i32) {
    let p = idx.rem_euclid(4);
    PRESET_IDX.store(p, Relaxed);
    match p {
        0 => update_config(|c| {
            c.ffb_gain = 1.0;
            c.sat_gain = 1.15;
            c.road_gain = 0.0;
            c.vibe_gain = 0.0;
            c.damper = 0.25;
            c.min_force = 0.06;
        }),
        1 => update_config(|c| {
            c.ffb_gain = 0.90;
            c.sat_gain = 0.85;
            c.road_gain = 0.0;
            c.vibe_gain = 0.0;
            c.damper = 0.20;
            c.min_force = 0.06;
        }),
        2 => update_config(|c| {
            c.ffb_gain = 0.70;
            c.sat_gain = 0.55;
            c.road_gain = 0.0;
            c.vibe_gain = 0.0;
            c.damper = 0.15;
            c.min_force = 0.04;
        }),
        _ => update_config(|c| {
            c.ffb_gain = 0.85;
            c.sat_gain = 0.85;
            c.road_gain = 0.0;
            c.vibe_gain = 0.0;
            c.damper = 0.12;
            c.min_force = 0.0;
        }),
    }
}

fn clear_binding(c: &mut Config, idx: i32) {
    match idx {
        0 => c.bind_steer = None,
        1 => c.bind_gas = None,
        2 => c.bind_brake = None,
        3 => c.bind_clutch = None,
        4 => c.bind_shift_up = None,
        5 => c.bind_shift_down = None,
        6 => {
            c.bind_handbrake = None;
            c.bind_handbrake_axis = None;
        }
        7 => c.bind_clutch_btn = None,
        8..=14 => c.bind_gears[(idx - 8) as usize] = None,
        15 => c.bind_starter = None,
        16 => c.bind_horn = None,
        17 => c.bind_lights = None,
        18 => c.bind_cruise = None,
        19 => c.bind_center_view = None,
        20 => c.bind_auto_reverse = None,
        _ => {}
    }
}

fn build_items(page: Page, cfg: &Config) -> Vec<MenuItem> {
    let learning_target = LEARN_MODE.lock().ok().and_then(|g| g.as_ref().map(|s| s.target));
    let is_learning = |idx: i32| -> bool {
        matches!((learning_target, learn_target_from_idx(idx)), (Some(a), Some(b)) if a == b)
    };

    match page {
        Page::Main => vec![
            MenuItem {
                id: 1,
                label: "FFB & Steering",
                desc: "Presets, force feedback strength, aligning torque, damper and wheel rotation.",
                kind: RowKind::Submenu(Page::Ffb),
            },
            MenuItem {
                id: 2,
                label: "Gearbox & Clutch",
                desc: "Automatic / Sequential / H-Shifter mode, realistic clutch & engine stall.",
                kind: RowKind::Submenu(Page::Gearbox),
            },
            MenuItem {
                id: 3,
                label: "Camera & HUD",
                desc: "Drift apex / chase follow camera and bottom-right RPM & Speedometer HUD.",
                kind: RowKind::Submenu(Page::CameraHud),
            },
            MenuItem {
                id: 4,
                label: "Device Bindings",
                desc: "Bind wheel, pedals, paddles and run the 6-speed H-Shifter wizard.",
                kind: RowKind::Submenu(Page::Bindings),
            },
            MenuItem {
                id: 7,
                label: "Fun & Assists",
                desc: "2-Step Launch Control, Drift Assist, Auto-Blip Downshift and Power Steering.",
                kind: RowKind::Submenu(Page::Fun),
            },
            MenuItem {
                id: 5,
                label: "Save Config (WheelFFB.ini)",
                desc: "Write all current settings and wheel bindings to WheelFFB.ini.",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 6,
                label: "Reset to Defaults",
                desc: "Restore default FFB, gearbox, camera and HUD values (keeps device bindings).",
                kind: RowKind::Action,
            },
        ],
        Page::Ffb => {
            let preset_name = match PRESET_IDX.load(Relaxed).rem_euclid(4) {
                0 => "Real Sim",
                1 => "Balanced",
                2 => "Light",
                _ => "Direct Drive",
            };
            vec![
                MenuItem {
                    id: 10,
                    label: "FFB Preset",
                    desc: "Switch between Real Sim, Balanced, Light, and Direct Drive (0% min force) profiles.",
                    kind: RowKind::Value {
                        text: preset_name.to_string(),
                        frac: PRESET_IDX.load(Relaxed).rem_euclid(4) as f32 / 3.0,
                    },
                },
                MenuItem {
                    id: 11,
                    label: "Master FFB Gain",
                    desc: "Overall force feedback strength sent to your steering wheel motor.",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.ffb_gain * 100.0),
                        frac: (cfg.ffb_gain / 2.0).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 12,
                    label: "Self-Aligning Torque",
                    desc: "Tire cornering & drift counter-steer pull back toward travel direction.",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.sat_gain * 100.0),
                        frac: (cfg.sat_gain / 2.0).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 13,
                    label: "Steering Damper",
                    desc: "Viscous resistance on the wheel to smooth oscillations and curb snap.",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.damper * 100.0),
                        frac: cfg.damper.clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 24,
                    label: "FFB Smoothing",
                    desc: "Low-pass filter to eliminate high-frequency jitter on Direct Drive wheels (0% - 95%).",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.ffb_smoothing * 100.0),
                        frac: (cfg.ffb_smoothing / 0.95).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 14,
                    label: "Min Force Boost",
                    desc: "Helps belt/gear wheels (DFGT/G25/G29) overcome mechanical deadzone.",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.min_force * 100.0),
                        frac: (cfg.min_force / 0.25).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 15,
                    label: "Road Surface Feel",
                    desc: "Suspension & road bump feedback (0% recommended for cleanest steering).",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.road_gain * 100.0),
                        frac: (cfg.road_gain / 2.0).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 16,
                    label: "Engine / Curb Vibe",
                    desc: "High-frequency vibration overlay (0% recommended to avoid wheel rattle).",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.vibe_gain * 100.0),
                        frac: (cfg.vibe_gain / 2.0).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 17,
                    label: "Wheel Range (HW)",
                    desc: "Physical wheel rotation angle configured in your wheel driver (e.g. 900 deg).",
                    kind: RowKind::Value {
                        text: format!("{:.0} deg", cfg.hw_angle),
                        frac: ((cfg.hw_angle - 180.0) / 1260.0).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 18,
                    label: "Steer Lock (Game)",
                    desc: "Virtual steering lock angle; lower = faster steering, higher = more precision.",
                    kind: RowKind::Value {
                        text: format!("{:.0} deg", cfg.lock_angle),
                        frac: ((cfg.lock_angle - 180.0) / 900.0).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 19,
                    label: "Anti-Deadzone",
                    desc: "Compensates for GTA's built-in analog stick center deadzone.",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.anti_deadzone * 100.0),
                        frac: (cfg.anti_deadzone / 0.40).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 20,
                    label: "Wheel & FFB Active",
                    desc: "Master enable/disable switch for wheel steering and force feedback.",
                    kind: RowKind::Toggle(cfg.enabled),
                },
                MenuItem {
                    id: 21,
                    label: "Invert FFB Polarity",
                    desc: "Flip force feedback direction if your wheel brand pulls into turns instead of straightening.",
                    kind: RowKind::Toggle(cfg.ffb_invert),
                },
                MenuItem {
                    id: 22,
                    label: "FFB Soft-Clip Guard",
                    desc: "Smoothly compresses forces above 80% so heavy drifts keep road detail without flat-topping.",
                    kind: RowKind::Toggle(cfg.ffb_soft_clip),
                },
                MenuItem {
                    id: 23,
                    label: "Auto-FFB Clipping Tuner",
                    desc: "Automatically tunes Master FFB Gain while driving to maximize torque with 0% clipping.",
                    kind: RowKind::Toggle(cfg.auto_ffb),
                },
            ]
        }
        Page::Gearbox => vec![
            MenuItem {
                id: 30,
                label: "Transmission Mode",
                desc: "Automatic (stock), Sequential (paddles), or H-Shifter (6-speed + Reverse).",
                kind: RowKind::Value {
                    text: cfg.transmission.label().to_string(),
                    frac: match cfg.transmission {
                        TransmissionMode::Automatic => 0.0,
                        TransmissionMode::Sequential => 0.5,
                        TransmissionMode::HShifter => 1.0,
                    },
                },
            },
            MenuItem {
                id: 31,
                label: "Realistic Clutch",
                desc: "Assetto-style bite point, creep, gear grind and true engine stall shutoff.",
                kind: RowKind::Toggle(cfg.realistic_clutch),
            },
            MenuItem {
                id: 32,
                label: "Clutch & Stall Realism",
                desc: "Controls how strictly the engine stalls on low RPM or high-gear starts.",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.clutch_realism * 100.0),
                    frac: cfg.clutch_realism.clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 33,
                label: "Pedals as Keys (PWM)",
                desc: "Delta-sigma throttle/brake modulation. Off = direct analog.",
                kind: RowKind::Toggle(cfg.pedals_as_keys),
            },
            MenuItem {
                id: 34,
                label: "Pedal Deadzone",
                desc: "Ignore small resting pedal jitter (0% - 15%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.pedal_deadzone * 100.0),
                    frac: (cfg.pedal_deadzone / 0.15).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 35,
                label: "Clutch Bite Point",
                desc: "Clutch pedal travel where the clutch disengages & bite zone starts (40% - 92%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.clutch_bite * 100.0),
                    frac: ((cfg.clutch_bite - 0.40) / 0.52).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 36,
                label: "Manual Ignition Only",
                desc: "Disable gas/brake auto-start when engine is off (requires Engine Start/Stop binding).",
                kind: RowKind::Toggle(cfg.manual_ignition_only),
            },
            MenuItem {
                id: 37,
                label: "Keep Engine On Exit",
                desc: "Leave the vehicle running on exit unless you shut it off with Engine Start/Stop first.",
                kind: RowKind::Toggle(cfg.keep_engine_on_exit),
            },
        ],
        Page::CameraHud => vec![
            MenuItem {
                id: 40,
                label: "Camera Follow Mode",
                desc: "Off (manual), Chase, Drift Apex, or First Person (dynamic cockpit drivecam).",
                kind: RowKind::Value {
                    text: cfg.cam_mode.label().to_string(),
                    frac: match cfg.cam_mode {
                        CameraFollowMode::Off => 0.0,
                        CameraFollowMode::Chase => 0.33,
                        CameraFollowMode::DriftApex => 0.67,
                        CameraFollowMode::FirstPerson => 1.0,
                    },
                },
            },
            MenuItem {
                id: 41,
                label: "Camera Follow Speed",
                desc: "How quickly the camera centers behind the car when driving or turning.",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.cam_follow * 100.0),
                    frac: ((cfg.cam_follow - 0.1) / 1.9).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 42,
                label: "Drift Apex Look",
                desc: "How strongly Drift Apex mode looks toward the corner/drift direction (0 - 40 deg).",
                kind: RowKind::Value {
                    text: format!("{:.0} deg", cfg.cam_apex),
                    frac: (cfg.cam_apex / 40.0).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 43,
                label: "RPM & Speed HUD",
                desc: "Show compact bottom-right tachometer, gear indicator and speedometer.",
                kind: RowKind::Toggle(cfg.hud_enabled),
            },
            MenuItem {
                id: 44,
                label: "Speedometer Unit",
                desc: "Switch the on-screen speedometer between KM/H and MPH.",
                kind: RowKind::Value {
                    text: if cfg.hud_mph { "MPH" } else { "KM/H" }.to_string(),
                    frac: if cfg.hud_mph { 1.0 } else { 0.0 },
                },
            },
            MenuItem {
                id: 45,
                label: "Pedal & FFB Telemetry",
                desc: "Show live Clutch / Brake / Gas / FFB clipping bars on the bottom-right HUD.",
                kind: RowKind::Toggle(cfg.hud_telemetry),
            },
            MenuItem {
                id: 46,
                label: "FP Seat Fore / Aft",
                desc: "First-Person seat forward/back (-20 to +20 cm; auto-saves per car when seated).",
                kind: RowKind::Value {
                    text: {
                        let sy = if camera::current_vehicle_model() != 0 {
                            camera::current_seat_y()
                        } else {
                            cfg.fp_seat_y
                        };
                        format!("{:+.0} cm", sy * 100.0)
                    },
                    frac: {
                        let sy = if camera::current_vehicle_model() != 0 {
                            camera::current_seat_y()
                        } else {
                            cfg.fp_seat_y
                        };
                        ((sy + 0.20) / 0.40).clamp(0.0, 1.0)
                    },
                },
            },
            MenuItem {
                id: 47,
                label: "FP Seat Height",
                desc: "First-Person seat up/down (-15 to +15 cm; auto-saves per car when seated).",
                kind: RowKind::Value {
                    text: {
                        let sz = if camera::current_vehicle_model() != 0 {
                            camera::current_seat_z()
                        } else {
                            cfg.fp_seat_z
                        };
                        format!("{:+.0} cm", sz * 100.0)
                    },
                    frac: {
                        let sz = if camera::current_vehicle_model() != 0 {
                            camera::current_seat_z()
                        } else {
                            cfg.fp_seat_z
                        };
                        ((sz + 0.15) / 0.30).clamp(0.0, 1.0)
                    },
                },
            },
            MenuItem {
                id: 48,
                label: "FP Dynamic Speed FOV",
                desc: "How much cockpit FOV widens at high speed in First Person mode (0% - 30%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.fp_fov_boost * 100.0),
                    frac: (cfg.fp_fov_boost / 0.30).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 49,
                label: "FP Base FOV (This Car)",
                desc: "Per-vehicle First-Person FOV (auto-saves per model; [ / ] keys or Del to reset).",
                kind: RowKind::Value {
                    text: if camera::current_vehicle_model() == 0 {
                        "Not in Car".to_string()
                    } else {
                        format!("{:.0}%", camera::current_base_fov() * 100.0)
                    },
                    frac: ((camera::current_base_fov() - 0.60) / 1.0).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 70,
                label: "SimHub UDP Telemetry",
                desc: "Stream live Forza Horizon 5 UDP telemetry to SimHub (Wind, Bass Shakers, Dashes).",
                kind: RowKind::Toggle(cfg.simhub_enabled),
            },
            MenuItem {
                id: 71,
                label: "SimHub UDP Port",
                desc: "Target UDP port for SimHub (L/R cycles 9999/20777/5300/5555/4444; Del resets to 9999).",
                kind: RowKind::Value {
                    text: format!("{}", if cfg.simhub_port == 0 { 9999 } else { cfg.simhub_port }),
                    frac: match cfg.simhub_port {
                        0 | 9999 => 0.0,
                        20777 => 0.25,
                        5300 => 0.5,
                        5555 => 0.75,
                        4444 => 1.0,
                        _ => 0.5,
                    },
                },
            },
        ],
        Page::Bindings => {
            let wiz = WIZARD_STEP.load(Relaxed);
            let wiz_label = if wiz >= 0 {
                "Wizard Active (Esc Cancel)"
            } else {
                "Shifter Wizard (R -> 1..6)"
            };
            let mut v = vec![
                MenuItem {
                    id: 50,
                    label: wiz_label,
                    desc: "Step-by-step binding for Reverse and Gears 1 through 6. Press Enter to start.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 51,
                    label: "Rescan Devices",
                    desc: "Re-scan USB DirectInput devices if you plugged in your wheel or pedals mid-game.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 52,
                    label: "Clear All Bindings",
                    desc: "Reset every wheel, pedal, button, and H-shifter binding back to Unbound.",
                    kind: RowKind::Action,
                },
            ];
            let defs: [(i32, &'static str, &'static str, String); 21] = [
                (0, "Steer Axis", "Turn your wheel left/right after pressing Enter.", fmt_axis_bind(cfg.bind_steer)),
                (1, "Throttle Pedal", "Press your gas pedal after pressing Enter.", fmt_axis_bind(cfg.bind_gas)),
                (2, "Brake Pedal", "Press your brake pedal after pressing Enter.", fmt_axis_bind(cfg.bind_brake)),
                (3, "Clutch Pedal", "Press your clutch pedal after pressing Enter.", fmt_axis_bind(cfg.bind_clutch)),
                (4, "Shift Up", "Press your upshift paddle/lever after Enter.", fmt_btn_bind(cfg.bind_shift_up)),
                (5, "Shift Down", "Press your downshift paddle/lever after Enter.", fmt_btn_bind(cfg.bind_shift_down)),
                (6, "Handbrake", "Press button OR pull analog handbrake after Enter.", if cfg.bind_handbrake_axis.is_some() { fmt_axis_bind(cfg.bind_handbrake_axis) } else { fmt_btn_bind(cfg.bind_handbrake) }),
                (7, "Clutch Button", "Optional digital clutch button for wheels without a 3rd pedal.", fmt_btn_bind(cfg.bind_clutch_btn)),
                (8, "H-Gear: Reverse", "Slot shifter into Reverse (Del to clear).", fmt_btn_bind(cfg.bind_gears[0])),
                (9, "H-Gear: 1st", "Slot shifter into 1st gear (Del to clear).", fmt_btn_bind(cfg.bind_gears[1])),
                (10, "H-Gear: 2nd", "Slot shifter into 2nd gear (Del to clear).", fmt_btn_bind(cfg.bind_gears[2])),
                (11, "H-Gear: 3rd", "Slot shifter into 3rd gear (Del to clear).", fmt_btn_bind(cfg.bind_gears[3])),
                (12, "H-Gear: 4th", "Slot shifter into 4th gear (Del to clear).", fmt_btn_bind(cfg.bind_gears[4])),
                (13, "H-Gear: 5th", "Slot shifter into 5th gear (Del to clear).", fmt_btn_bind(cfg.bind_gears[5])),
                (14, "H-Gear: 6th", "Slot shifter into 6th gear (Del to clear).", fmt_btn_bind(cfg.bind_gears[6])),
                (15, "Engine Start / Stop", "Press button to toggle engine ON/OFF (and crank after stall).", fmt_btn_bind(cfg.bind_starter)),
                (16, "Horn", "Hold button to sound horn (E).", fmt_btn_bind(cfg.bind_horn)),
                (17, "Headlights", "Press button to toggle headlights (H).", fmt_btn_bind(cfg.bind_lights)),
                (18, "Cruise Control", "Press button to toggle Cruise Control at current speed.", fmt_btn_bind(cfg.bind_cruise)),
                (19, "Center View", "Press button to recenter camera straight ahead.", fmt_btn_bind(cfg.bind_center_view)),
                (20, "Auto Reverse Toggle", "In Automatic mode, toggles D/R when stopped (disables brake-to-reverse).", fmt_btn_bind(cfg.bind_auto_reverse)),
            ];
            for (idx, lbl, desc, txt) in defs {
                v.push(MenuItem {
                    id: 100 + idx,
                    label: lbl,
                    desc,
                    kind: RowKind::Binding {
                        text: txt,
                        learn_idx: idx,
                        learning: is_learning(idx),
                    },
                });
            }
            v
        }
        Page::Fun => vec![
            MenuItem {
                id: 60,
                label: "Drift Counter-Steer Boost",
                desc: "Extra counter-steer whip & gyro assist for effortless tandem drifts (0% - 100%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.drift_assist * 100.0),
                    frac: cfg.drift_assist.clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 61,
                label: "2-Step Launch Control",
                desc: "Hold Clutch/Neutral + Full Gas at standstill to bounce off Launch RPM.",
                kind: RowKind::Value {
                    text: if cfg.launch_rpm < 2500.0 {
                        "OFF".to_string()
                    } else {
                        format!("{:.0} RPM", cfg.launch_rpm)
                    },
                    frac: if cfg.launch_rpm < 2500.0 {
                        0.0
                    } else {
                        ((cfg.launch_rpm - 2500.0) / 4000.0).clamp(0.0, 1.0)
                    },
                },
            },
            MenuItem {
                id: 62,
                label: "Auto-Blip Downshift",
                desc: "Automatically rev-matches throttle on Sequential & H-Shifter downshifts.",
                kind: RowKind::Toggle(cfg.auto_blip),
            },
            MenuItem {
                id: 67,
                label: "Ignition-Cut Upshift",
                desc: "Brief 75ms throttle/ignition cut on upshifts for realistic sequential shift snap.",
                kind: RowKind::Toggle(cfg.ign_cut_shift),
            },
            MenuItem {
                id: 63,
                label: "Rack Weight (Power Steer)",
                desc: "Adjusts steering rack heaviness without altering drift/curb forces (50% - 150%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.rack_weight * 100.0),
                    frac: ((cfg.rack_weight - 0.50) / 1.0).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 64,
                label: "Dry-Steer Tire Scrub",
                desc: "Heavy realistic tire scrub resistance when turning the wheel while parked.",
                kind: RowKind::Toggle(cfg.dry_steer_scrub),
            },
            MenuItem {
                id: 65,
                label: "Cruise Control",
                desc: "Hold current driving speed smoothly (brake, clutch, or toggle to cancel).",
                kind: RowKind::Toggle(CRUISE_ACTIVE.load(Relaxed)),
            },
            MenuItem {
                id: 66,
                label: "City Speed Limiter",
                desc: "Cap maximum speed at 30 - 220 km/h (useful for realistic First-Person cruising).",
                kind: RowKind::Value {
                    text: if cfg.speed_limiter_kmh < 20.0 {
                        "OFF".to_string()
                    } else {
                        format!("{:.0} KM/H", cfg.speed_limiter_kmh)
                    },
                    frac: if cfg.speed_limiter_kmh < 20.0 {
                        0.0
                    } else {
                        ((cfg.speed_limiter_kmh - 20.0) / 200.0).clamp(0.0, 1.0)
                    },
                },
            },
        ],
    }
}

fn ensure_scroll(sel: i32, total: i32) {
    let mut top = SCROLL_TOP.load(Relaxed);
    if sel < top {
        top = sel;
    } else if sel >= top + VISIBLE_ROWS {
        top = sel - VISIBLE_ROWS + 1;
    }
    let max_top = (total - VISIBLE_ROWS).max(0);
    SCROLL_TOP.store(top.clamp(0, max_top), Relaxed);
}

fn open_page(p: Page) {
    PAGE_ID.store(p as i32, Relaxed);
    SEL_ROW.store(0, Relaxed);
    SCROLL_TOP.store(0, Relaxed);
}

fn activate_item(item: &MenuItem, lr: i32, enter: bool, del: bool) {
    match item.id {
        1..=4 => {
            if enter {
                open_page(Page::from_i32(item.id));
            }
        }
        7 => {
            if enter {
                open_page(Page::Fun);
            }
        }
        5 => {
            if enter {
                let c = get_config();
                save_config(&c);
                SAVED_FLASH.store(24, Relaxed);
            }
        }
        6 => {
            if enter {
                let mut def = Config::default();
                let cur = get_config();
                def.bind_steer = cur.bind_steer;
                def.bind_gas = cur.bind_gas;
                def.bind_brake = cur.bind_brake;
                def.bind_clutch = cur.bind_clutch;
                def.bind_shift_up = cur.bind_shift_up;
                def.bind_shift_down = cur.bind_shift_down;
                def.bind_handbrake = cur.bind_handbrake;
                def.bind_handbrake_axis = cur.bind_handbrake_axis;
                def.bind_clutch_btn = cur.bind_clutch_btn;
                def.bind_starter = cur.bind_starter;
                def.bind_horn = cur.bind_horn;
                def.bind_lights = cur.bind_lights;
                def.bind_cruise = cur.bind_cruise;
                def.bind_center_view = cur.bind_center_view;
                def.bind_auto_reverse = cur.bind_auto_reverse;
                def.bind_gears = cur.bind_gears;
                def.veh_cams = cur.veh_cams.clone();
                update_config(|c| *c = def);
                save_config(&get_config());
                SAVED_FLASH.store(24, Relaxed);
            }
        }
        10 => {
            let p = if lr != 0 { PRESET_IDX.load(Relaxed) + lr } else if enter { PRESET_IDX.load(Relaxed) + 1 } else { PRESET_IDX.load(Relaxed) };
            apply_preset(p);
        }
        11 => if lr != 0 { update_config(|c| c.ffb_gain = (c.ffb_gain + lr as f32 * 0.05).clamp(0.0, 2.0)); }
        12 => if lr != 0 { update_config(|c| c.sat_gain = (c.sat_gain + lr as f32 * 0.05).clamp(0.0, 2.0)); }
        13 => if lr != 0 { update_config(|c| c.damper = (c.damper + lr as f32 * 0.02).clamp(0.0, 1.0)); }
        24 => if lr != 0 { update_config(|c| c.ffb_smoothing = (c.ffb_smoothing + lr as f32 * 0.05).clamp(0.0, 0.95)); }
        14 => if lr != 0 { update_config(|c| c.min_force = (c.min_force + lr as f32 * 0.01).clamp(0.0, 0.25)); }
        15 => if lr != 0 { update_config(|c| c.road_gain = (c.road_gain + lr as f32 * 0.05).clamp(0.0, 2.0)); }
        16 => if lr != 0 { update_config(|c| c.vibe_gain = (c.vibe_gain + lr as f32 * 0.05).clamp(0.0, 2.0)); }
        17 => if lr != 0 { update_config(|c| c.hw_angle = (c.hw_angle + lr as f32 * 30.0).clamp(180.0, 1440.0)); }
        18 => if lr != 0 { update_config(|c| c.lock_angle = (c.lock_angle + lr as f32 * 30.0).clamp(180.0, 1080.0)); }
        19 => if lr != 0 { update_config(|c| c.anti_deadzone = (c.anti_deadzone + lr as f32 * 0.02).clamp(0.0, 0.40)); }
        20 => if enter || lr != 0 { update_config(|c| c.enabled = !c.enabled); }
        21 => if enter || lr != 0 { update_config(|c| c.ffb_invert = !c.ffb_invert); }
        22 => if enter || lr != 0 { update_config(|c| c.ffb_soft_clip = !c.ffb_soft_clip); }
        23 => if enter || lr != 0 { update_config(|c| c.auto_ffb = !c.auto_ffb); }
        30 => {
            if enter || lr != 0 {
                let d = if lr < 0 { -1 } else { 1 };
                update_config(|c| {
                    c.transmission = match (c.transmission, d) {
                        (TransmissionMode::Automatic, 1) => TransmissionMode::Sequential,
                        (TransmissionMode::Sequential, 1) => TransmissionMode::HShifter,
                        (TransmissionMode::HShifter, 1) => TransmissionMode::Automatic,
                        (TransmissionMode::Automatic, _) => TransmissionMode::HShifter,
                        (TransmissionMode::Sequential, _) => TransmissionMode::Automatic,
                        (TransmissionMode::HShifter, _) => TransmissionMode::Sequential,
                    };
                });
            }
        }
        31 => if enter || lr != 0 { update_config(|c| c.realistic_clutch = !c.realistic_clutch); }
        32 => if lr != 0 { update_config(|c| c.clutch_realism = (c.clutch_realism + lr as f32 * 0.05).clamp(0.0, 1.0)); }
        33 => if enter || lr != 0 { update_config(|c| c.pedals_as_keys = !c.pedals_as_keys); }
        34 => if lr != 0 { update_config(|c| c.pedal_deadzone = (c.pedal_deadzone + lr as f32 * 0.01).clamp(0.0, 0.15)); }
        35 => if lr != 0 { update_config(|c| c.clutch_bite = (c.clutch_bite + lr as f32 * 0.02).clamp(0.40, 0.92)); }
        36 => if enter || lr != 0 { update_config(|c| c.manual_ignition_only = !c.manual_ignition_only); }
        37 => if enter || lr != 0 { update_config(|c| c.keep_engine_on_exit = !c.keep_engine_on_exit); }
        40 => {
            if enter || lr != 0 {
                let d = if lr < 0 { -1 } else { 1 };
                update_config(|c| {
                    c.cam_mode = match (c.cam_mode, d) {
                        (CameraFollowMode::Off, 1) => CameraFollowMode::Chase,
                        (CameraFollowMode::Chase, 1) => CameraFollowMode::DriftApex,
                        (CameraFollowMode::DriftApex, 1) => CameraFollowMode::FirstPerson,
                        (CameraFollowMode::FirstPerson, 1) => CameraFollowMode::Off,
                        (CameraFollowMode::Off, _) => CameraFollowMode::FirstPerson,
                        (CameraFollowMode::Chase, _) => CameraFollowMode::Off,
                        (CameraFollowMode::DriftApex, _) => CameraFollowMode::Chase,
                        (CameraFollowMode::FirstPerson, _) => CameraFollowMode::DriftApex,
                    };
                });
            }
        }
        41 => if lr != 0 { update_config(|c| c.cam_follow = (c.cam_follow + lr as f32 * 0.05).clamp(0.1, 2.0)); }
        42 => if lr != 0 { update_config(|c| c.cam_apex = (c.cam_apex + lr as f32 * 1.0).clamp(0.0, 40.0)); }
        43 => if enter || lr != 0 { update_config(|c| c.hud_enabled = !c.hud_enabled); }
        44 => if enter || lr != 0 { update_config(|c| c.hud_mph = !c.hud_mph); }
        45 => if enter || lr != 0 { update_config(|c| c.hud_telemetry = !c.hud_telemetry); }
        46 => {
            if camera::current_vehicle_model() != 0 {
                if del {
                    camera::adjust_current_seat_y(get_config().fp_seat_y - camera::current_seat_y());
                } else if lr != 0 {
                    camera::adjust_current_seat_y(lr as f32 * 0.02);
                }
            } else if lr != 0 {
                update_config(|c| c.fp_seat_y = (c.fp_seat_y + lr as f32 * 0.02).clamp(-0.20, 0.20));
            }
        }
        47 => {
            if camera::current_vehicle_model() != 0 {
                if del {
                    camera::adjust_current_seat_z(get_config().fp_seat_z - camera::current_seat_z());
                } else if lr != 0 {
                    camera::adjust_current_seat_z(lr as f32 * 0.02);
                }
            } else if lr != 0 {
                update_config(|c| c.fp_seat_z = (c.fp_seat_z + lr as f32 * 0.02).clamp(-0.15, 0.15));
            }
        }
        48 => if lr != 0 { update_config(|c| c.fp_fov_boost = (c.fp_fov_boost + lr as f32 * 0.02).clamp(0.0, 0.30)); }
        49 => {
            if del {
                camera::reset_current_fov();
            } else if lr != 0 {
                camera::adjust_current_fov(lr as f32 * 0.02);
            }
        }
        70 => if enter || lr != 0 { update_config(|c| c.simhub_enabled = !c.simhub_enabled); }
        71 => {
            if del {
                update_config(|c| c.simhub_port = 9999);
            } else if enter || lr != 0 {
                const PORTS: [u16; 5] = [9999, 20777, 5300, 5555, 4444];
                let d: isize = if lr < 0 { -1 } else { 1 };
                update_config(|c| {
                    let cur = if c.simhub_port == 0 { 9999 } else { c.simhub_port };
                    let idx = PORTS.iter().position(|&p| p == cur).unwrap_or(0) as isize;
                    let next = (idx + d).rem_euclid(PORTS.len() as isize) as usize;
                    c.simhub_port = PORTS[next];
                });
            }
        }
        50 => {
            if enter {
                if WIZARD_STEP.load(Relaxed) >= 0 {
                    cancel_learn();
                } else {
                    start_shifter_wizard();
                }
            }
        }
        51 => {
            if enter {
                RESCAN_REQ.store(true, Relaxed);
            }
        }
        52 => {
            if enter {
                update_config(|c| {
                    for idx in 0..=20 {
                        clear_binding(c, idx);
                    }
                });
                save_config(&get_config());
                SAVED_FLASH.store(24, Relaxed);
            }
        }
        60 => if lr != 0 { update_config(|c| c.drift_assist = (c.drift_assist + lr as f32 * 0.05).clamp(0.0, 1.0)); }
        61 => if lr != 0 {
            update_config(|c| {
                let next = if c.launch_rpm < 2500.0 {
                    if lr > 0 { 3000.0 } else { 0.0 }
                } else {
                    c.launch_rpm + lr as f32 * 250.0
                };
                c.launch_rpm = if next < 2500.0 { 0.0 } else { next.clamp(2500.0, 6500.0) };
            });
        }
        62 => if enter || lr != 0 { update_config(|c| c.auto_blip = !c.auto_blip); }
        63 => if lr != 0 { update_config(|c| c.rack_weight = (c.rack_weight + lr as f32 * 0.05).clamp(0.50, 1.50)); }
        64 => if enter || lr != 0 { update_config(|c| c.dry_steer_scrub = !c.dry_steer_scrub); }
        65 => if enter || lr != 0 { CRUISE_TOGGLE_REQ.store(true, Relaxed); }
        67 => if enter || lr != 0 { update_config(|c| c.ign_cut_shift = !c.ign_cut_shift); }
        66 => if lr != 0 {
            update_config(|c| {
                let next = if c.speed_limiter_kmh < 20.0 {
                    if lr > 0 { 50.0 } else { 0.0 }
                } else {
                    c.speed_limiter_kmh + lr as f32 * 10.0
                };
                c.speed_limiter_kmh = if next < 30.0 { 0.0 } else { next.clamp(30.0, 220.0) };
            });
        }
        100..=120 => {
            let bind_idx = item.id - 100;
            if del {
                update_config(|c| clear_binding(c, bind_idx));
            } else if enter {
                WIZARD_STEP.store(-1, Relaxed);
                PENDING_LEARN.store(bind_idx, Relaxed);
            }
        }
        _ => {}
    }
}

fn set_item_frac(item_id: i32, frac: f32) {
    let t = frac.clamp(0.0, 1.0);
    match item_id {
        11 => update_config(|c| c.ffb_gain = (t * 2.0 * 20.0).round() / 20.0),
        12 => update_config(|c| c.sat_gain = (t * 2.0 * 20.0).round() / 20.0),
        13 => update_config(|c| c.damper = (t * 50.0).round() / 50.0),
        24 => update_config(|c| c.ffb_smoothing = (t * 0.95 * 20.0).round() / 20.0),
        14 => update_config(|c| c.min_force = (t * 0.25 * 100.0).round() / 100.0),
        15 => update_config(|c| c.road_gain = (t * 2.0 * 20.0).round() / 20.0),
        16 => update_config(|c| c.vibe_gain = (t * 2.0 * 20.0).round() / 20.0),
        17 => update_config(|c| c.hw_angle = ((180.0 + t * 1260.0) / 30.0).round() * 30.0),
        18 => update_config(|c| c.lock_angle = ((180.0 + t * 900.0) / 30.0).round() * 30.0),
        19 => update_config(|c| c.anti_deadzone = (t * 0.40 * 50.0).round() / 50.0),
        32 => update_config(|c| c.clutch_realism = (t * 20.0).round() / 20.0),
        34 => update_config(|c| c.pedal_deadzone = (t * 0.15 * 100.0).round() / 100.0),
        35 => update_config(|c| c.clutch_bite = ((0.40 + t * 0.52) * 50.0).round() / 50.0),
        41 => update_config(|c| c.cam_follow = ((0.1 + t * 1.9) * 20.0).round() / 20.0),
        42 => update_config(|c| c.cam_apex = (t * 40.0).round()),
        46 => {
            let next = ((-0.20 + t * 0.40) * 50.0).round() / 50.0;
            if camera::current_vehicle_model() != 0 {
                camera::adjust_current_seat_y(next - camera::current_seat_y());
            } else {
                update_config(|c| c.fp_seat_y = next);
            }
        }
        47 => {
            let next = ((-0.15 + t * 0.30) * 50.0).round() / 50.0;
            if camera::current_vehicle_model() != 0 {
                camera::adjust_current_seat_z(next - camera::current_seat_z());
            } else {
                update_config(|c| c.fp_seat_z = next);
            }
        }
        48 => update_config(|c| c.fp_fov_boost = (t * 0.30 * 50.0).round() / 50.0),
        49 => {
            let model = camera::current_vehicle_model();
            if model != 0 {
                let next = ((0.60 + t * 1.0) * 50.0).round() / 50.0;
                camera::adjust_current_fov(next - camera::current_base_fov());
            }
        }
        60 => update_config(|c| c.drift_assist = (t * 20.0).round() / 20.0),
        61 => update_config(|c| c.launch_rpm = if t < 0.05 { 0.0 } else { ((2500.0 + t * 4000.0) / 250.0).round() * 250.0 }),
        63 => update_config(|c| c.rack_weight = ((0.50 + t * 1.0) * 20.0).round() / 20.0),
        66 => update_config(|c| c.speed_limiter_kmh = if t < 0.05 { 0.0 } else { ((30.0 + t * 190.0) / 10.0).round() * 10.0 }),
        _ => {}
    }
}

fn handle_keys(up: bool, down: bool, left: bool, right: bool, enter: bool, back: bool, del: bool) {
    if LEARN_MODE.lock().ok().is_some_and(|g| g.is_some()) {
        if back {
            cancel_learn();
        }
        return;
    }

    let page = Page::from_i32(PAGE_ID.load(Relaxed));
    let cfg = get_config();
    let items = build_items(page, &cfg);
    let total = items.len() as i32;
    if total == 0 {
        return;
    }

    let mut sel = SEL_ROW.load(Relaxed).clamp(0, total - 1);
    if up {
        sel = (sel - 1).rem_euclid(total);
        SEL_ROW.store(sel, Relaxed);
    }
    if down {
        sel = (sel + 1).rem_euclid(total);
        SEL_ROW.store(sel, Relaxed);
    }
    ensure_scroll(sel, total);

    if back {
        if page != Page::Main {
            open_page(Page::Main);
        } else {
            MENU_OPEN.store(false, Relaxed);
        }
        return;
    }

    let lr = if right { 1 } else if left { -1 } else { 0 };
    if lr != 0 || enter || del {
        activate_item(&items[sel as usize], lr, enter, del);
    }
}

fn handle_click(hwnd: HWND, x: i32, y: i32, right_click: bool) {
    let page = Page::from_i32(PAGE_ID.load(Relaxed));
    if right_click || (y >= BANNER_H && y < LIST_Y && page != Page::Main && x < 120) {
        if LEARN_MODE.lock().ok().is_some_and(|g| g.is_some()) {
            cancel_learn();
        } else if page != Page::Main {
            open_page(Page::Main);
        } else {
            MENU_OPEN.store(false, Relaxed);
        }
        return;
    }

    if y >= LIST_Y && y < LIST_Y + LIST_H {
        let cfg = get_config();
        let items = build_items(page, &cfg);
        let top = SCROLL_TOP.load(Relaxed);
        let idx = top + (y - LIST_Y) / ROW_H;
        if idx >= 0 && (idx as usize) < items.len() {
            SEL_ROW.store(idx, Relaxed);
            let item = &items[idx as usize];
            match item.kind {
                RowKind::Value { .. } => {
                    if x >= 220 {
                        let lr = if x < 295 { -1 } else { 1 };
                        activate_item(item, lr, false, false);
                        DRAG_ROW.store(item.id, Relaxed);
                        unsafe { SetCapture(hwnd) };
                    } else {
                        activate_item(item, 0, true, false);
                    }
                }
                _ => activate_item(item, 0, true, false),
            }
        }
    }
}

fn draw_menu(hdc: HDC) {
    let page = Page::from_i32(PAGE_ID.load(Relaxed));
    let cfg = get_config();
    let items = build_items(page, &cfg);
    let total = items.len() as i32;
    let sel = SEL_ROW.load(Relaxed).clamp(0, (total - 1).max(0));
    ensure_scroll(sel, total);
    let top = SCROLL_TOP.load(Relaxed);

    fill_rect(hdc, 0, 0, WIN_W, WIN_H, C_BG);

    // 1. GTA-style Header Banner
    fill_rect(hdc, 0, 0, WIN_W, BANNER_H, C_BANNER);
    fill_rect(hdc, 0, 0, WIN_W, 3, C_ACCENT);
    fill_rect(hdc, 0, BANNER_H - 2, WIN_W, BANNER_H, C_ACCENT);

    let f_title = unsafe {
        CreateFontW(
            28, 0, 0, 0, 900, 1, 0, 0,
            FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5), 0,
            PCWSTR(to_wide("Segoe UI").as_ptr()),
        )
    };
    let f_bold = unsafe {
        CreateFontW(
            16, 0, 0, 0, 700, 0, 0, 0,
            FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5), 0,
            PCWSTR(to_wide("Segoe UI").as_ptr()),
        )
    };
    let f_reg = unsafe {
        CreateFontW(
            15, 0, 0, 0, 500, 0, 0, 0,
            FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5), 0,
            PCWSTR(to_wide("Segoe UI").as_ptr()),
        )
    };
    let f_sm = unsafe {
        CreateFontW(
            13, 0, 0, 0, 500, 0, 0, 0,
            FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5), 0,
            PCWSTR(to_wide("Segoe UI").as_ptr()),
        )
    };

    unsafe {
        let _ = SetBkMode(hdc, TRANSPARENT);
        let old = SelectObject(hdc, f_title.into());
        draw_text(hdc, 16, 12, "WHEELFFB", C_TXT);
        SelectObject(hdc, f_sm.into());
        draw_text(hdc, 18, 46, "SIMULATION & DRIVETRAIN  v2.11", C_ACCENT);

        let gear = SHOWN_GEAR.load(Relaxed);
        let g_str = match gear {
            -2 => "--".to_string(),
            -1 => "N".to_string(),
            0 => "R".to_string(),
            g => format!("G{g}"),
        };
        let badge = if is_stalled() {
            ("STALLED", C_RED)
        } else if is_manually_off() {
            ("ENG OFF", C_MUTED)
        } else if is_grinding() {
            ("GRIND", C_ACCENT)
        } else if is_hooked() {
            ("ACTIVE", C_GREEN)
        } else {
            ("STANDBY", C_MUTED)
        };
        SelectObject(hdc, f_bold.into());
        draw_text_right(hdc, WIN_W - 14, 16, badge.0, badge.1, 8);
        SelectObject(hdc, f_sm.into());
        let rpm = f32::from_bits(SHOWN_RPM.load(Relaxed));
        draw_text_right(hdc, WIN_W - 14, 42, &format!("{g_str} | {rpm:.0} RPM"), C_TXT, 7);

        // 2. Breadcrumb + Counter Bar
        fill_rect(hdc, 0, BANNER_H, WIN_W, LIST_Y, C_CRUMB);
        SelectObject(hdc, f_sm.into());
        let crumb = if page == Page::Main {
            page.title().to_string()
        } else {
            format!("< {}", page.title())
        };
        draw_text(hdc, 12, BANNER_H + 6, &crumb, C_ACCENT);

        let saved = SAVED_FLASH.load(Relaxed);
        if saved > 0 {
            SAVED_FLASH.store(saved - 1, Relaxed);
            draw_text_right(hdc, WIN_W - 60, BANNER_H + 6, "SAVED", C_GREEN, 7);
        }
        draw_text_right(hdc, WIN_W - 12, BANNER_H + 6, &format!("{}/{}", sel + 1, total), C_TXT, 7);

        // 3. Single-column GTA list rows
        for slot in 0..VISIBLE_ROWS {
            let idx = top + slot;
            let ry = LIST_Y + slot * ROW_H;
            let base_bg = if slot % 2 == 0 { C_ROW_A } else { C_ROW_B };
            if idx >= total {
                fill_rect(hdc, 0, ry, WIN_W, ry + ROW_H, base_bg);
                continue;
            }
            let item = &items[idx as usize];
            let is_sel = idx == sel;
            if is_sel {
                fill_rect(hdc, 0, ry, WIN_W, ry + ROW_H, C_SEL_BG);
                fill_rect(hdc, 0, ry, 4, ry + ROW_H, C_ACCENT);
                SelectObject(hdc, f_bold.into());
            } else {
                fill_rect(hdc, 0, ry, WIN_W, ry + ROW_H, base_bg);
                SelectObject(hdc, f_reg.into());
            }

            let lbl_col = if is_sel { C_SEL_TXT } else { C_TXT };
            draw_text(hdc, 14, ry + 7, item.label, lbl_col);

            match &item.kind {
                RowKind::Submenu(_) => {
                    draw_text_right(hdc, WIN_W - 14, ry + 7, ">>>", if is_sel { C_SEL_TXT } else { C_ACCENT }, 8);
                }
                RowKind::Toggle(on) => {
                    let pill = if *on { "[ON]" } else { "[OFF]" };
                    let col = if is_sel {
                        if *on { 0x00157015 } else { 0x00404040 }
                    } else if *on {
                        C_GREEN
                    } else {
                        C_MUTED
                    };
                    draw_text_right(hdc, WIN_W - 14, ry + 7, pill, col, 8);
                }
                RowKind::Value { text, frac } => {
                    let val_s = format!("<  {text}  >");
                    draw_text_right(hdc, WIN_W - 14, ry + 7, &val_s, lbl_col, 7);
                    if is_sel {
                        let bw = 120;
                        let bx = WIN_W - 14 - bw;
                        fill_rect(hdc, bx, ry + ROW_H - 4, bx + bw, ry + ROW_H - 1, 0x00CCCCCC);
                        fill_rect(hdc, bx, ry + ROW_H - 4, bx + (bw as f32 * frac.clamp(0.0, 1.0)) as i32, ry + ROW_H - 1, C_ACCENT);
                    }
                }
                RowKind::Action => {
                    let tag = if item.id == 50 && WIZARD_STEP.load(Relaxed) >= 0 {
                        "..."
                    } else {
                        "[RUN]"
                    };
                    draw_text_right(hdc, WIN_W - 14, ry + 7, tag, if is_sel { C_SEL_TXT } else { C_CYAN }, 8);
                }
                RowKind::Binding { text, learning, .. } => {
                    let s = if *learning { "PRESS INPUT..." } else { text.as_str() };
                    let col = if *learning {
                        if is_sel { 0x000045AA } else { C_ACCENT }
                    } else {
                        lbl_col
                    };
                    draw_text_right(hdc, WIN_W - 14, ry + 7, s, col, 7);
                }
            }
        }

        // 4. Description box
        fill_rect(hdc, 0, DESC_Y, WIN_W, DESC_Y + 2, C_ACCENT);
        fill_rect(hdc, 0, DESC_Y + 2, WIN_W, FOOT_Y, C_CRUMB);
        if let Some(cur) = items.get(sel as usize) {
            SelectObject(hdc, f_sm.into());
            let words: Vec<&str> = cur.desc.split_whitespace().collect();
            let mut l1 = String::new();
            let mut l2 = String::new();
            for w in words {
                if l1.len() + w.len() + 1 <= 54 && l2.is_empty() {
                    if !l1.is_empty() { l1.push(' '); }
                    l1.push_str(w);
                } else {
                    if !l2.is_empty() { l2.push(' '); }
                    l2.push_str(w);
                }
            }
            draw_text(hdc, 12, DESC_Y + 10, &l1, C_TXT);
            if !l2.is_empty() {
                draw_text(hdc, 12, DESC_Y + 28, &l2, C_MUTED);
            }
        }

        // 5. Compact Live Telemetry Footer
        fill_rect(hdc, 0, FOOT_Y, WIN_W, WIN_H, C_BG);
        fill_rect(hdc, 0, FOOT_Y, WIN_W, FOOT_Y + 1, C_BORDER);
        let steer = f32::from_bits(LIVE_STEER_BITS.load(Relaxed)).clamp(-1.0, 1.0);
        let gas = f32::from_bits(LIVE_GAS_BITS.load(Relaxed)).clamp(0.0, 1.0);
        let brk = f32::from_bits(LIVE_BRAKE_BITS.load(Relaxed)).clamp(0.0, 1.0);
        let clt = f32::from_bits(LIVE_CLUTCH_BITS.load(Relaxed)).clamp(0.0, 1.0);
        let spd = f32::from_bits(LIVE_SPEED_BITS.load(Relaxed)) * if cfg.hud_mph { 2.23694 } else { 3.6 };
        let unit = if cfg.hud_mph { "MPH" } else { "KM/H" };

        SelectObject(hdc, f_sm.into());
        let dev0 = DEV_NAMES.lock().ok().and_then(|g| g.first().cloned()).unwrap_or_default();
        let dev_lbl = if dev0.is_empty() { "No Wheel Detected" } else { dev0.as_str() };
        draw_text(hdc, 12, FOOT_Y + 8, dev_lbl, C_MUTED);
        draw_text_right(hdc, WIN_W - 12, FOOT_Y + 8, &format!("{spd:.0} {unit}  |  Cam: {}", if camera::is_hooked() { "OK" } else { "--" }), C_TXT, 7);

        let bars: [(&str, f32, u32, bool); 4] = [
            ("STR", steer, C_ACCENT, true),
            ("GAS", gas, C_GREEN, false),
            ("BRK", brk, C_RED, false),
            ("CLT", clt, C_CYAN, false),
        ];
        for (i, (lbl, val, col, centered)) in bars.iter().enumerate() {
            let bx = 12 + i as i32 * 94;
            let by = FOOT_Y + 32;
            let bw = 86;
            draw_text(hdc, bx, by, lbl, C_MUTED);
            draw_box(hdc, bx, by + 16, bx + bw, by + 26, C_ROW_A, C_BORDER);
            if *centered {
                let mid = bx + bw / 2;
                let dx = (*val * (bw as f32 * 0.48)) as i32;
                let (l, r) = if dx >= 0 { (mid, mid + dx) } else { (mid + dx, mid) };
                fill_rect(hdc, l, by + 18, r.max(l + 2), by + 24, *col);
            } else {
                let w = (*val * (bw - 2) as f32) as i32;
                if w > 0 {
                    fill_rect(hdc, bx + 1, by + 18, bx + 1 + w, by + 24, *col);
                }
            }
        }

        draw_text(hdc, 12, WIN_H - 22, "F8 Close   Up/Dn Nav   L/R Adjust   Enter Select   Bksp Back", C_MUTED);

        SelectObject(hdc, old);
        let _ = DeleteObject(f_title.into());
        let _ = DeleteObject(f_bold.into());
        let _ = DeleteObject(f_reg.into());
        let _ = DeleteObject(f_sm.into());
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut rc = RECT::default();
            unsafe { let _ = GetClientRect(hwnd, &mut rc); }
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);
            unsafe {
                let mem_dc = CreateCompatibleDC(Some(hdc));
                let bmp = CreateCompatibleBitmap(hdc, w, h);
                let old_bmp = SelectObject(mem_dc, bmp.into());
                draw_menu(mem_dc);
                let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
                SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            handle_click(hwnd, x, y, false);
            unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            handle_click(hwnd, x, y, true);
            unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let row_id = DRAG_ROW.load(Relaxed);
            if row_id >= 0 {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let frac = ((x - 220) as f32 / (WIN_W - 234) as f32).clamp(0.0, 1.0);
                set_item_frac(row_id, frac);
                unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if DRAG_ROW.swap(-1, Relaxed) >= 0 {
                unsafe { let _ = ReleaseCapture(); }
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

pub fn run_menu_thread(stop: &'static AtomicBool) {
    let Ok(hinst) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };
    let cls_name = to_wide("WheelFFBMenuClass");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: HINSTANCE(hinst.0),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(cls_name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let title = to_wide("WheelFFB Settings");
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            48,
            48,
            WIN_W,
            WIN_H,
            None,
            None,
            Some(HINSTANCE(hinst.0)),
            None,
        )
    }) else {
        return;
    };

    let mut kb_hook: Option<HHOOK> = None;

    let mut prev_f8 = false;
    let mut prev_up = false;
    let mut prev_down = false;
    let mut prev_left = false;
    let mut prev_right = false;
    let mut prev_enter = false;
    let mut prev_back = false;
    let mut prev_del = false;
    let mut prev_esc = false;
    let mut prev_pgup = false;
    let mut prev_pgdn = false;
    let mut was_open = false;
    let mut prev_fg: Option<HWND> = None;
    let mut paint_tick: u32 = 0;

    while !stop.load(Relaxed) {
        let down = |vk: u16| -> bool { unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 } };
        let f8 = is_our_process_foreground() && down(VK_F8.0);
        if f8 && !prev_f8 {
            let now_open = !MENU_OPEN.load(Relaxed);
            MENU_OPEN.store(now_open, Relaxed);
        }
        prev_f8 = f8;

        let open = MENU_OPEN.load(Relaxed);
        if open != was_open {
            unsafe {
                if open {
                    for f in [&LL_UP, &LL_DN, &LL_LT, &LL_RT, &LL_ENT, &LL_BKS, &LL_DEL, &LL_PGU, &LL_PGD] {
                        f.store(false, Relaxed);
                    }
                    if kb_hook.is_none() {
                        kb_hook = SetWindowsHookExW(
                            WH_KEYBOARD_LL,
                            Some(ll_kb_proc),
                            Some(HINSTANCE(hinst.0)),
                            0,
                        )
                        .ok();
                    }
                    let fg = GetForegroundWindow();
                    if fg != hwnd && !fg.0.is_null() {
                        prev_fg = Some(fg);
                    }
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else {
                    if let Some(hh) = kb_hook.take() {
                        let _ = UnhookWindowsHookEx(hh);
                    }
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    cancel_learn();
                    if let Some(fg) = prev_fg.take() {
                        let _ = SetForegroundWindow(fg);
                    }
                }
            }
            was_open = open;
        }

        let has_ll = kb_hook.is_some();
        if open {
            let up = down(VK_UP.0);
            let dn = down(VK_DOWN.0);
            let lt = down(VK_LEFT.0);
            let rt = down(VK_RIGHT.0);
            let ent = down(VK_RETURN.0);
            let bks = down(VK_BACK.0);
            let del = down(VK_DELETE.0);
            let esc = down(VK_ESCAPE.0);
            let pgu = down(VK_PRIOR.0);
            let pgd = down(VK_NEXT.0);

            let (e_up, e_dn, e_lt, e_rt, e_ent, e_bks, e_del, e_pgu, e_pgd) = if has_ll {
                (
                    LL_UP.swap(false, Relaxed),
                    LL_DN.swap(false, Relaxed),
                    LL_LT.swap(false, Relaxed),
                    LL_RT.swap(false, Relaxed),
                    LL_ENT.swap(false, Relaxed),
                    LL_BKS.swap(false, Relaxed),
                    LL_DEL.swap(false, Relaxed),
                    LL_PGU.swap(false, Relaxed),
                    LL_PGD.swap(false, Relaxed),
                )
            } else {
                (
                    up && !prev_up,
                    dn && !prev_down,
                    lt && !prev_left,
                    rt && !prev_right,
                    ent && !prev_enter,
                    (bks && !prev_back) || (esc && !prev_esc),
                    del && !prev_del,
                    pgu && !prev_pgup,
                    pgd && !prev_pgdn,
                )
            };

            if e_pgu {
                let p = (PAGE_ID.load(Relaxed) - 1).rem_euclid(6);
                open_page(Page::from_i32(p));
            }
            if e_pgd {
                let p = (PAGE_ID.load(Relaxed) + 1).rem_euclid(6);
                open_page(Page::from_i32(p));
            }

            if e_up || e_dn || e_lt || e_rt || e_ent || e_bks || e_del {
                handle_keys(e_up, e_dn, e_lt, e_rt, e_ent, e_bks, e_del);
                unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            }

            prev_up = up;
            prev_down = dn;
            prev_left = lt;
            prev_right = rt;
            prev_enter = ent;
            prev_back = bks;
            prev_del = del;
            prev_esc = esc;
            prev_pgup = pgu;
            prev_pgdn = pgd;

            paint_tick = paint_tick.wrapping_add(1);
            if paint_tick % 3 == 0 {
                unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
            }
        }

        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        crate::config::flush_dirty_config();
        std::thread::sleep(Duration::from_millis(16));
    }
    if let Some(hh) = kb_hook.take() {
        unsafe { let _ = UnhookWindowsHookEx(hh); }
    }
}
