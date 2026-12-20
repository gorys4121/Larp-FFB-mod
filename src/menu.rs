//! GTA 5 / GTA 6 Trainer-style Win32 in-game settings overlay (`F8` to toggle).
//! Uses a topmost double-buffered Win32 GDI window so it never touches D3D12 / DLSS Frame Gen.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject,
    EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FillRect,
    HDC, InvalidateRect, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject, SetBkMode, SetTextColor,
    SetWindowRgn, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F8,
    VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetForegroundWindow, HHOOK, IDC_ARROW, KBDLLHOOKSTRUCT, LWA_ALPHA, LoadCursorW, MSG, PM_REMOVE,
    PeekMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowsHookExW, ShowWindow, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::PCWSTR;
use crate::gfx::{Canvas, lerp_rgb, rgb_to_cref};

use crate::camera;
use crate::config::{
    AxisBind, ButtonBind, CameraFollowMode, Config, TransmissionMode, get_config, save_config,
    update_config,
};
use crate::dinput::{DEV_NAMES, LEARN_MODE, LearnTarget};
use crate::gearbox::{SHOWN_GEAR, SHOWN_RPM, is_grinding, is_hooked, is_stalled};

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
pub static LIVE_SIGNAL_STATE: AtomicU32 = AtomicU32::new(0); // 0=off, 1=left, 2=right, 3=hazards
pub static LIVE_DRIFT_DEG_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_DRIFT_SCORE: AtomicU32 = AtomicU32::new(0);
pub static LIVE_DRIFT_COMBO: AtomicU32 = AtomicU32::new(1);
pub static LIVE_LAUNCH_S_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_QMILE_S_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_QMILE_TRAP_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_TC_ACTIVE: AtomicBool = AtomicBool::new(false);
pub static LIVE_ABS_ACTIVE: AtomicBool = AtomicBool::new(false);
pub static LIVE_VMAX_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_PEAK_G_BITS: AtomicU32 = AtomicU32::new(0);
pub static LIVE_CLIP_PCT_BITS: AtomicU32 = AtomicU32::new(0);
pub static FFB_TEST_REQ: AtomicU32 = AtomicU32::new(0); // 0=none, 1=left, 2=right, 3=sine
pub static RESCAN_DEVS_REQ: AtomicBool = AtomicBool::new(false);
pub static LIVE_LAUNCH_STATE: AtomicU32 = AtomicU32::new(0); // 0=idle, 1=armed, 2=running, 3=done, 4=qmile_done
pub static LIVE_VEH_CLASS: AtomicU32 = AtomicU32::new(0); // 0=none, 1=super, 2=sports, 3=sedan, 4=suv, 5=truck, 6=boat
pub static CALIB_REQ: AtomicI32 = AtomicI32::new(0); // 0=idle, 1=start wizard
pub static CALIB_STATUS: Mutex<String> = Mutex::new(String::new());
pub static DIAG_EXPORT_REQ: AtomicBool = AtomicBool::new(false);
pub static WHEEL_NAV_MASK: AtomicU32 = AtomicU32::new(0); // bits: 0=up,1=dn,2=lt,3=rt,4=ent,5=back
pub static SETUP_STATUS: Mutex<String> = Mutex::new(String::new());
pub static LIVE_INPUT_SUMMARY: Mutex<String> = Mutex::new(String::new());

pub fn push_wheel_nav(bit: u32) {
    WHEEL_NAV_MASK.fetch_or(1u32 << bit, Relaxed);
}

fn export_setup_code(cfg: &Config) -> String {
    let code = format!(
        "WFFB1:{:.0}:{:.0}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{:.2}:{}:{}:{}:{}:{}:{:.2}:{}",
        cfg.hw_angle,
        cfg.lock_angle,
        cfg.ffb_gain,
        cfg.sat_gain,
        cfg.damper,
        cfg.min_force,
        cfg.road_gain,
        cfg.vibe_gain,
        cfg.anti_deadzone,
        u8::from(cfg.ffb_soft_clip),
        u8::from(cfg.direct_steer),
        u8::from(cfg.auto_lock),
        u8::from(cfg.mass_weight),
        cfg.drift_mode,
        cfg.drift_assist,
        cfg.clutch_bite,
    );
    let path = crate::config::INI_DIR
        .get()
        .map(|d| d.join("WheelFFB_setup.txt"))
        .unwrap_or_else(|| std::path::PathBuf::from("WheelFFB_setup.txt"));
    let _ = std::fs::write(path, &code);
    code
}

fn import_setup_code() -> bool {
    let path = crate::config::INI_DIR
        .get()
        .map(|d| d.join("WheelFFB_setup.txt"))
        .unwrap_or_else(|| std::path::PathBuf::from("WheelFFB_setup.txt"));
    let Ok(raw) = std::fs::read_to_string(path) else { return false; };
    let line = raw.trim();
    let Some(rest) = line.strip_prefix("WFFB1:") else { return false; };
    let p: Vec<&str> = rest.split(':').collect();
    if p.len() < 16 {
        return false;
    }
    let pf = |i: usize| p[i].parse::<f32>().ok();
    update_config(|c| {
        if let Some(v) = pf(0) { c.hw_angle = v.clamp(180.0, 1440.0); }
        if let Some(v) = pf(1) { c.lock_angle = v.clamp(180.0, 1080.0); }
        if let Some(v) = pf(2) { c.ffb_gain = v.clamp(0.0, 2.0); }
        if let Some(v) = pf(3) { c.sat_gain = v.clamp(0.0, 2.0); }
        if let Some(v) = pf(4) { c.damper = v.clamp(0.0, 1.0); }
        if let Some(v) = pf(5) { c.min_force = v.clamp(0.0, 0.25); }
        if let Some(v) = pf(6) { c.road_gain = v.clamp(0.0, 2.0); }
        if let Some(v) = pf(7) { c.vibe_gain = v.clamp(0.0, 2.0); }
        if let Some(v) = pf(8) { c.anti_deadzone = v.clamp(0.0, 0.40); }
        c.ffb_soft_clip = p[9] == "1";
        c.direct_steer = p[10] == "1";
        c.auto_lock = p[11] == "1";
        c.mass_weight = p[12] == "1";
        if let Ok(dm) = p[13].parse::<u8>() { c.drift_mode = dm.min(3); }
        if let Some(v) = pf(14) { c.drift_assist = v.clamp(0.0, 1.0); }
        if let Some(v) = pf(15) { c.clutch_bite = v.clamp(0.40, 0.92); }
    });
    save_config(&get_config());
    true
}
pub static CUR_MODEL_HASH: AtomicU64 = AtomicU64::new(0);
pub const FFB_HIST_LEN: usize = 48;
pub static FFB_HIST: [AtomicU32; FFB_HIST_LEN] = [const { AtomicU32::new(0) }; FFB_HIST_LEN];
pub static FFB_HIST_IDX: AtomicU32 = AtomicU32::new(0);

pub fn push_ffb_sample(cf_norm: f32) {
    let i = (FFB_HIST_IDX.fetch_add(1, Relaxed) as usize) % FFB_HIST_LEN;
    FFB_HIST[i].store(cf_norm.clamp(-1.0, 1.0).to_bits(), Relaxed);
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

unsafe extern "system" fn ll_kb_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && MENU_OPEN.load(Relaxed) {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = kb.vkCode as u16;
        let is_down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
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
        if is_down {
            if vk == VK_UP.0 { LL_UP.store(true, Relaxed); }
            else if vk == VK_DOWN.0 { LL_DN.store(true, Relaxed); }
            else if vk == VK_LEFT.0 { LL_LT.store(true, Relaxed); }
            else if vk == VK_RIGHT.0 { LL_RT.store(true, Relaxed); }
            else if vk == VK_RETURN.0 { LL_ENT.store(true, Relaxed); }
            else if vk == VK_BACK.0 || vk == VK_ESCAPE.0 { LL_BKS.store(true, Relaxed); }
            else if vk == VK_DELETE.0 { LL_DEL.store(true, Relaxed); }
            else if vk == VK_PRIOR.0 { LL_PGU.store(true, Relaxed); }
            else if vk == VK_NEXT.0 { LL_PGD.store(true, Relaxed); }
        }
        if block {
            return LRESULT(1);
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
    Camera = 3,
    Bindings = 4,
    Fun = 5,
    Hud = 6,
}

impl Page {
    fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::Ffb,
            2 => Self::Gearbox,
            3 => Self::Camera,
            4 => Self::Bindings,
            5 => Self::Fun,
            6 => Self::Hud,
            _ => Self::Main,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Main => "MAIN MENU",
            Self::Ffb => "MAIN > FFB & STEERING",
            Self::Gearbox => "MAIN > GEARBOX & CLUTCH",
            Self::Camera => "MAIN > CAMERA",
            Self::Hud => "MAIN > HUD & SPEEDOMETER",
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
        Some(btn) if btn.btn >= crate::dinput::POV_BTN_BASE => {
            let dir = match btn.btn - crate::dinput::POV_BTN_BASE {
                0 => "D-Up",
                1 => "D-Right",
                2 => "D-Down",
                _ => "D-Left",
            };
            format!("D{} {dir}", btn.dev)
        }
        Some(btn) => format!("D{} B{}", btn.dev, btn.btn + 1),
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
        20 => LearnTarget::SignalLeft,
        21 => LearnTarget::SignalRight,
        22 => LearnTarget::Hazards,
        23 => LearnTarget::CruiseUp,
        24 => LearnTarget::CruiseDown,
        25 => LearnTarget::LineLock,
        26 => LearnTarget::FlashLights,
        27 => LearnTarget::LookLeft,
        28 => LearnTarget::LookRight,
        29 => LearnTarget::LookBack,
        30 => LearnTarget::ZoneSetA,
        31 => LearnTarget::ZoneSetB,
        32 => LearnTarget::AutoReverse,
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
    let p = idx.rem_euclid(8);
    PRESET_IDX.store(p, Relaxed);
    match p {
        0 => update_config(|c| { // Logitech DFGT / G25 / G29
            c.ffb_gain = 1.05; c.sat_gain = 1.10; c.road_gain = 0.25; c.vibe_gain = 0.20;
            c.damper = 0.24; c.min_force = 0.08; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        1 => update_config(|c| { // Logitech G923
            c.ffb_gain = 1.00; c.sat_gain = 1.05; c.road_gain = 0.30; c.vibe_gain = 0.30;
            c.damper = 0.20; c.min_force = 0.06; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        2 => update_config(|c| { // Thrustmaster T300 / T248
            c.ffb_gain = 0.95; c.sat_gain = 1.00; c.road_gain = 0.35; c.vibe_gain = 0.25;
            c.damper = 0.18; c.min_force = 0.04; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        3 => update_config(|c| { // Moza R3 / R5
            c.ffb_gain = 0.85; c.sat_gain = 0.95; c.road_gain = 0.40; c.vibe_gain = 0.25;
            c.damper = 0.15; c.min_force = 0.0; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        4 => update_config(|c| { // Moza R9 / R12
            c.ffb_gain = 0.65; c.sat_gain = 0.88; c.road_gain = 0.35; c.vibe_gain = 0.20;
            c.damper = 0.22; c.min_force = 0.0; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        5 => update_config(|c| { // Fanatec CSL DD
            c.ffb_gain = 0.72; c.sat_gain = 0.92; c.road_gain = 0.38; c.vibe_gain = 0.22;
            c.damper = 0.18; c.min_force = 0.0; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        6 => update_config(|c| { // Simucube / DD 15Nm+
            c.ffb_gain = 0.50; c.sat_gain = 0.85; c.road_gain = 0.30; c.vibe_gain = 0.18;
            c.damper = 0.26; c.min_force = 0.0; c.drift_mode = 0; c.drift_assist = 0.0;
        }),
        _ => update_config(|c| { // Drift Spec
            c.ffb_gain = 0.95; c.sat_gain = 1.25; c.road_gain = 0.15; c.vibe_gain = 0.20;
            c.damper = 0.12; c.min_force = 0.02; c.drift_mode = 2; c.drift_assist = 0.65;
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
        20 => c.bind_signal_left = None,
        21 => c.bind_signal_right = None,
        22 => c.bind_hazards = None,
        23 => c.bind_cruise_up = None,
        24 => c.bind_cruise_down = None,
        25 => c.bind_line_lock = None,
        26 => c.bind_flash_lights = None,
        27 => c.bind_look_left = None,
        28 => c.bind_look_right = None,
        29 => c.bind_look_back = None,
        30 => c.bind_zone_a = None,
        31 => c.bind_zone_b = None,
        32 => c.bind_auto_reverse = None,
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
                label: "Camera",
                desc: "Drift apex / chase follow camera, first-person seat position and per-car FOV.",
                kind: RowKind::Submenu(Page::Camera),
            },
            MenuItem {
                id: 8,
                label: "HUD & Speedometer",
                desc: "Customize speedometer, tachometer ring, shift strip, pedals, tire grip and G-meter.",
                kind: RowKind::Submenu(Page::Hud),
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
                id: 9,
                label: "Language",
                desc: "Menu & HUD language (Auto, English, Français, Español, Deutsch, Polski, Português, PT-BR).",
                kind: RowKind::Value {
                    text: crate::i18n::Language::from_i32(cfg.language).label().to_string(),
                    frac: (cfg.language.clamp(0, 7) as f32) / 7.0,
                },
            },
            MenuItem {
                id: 5,
                label: "Save Config (WheelFFB.ini)",
                desc: "Write all current settings and wheel bindings to WheelFFB.ini.",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 51,
                label: "Export Diagnostics Report",
                desc: "Write WheelFFB_diag.txt with devices, hooks, bindings & recent log for bug reports.",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 53,
                label: "Export Setup Code",
                desc: "Write a 1-line shareable WFFB1 setup code to WheelFFB_setup.txt.",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 54,
                label: "Import Setup Code",
                desc: "Load a WFFB1 setup code from WheelFFB_setup.txt (keeps your hardware bindings).",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 55,
                label: "Check for Updates",
                desc: "Opt-in GitHub release check (only connects when you press Enter).",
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
            let preset_name = match PRESET_IDX.load(Relaxed).rem_euclid(8) {
                0 => "Logitech DFGT/G29",
                1 => "Logitech G923",
                2 => "Thrustmaster T300",
                3 => "Moza R3 / R5",
                4 => "Moza R9 / R12",
                5 => "Fanatec CSL DD",
                6 => "Simucube / DD15+",
                _ => "Drift Spec",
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
                MenuItem {
                    id: 24,
                    label: "FFB Safety Guard & Fade",
                    desc: "Smooth 1s fade-in on entry/unpause plus runaway-torque cutout for DD/high-torque wheels.",
                    kind: RowKind::Toggle(cfg.ffb_safety),
                },
                MenuItem {
                    id: 25,
                    label: "Direct 1:1 Steering Hook",
                    desc: "Bypass pad curve, speed reduction, and smoothing for true 1:1 wheel response.",
                    kind: RowKind::Toggle(cfg.direct_steer),
                },
                MenuItem {
                    id: 26,
                    label: "Auto Per-Car Steer Lock",
                    desc: "Read each vehicle's real steering lock angle automatically when entering it.",
                    kind: RowKind::Toggle(cfg.auto_lock),
                },
                MenuItem {
                    id: 27,
                    label: "Vehicle Mass FFB Weight",
                    desc: "Scale steering weight from each vehicle's physics mass (light coupe vs heavy truck).",
                    kind: RowKind::Toggle(cfg.mass_weight),
                },
                MenuItem {
                    id: 83,
                    label: "Auto Vehicle Class FFB",
                    desc: "Auto-blend FFB feel for Supercar, Sports, Sedan, SUV, Truck, or Boat.",
                    kind: RowKind::Toggle(cfg.auto_class_ffb),
                },
                MenuItem {
                    id: 28,
                    label: "FFB Gain (This Car)",
                    desc: "Per-vehicle FFB multiplier saved automatically (0.4x - 1.6x; Del to reset to 1.0x).",
                    kind: RowKind::Value {
                        text: {
                            let mh = CUR_MODEL_HASH.load(Relaxed);
                            if mh == 0 {
                                "Not in Car".to_string()
                            } else {
                                format!("{:.0}%", cfg.veh_ffb.get(&mh).copied().unwrap_or(1.0) * 100.0)
                            }
                        },
                        frac: {
                            let mh = CUR_MODEL_HASH.load(Relaxed);
                            let g = if mh == 0 { 1.0 } else { cfg.veh_ffb.get(&mh).copied().unwrap_or(1.0) };
                            ((g - 0.40) / 1.20).clamp(0.0, 1.0)
                        },
                    },
                },
                MenuItem {
                    id: 29,
                    label: "Engine Braking",
                    desc: "Off-throttle resistance when in gear (0% = coast freely, 100% = full game braking).",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.engine_brake * 100.0),
                        frac: cfg.engine_brake.clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 57,
                    label: "FFB Smoothing",
                    desc: "Temporal low-pass filter on final FFB output (0% = raw instant, higher = smoother).",
                    kind: RowKind::Value {
                        text: format!("{:.0}%", cfg.ffb_smoothing * 100.0),
                        frac: (cfg.ffb_smoothing / 0.95).clamp(0.0, 1.0),
                    },
                },
                MenuItem {
                    id: 97,
                    label: "Save Preset (This Car)",
                    desc: "Save Transmission, Drift Mode, Auto-Blip, Lock & Launch RPM for this car model.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 98,
                    label: "Clear Preset (This Car)",
                    desc: "Remove saved per-car driving preset for the current vehicle model.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 93,
                    label: "Test FFB: Left Kick",
                    desc: "Send a safe 450ms left torque pulse to verify polarity & strength.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 94,
                    label: "Test FFB: Right Kick",
                    desc: "Send a safe 450ms right torque pulse to verify polarity & strength.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 95,
                    label: "Test FFB: Sine Sweep",
                    desc: "Play a smooth 2.2s oscillation sweep to check damping & deadzone.",
                    kind: RowKind::Action,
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
                label: "Shift-Point Wheel Pulse",
                desc: "Subtle wheel pulse when hitting shift RPM (88%+) so you can shift by feel.",
                kind: RowKind::Toggle(cfg.shift_pulse),
            },
            MenuItem {
                id: 39,
                label: "Redline Shift Beep",
                desc: "Subtle GT3 cockpit shift chime when hitting 88%+ RPM in forward gear.",
                kind: RowKind::Toggle(cfg.shift_beep),
            },
            MenuItem {
                id: 37,
                label: "Freewheel Coasting",
                desc: "Roll freely in Neutral or with clutch pressed instead of the game auto-braking.",
                kind: RowKind::Toggle(cfg.freewheel),
            },
            MenuItem {
                id: 38,
                label: "Hill-Hold Assist",
                desc: "Briefly holds brake when stopped on a slope so manual launches don't roll backward.",
                kind: RowKind::Toggle(cfg.hill_hold),
            },
            MenuItem {
                id: 58,
                label: "Manual Ignition Only",
                desc: "Require Starter/Ignition button to crank or restart instead of auto-cranking with clutch.",
                kind: RowKind::Toggle(cfg.manual_ignition_only),
            },
            MenuItem {
                id: 59,
                label: "Keep Engine On Exit",
                desc: "Preserve manual engine off state when stepping out and getting back into a vehicle.",
                kind: RowKind::Toggle(cfg.keep_engine_on_exit),
            },
            MenuItem {
                id: 92,
                label: "Handbrake Curve",
                desc: "Response curve for analog handbrakes (0.5 = snappy, 2.0 = gentle drift feathering).",
                kind: RowKind::Value {
                    text: format!("{:.2}x", cfg.handbrake_curve),
                    frac: ((cfg.handbrake_curve - 0.50) / 1.50).clamp(0.0, 1.0),
                },
            },
        ],
        Page::Camera => vec![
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
                desc: "How strongly Drift Apex mode looks toward the corner/drift direction.",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.cam_apex * 100.0),
                    frac: (cfg.cam_apex / 1.5).clamp(0.0, 1.0),
                },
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
                id: 79,
                label: "Cabin Wheel Sync",
                desc: "Turn the in-game interior steering wheel 1:1 with your physical wheel angle.",
                kind: RowKind::Toggle(cfg.cabin_wheel_anim),
            },
            MenuItem {
                id: 89,
                label: "Auto Reverse Camera",
                desc: "Automatically glance rearward when rolling backward in Reverse gear.",
                kind: RowKind::Toggle(cfg.auto_reverse_cam),
            },
        ],
        Page::Hud => vec![
            MenuItem {
                id: 43,
                label: "RPM & Speed HUD",
                desc: "Show bottom-right digital speedometer, gear and telemetry HUD.",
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
                id: 71,
                label: "HUD Tachometer Ring",
                desc: "Show the circular radial RPM gauge around the gear indicator.",
                kind: RowKind::Toggle(cfg.hud_tach),
            },
            MenuItem {
                id: 72,
                label: "HUD Steering Angle Bar",
                desc: "Show live wheel rotation degrees and center-zero bar at top of HUD.",
                kind: RowKind::Toggle(cfg.hud_steer_bar),
            },
            MenuItem {
                id: 73,
                label: "HUD RPM Shift Strip",
                desc: "Show the segmented RPM shift light bar along the bottom of the HUD.",
                kind: RowKind::Toggle(cfg.hud_shift_strip),
            },
            MenuItem {
                id: 45,
                label: "HUD Telemetry Panel",
                desc: "Master toggle for the right-side telemetry panel (Pedals, Tire Grip & G-Meter).",
                kind: RowKind::Toggle(cfg.hud_telemetry),
            },
            MenuItem {
                id: 74,
                label: "HUD Pedal & FFB Bars",
                desc: "Show live Clutch / Brake / Throttle / FFB clipping bars in the telemetry panel.",
                kind: RowKind::Toggle(cfg.hud_pedals),
            },
            MenuItem {
                id: 75,
                label: "HUD 4-Corner Tire Grip",
                desc: "Show FL/FR/RL/RR tire grip status diagram in the telemetry panel.",
                kind: RowKind::Toggle(cfg.hud_tires),
            },
            MenuItem {
                id: 76,
                label: "HUD G-Force Meter",
                desc: "Show live G readout and circular G-Map meter in the telemetry panel.",
                kind: RowKind::Toggle(cfg.hud_g_meter),
            },
            MenuItem {
                id: 80,
                label: "HUD FFB Trace Graph",
                desc: "Show rolling live FFB torque & clipping sparkline inside the telemetry panel.",
                kind: RowKind::Toggle(cfg.hud_ffb_graph),
            },
            MenuItem {
                id: 81,
                label: "HUD Theme",
                desc: "Switch between Obsidian Carbon, Vice Neon, GT3 Pro, or Compact Pill mode.",
                kind: RowKind::Value {
                    text: match cfg.hud_theme {
                        1 => "Vice Neon",
                        2 => "GT3 Pro",
                        3 => "Compact Pill",
                        _ => "Obsidian",
                    }
                    .to_string(),
                    frac: (cfg.hud_theme.min(3) as f32) / 3.0,
                },
            },
            MenuItem {
                id: 82,
                label: "HUD Drift & 0-100 Timer",
                desc: "Show live drift angle in degrees and auto-armed 0-100 km/h (0-60 mph) timer.",
                kind: RowKind::Toggle(cfg.hud_perf),
            },
            MenuItem {
                id: 84,
                label: "CSV Telemetry Logger",
                desc: "Record 25 Hz driving data to WheelFFB_telemetry.csv for tuning & replay charts.",
                kind: RowKind::Toggle(cfg.csv_log),
            },
            MenuItem {
                id: 142,
                label: "SimHub UDP Telemetry",
                desc: "Stream Forza Data Out (324-byte UDP) to SimHub / bass shakers / dash apps on localhost.",
                kind: RowKind::Toggle(cfg.simhub_enabled),
            },
            MenuItem {
                id: 143,
                label: "SimHub UDP Port",
                desc: "UDP port for SimHub Data Out telemetry (default 9999; step 100 or 1 via click).",
                kind: RowKind::Value {
                    text: format!("{}", cfg.simhub_port),
                    frac: ((cfg.simhub_port.saturating_sub(1024) as f32) / (65535.0 - 1024.0)).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 77,
                label: "HUD Position",
                desc: "Move the speedometer cluster around the screen.",
                kind: RowKind::Value {
                    text: match cfg.hud_pos {
                        1 => "Bottom-Left",
                        2 => "Top-Right",
                        3 => "Top-Left",
                        4 => "Bottom-Center",
                        5 => "Top-Center",
                        _ => "Bottom-Right",
                    }
                    .to_string(),
                    frac: (cfg.hud_pos.min(5) as f32) / 5.0,
                },
            },
            MenuItem {
                id: 78,
                label: "HUD Opacity",
                desc: "Adjust HUD background translucency (40% - 100%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.hud_alpha * 100.0),
                    frac: ((cfg.hud_alpha - 0.40) / 0.60).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 85,
                label: "HUD Scale",
                desc: "Resize the HUD (75% - 150%). Tip: drag the HUD with your mouse while F8 is open!",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.hud_scale * 100.0),
                    frac: ((cfg.hud_scale - 0.75) / 0.75).clamp(0.0, 1.0),
                },
            },
            MenuItem {
                id: 86,
                label: "HUD Session Stats Card",
                desc: "Show Vmax, Peak G, best 0-100, best Drift, FFB Clip %, odometer & active Zone.",
                kind: RowKind::Toggle(cfg.hud_stats),
            },
            MenuItem {
                id: 87,
                label: "Cabin Sound FX",
                desc: "Realistic turn-signal relay clicks, shift chime, synchro grind & solenoid cues.",
                kind: RowKind::Toggle(cfg.sfx_enabled),
            },
            MenuItem {
                id: 88,
                label: "Sound FX Volume",
                desc: "Master volume for synthesized cabin sound effects (0% - 150%).",
                kind: RowKind::Value {
                    text: format!("{:.0}%", cfg.sfx_volume * 100.0),
                    frac: (cfg.sfx_volume / 1.50).clamp(0.0, 1.0),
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
                    id: 52,
                    label: "Calibrate Pedals (Wizard)",
                    desc: "Release pedals -> floor Gas, Brake & Clutch -> auto-saves range, polarity & deadzone.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 96,
                    label: "Rescan USB Devices",
                    desc: "Re-detect wheels, pedals, shifters & handbrakes plugged in while playing.",
                    kind: RowKind::Action,
                },
                MenuItem {
                    id: 56,
                    label: "Clear All Bindings",
                    desc: "Reset every axis, pedal, shifter, and button binding back to Unbound.",
                    kind: RowKind::Action,
                },
            ];
            let defs: [(i32, &'static str, &'static str, String); 33] = [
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
                (15, "Starter / Ignition", "Optional starter button to crank engine after stall (Del = auto-crank).", fmt_btn_bind(cfg.bind_starter)),
                (16, "Horn", "Hold button to sound horn (E).", fmt_btn_bind(cfg.bind_horn)),
                (17, "Headlights", "Press button to toggle headlights (H).", fmt_btn_bind(cfg.bind_lights)),
                (18, "Cruise Control", "Press button to toggle Cruise Control at current speed.", fmt_btn_bind(cfg.bind_cruise)),
                (19, "Center View", "Press button to recenter camera straight ahead.", fmt_btn_bind(cfg.bind_center_view)),
                (20, "Left Turn Signal", "Press button to toggle left blinker (D-pad Left + HUD arrow).", fmt_btn_bind(cfg.bind_signal_left)),
                (21, "Right Turn Signal", "Press button to toggle right blinker (D-pad Right + HUD arrow).", fmt_btn_bind(cfg.bind_signal_right)),
                (22, "Hazard Lights", "Press button to toggle hazard lights (both HUD arrows).", fmt_btn_bind(cfg.bind_hazards)),
                (23, "Cruise Speed +5", "Increase active Cruise Control target speed by 5 km/h (3 mph).", fmt_btn_bind(cfg.bind_cruise_up)),
                (24, "Cruise Speed -5", "Decrease active Cruise Control target speed by 5 km/h (3 mph).", fmt_btn_bind(cfg.bind_cruise_down)),
                (25, "Burnout / Line Lock", "Hold button while stopped to hold front brake and spin rear tires.", fmt_btn_bind(cfg.bind_line_lock)),
                (26, "Flash High-Beams", "Tap/hold for a crisp double high-beam flash-to-pass burst.", fmt_btn_bind(cfg.bind_flash_lights)),
                (27, "Glance Left (FP)", "Hold to glance left in cockpit or chase camera.", fmt_btn_bind(cfg.bind_look_left)),
                (28, "Glance Right (FP)", "Hold to glance right in cockpit or chase camera.", fmt_btn_bind(cfg.bind_look_right)),
                (29, "Look Back / Rear", "Hold to look rearward straight behind the car.", fmt_btn_bind(cfg.bind_look_back)),
                (30, "Zone Gate A (Start)", "Drop custom Drift/Sprint Zone start gate at your position.", fmt_btn_bind(cfg.bind_zone_a)),
                (31, "Zone Gate B (Finish)", "Drop custom Drift/Sprint Zone finish gate at your position.", fmt_btn_bind(cfg.bind_zone_b)),
                (32, "Auto Reverse Toggle", "Toggle between Automatic and Sequential reverse/forward assist.", fmt_btn_bind(cfg.bind_auto_reverse)),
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
                id: 68,
                label: "Drift Mode",
                desc: "Assetto-style counter-steer stabilizer, quick ratio & auto clutch-kick (no tire hacks).",
                kind: RowKind::Value {
                    text: match cfg.drift_mode {
                        1 => "Street",
                        2 => "Pro",
                        3 => "Angle King",
                        _ => "OFF",
                    }
                    .to_string(),
                    frac: (cfg.drift_mode.min(3) as f32) / 3.0,
                },
            },
            MenuItem {
                id: 69,
                label: "Pop & Bang Wheel Kick",
                desc: "Subtle exhaust double-pop kick on high-RPM throttle lift-off & launch control.",
                kind: RowKind::Toggle(cfg.pop_bang),
            },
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
            MenuItem {
                id: 90,
                label: "Traction Control (TC)",
                desc: "Sim-style wheel-slip throttle cut (OFF = raw, 1 = Sport, 5 = Rain/Grip).",
                kind: RowKind::Value {
                    text: if cfg.tc_level == 0 {
                        "OFF".to_string()
                    } else {
                        format!("TC {}", cfg.tc_level)
                    },
                    frac: (cfg.tc_level.min(5) as f32) / 5.0,
                },
            },
            MenuItem {
                id: 91,
                label: "ABS Anti-Lock Brakes",
                desc: "Modulates hard braking on front wheel lockup to preserve steering control.",
                kind: RowKind::Toggle(cfg.abs_enabled),
            },
            MenuItem {
                id: 99,
                label: "Set Zone Gate A (Start)",
                desc: "Drop custom point-to-point Drift/Sprint start gate at your current location.",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 140,
                label: "Set Zone Gate B (Finish)",
                desc: "Drop custom point-to-point Drift/Sprint finish gate at your current location.",
                kind: RowKind::Action,
            },
            MenuItem {
                id: 141,
                label: "Clear Custom Zone",
                desc: "Remove active custom Drift/Sprint gates.",
                kind: RowKind::Action,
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
        8 => {
            if enter {
                open_page(Page::Hud);
            }
        }
        7 => {
            if enter {
                open_page(Page::Fun);
            }
        }
        9 => {
            if enter || lr != 0 {
                let d = if lr < 0 { -1 } else { 1 };
                update_config(|c| c.language = (c.language + d).rem_euclid(8));
                save_config(&get_config());
            }
        }
        51 => {
            if enter {
                DIAG_EXPORT_REQ.store(true, Relaxed);
                SAVED_FLASH.store(24, Relaxed);
            }
        }
        53 => {
            if enter {
                let code = export_setup_code(&get_config());
                if let Ok(mut g) = SETUP_STATUS.lock() {
                    *g = format!("Saved setup: {code}");
                }
                SAVED_FLASH.store(24, Relaxed);
            }
        }
        54 => {
            if enter {
                let ok = import_setup_code();
                if let Ok(mut g) = SETUP_STATUS.lock() {
                    *g = if ok { "Setup code imported!".to_owned() } else { "No valid WFFB1 code found.".to_owned() };
                }
                if ok {
                    SAVED_FLASH.store(24, Relaxed);
                }
            }
        }
        55 => {
            if enter {
                crate::updater::check_async();
            }
        }
        68 => if enter || lr != 0 {
            let d = if lr < 0 { 3u8 } else { 1u8 };
            update_config(|c| c.drift_mode = (c.drift_mode + d) % 4);
        }
        69 => if enter || lr != 0 { update_config(|c| c.pop_bang = !c.pop_bang); }
        39 => if enter || lr != 0 { update_config(|c| c.shift_beep = !c.shift_beep); }
        84 => if enter || lr != 0 { update_config(|c| c.csv_log = !c.csv_log); }
        52 => {
            if enter {
                CALIB_REQ.store(1, Relaxed);
            }
        }
        81 => if enter || lr != 0 {
            let d = if lr < 0 { 3u8 } else { 1u8 };
            update_config(|c| c.hud_theme = (c.hud_theme + d) % 4);
        }
        82 => if enter || lr != 0 { update_config(|c| c.hud_perf = !c.hud_perf); }
        83 => if enter || lr != 0 { update_config(|c| c.auto_class_ffb = !c.auto_class_ffb); }
        38 => if enter || lr != 0 { update_config(|c| c.hill_hold = !c.hill_hold); }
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
                def.bind_signal_left = cur.bind_signal_left;
                def.bind_signal_right = cur.bind_signal_right;
                def.bind_hazards = cur.bind_hazards;
                def.bind_cruise_up = cur.bind_cruise_up;
                def.bind_cruise_down = cur.bind_cruise_down;
                def.bind_line_lock = cur.bind_line_lock;
                def.bind_flash_lights = cur.bind_flash_lights;
                def.bind_look_left = cur.bind_look_left;
                def.bind_look_right = cur.bind_look_right;
                def.bind_look_back = cur.bind_look_back;
                def.bind_zone_a = cur.bind_zone_a;
                def.bind_zone_b = cur.bind_zone_b;
                def.bind_auto_reverse = cur.bind_auto_reverse;
                def.bind_gears = cur.bind_gears;
                def.veh_cams = cur.veh_cams;
                def.veh_ffb = cur.veh_ffb;
                def.veh_drive = cur.veh_drive;
                def.odometer_km = cur.odometer_km;
                def.best_drift_score = cur.best_drift_score;
                def.best_0_100 = cur.best_0_100;
                def.best_qmile_s = cur.best_qmile_s;
                def.best_qmile_trap = cur.best_qmile_trap;
                def.best_zone_s = cur.best_zone_s;
                def.best_zone_drift = cur.best_zone_drift;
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
        24 => if enter || lr != 0 { update_config(|c| c.ffb_safety = !c.ffb_safety); }
        25 => if enter || lr != 0 { update_config(|c| c.direct_steer = !c.direct_steer); }
        26 => if enter || lr != 0 { update_config(|c| c.auto_lock = !c.auto_lock); }
        27 => if enter || lr != 0 { update_config(|c| c.mass_weight = !c.mass_weight); }
        28 => {
            let mh = CUR_MODEL_HASH.load(Relaxed);
            if mh != 0 {
                if del {
                    update_config(|c| { c.veh_ffb.remove(&mh); });
                    save_config(&get_config());
                } else if lr != 0 {
                    update_config(|c| {
                        let cur = c.veh_ffb.get(&mh).copied().unwrap_or(1.0);
                        let next = (cur + lr as f32 * 0.05).clamp(0.40, 1.60);
                        if (next - 1.0).abs() < 0.01 {
                            c.veh_ffb.remove(&mh);
                        } else {
                            c.veh_ffb.insert(mh, next);
                        }
                    });
                    save_config(&get_config());
                }
            }
        }
        29 => if lr != 0 { update_config(|c| c.engine_brake = (c.engine_brake + lr as f32 * 0.05).clamp(0.0, 1.0)); }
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
        42 => if lr != 0 { update_config(|c| c.cam_apex = (c.cam_apex + lr as f32 * 0.05).clamp(0.0, 1.5)); }
        43 => if enter || lr != 0 { update_config(|c| c.hud_enabled = !c.hud_enabled); }
        44 => if enter || lr != 0 { update_config(|c| c.hud_mph = !c.hud_mph); }
        45 => if enter || lr != 0 { update_config(|c| c.hud_telemetry = !c.hud_telemetry); }
        71 => if enter || lr != 0 { update_config(|c| c.hud_tach = !c.hud_tach); }
        72 => if enter || lr != 0 { update_config(|c| c.hud_steer_bar = !c.hud_steer_bar); }
        73 => if enter || lr != 0 { update_config(|c| c.hud_shift_strip = !c.hud_shift_strip); }
        74 => if enter || lr != 0 { update_config(|c| c.hud_pedals = !c.hud_pedals); }
        75 => if enter || lr != 0 { update_config(|c| c.hud_tires = !c.hud_tires); }
        76 => if enter || lr != 0 { update_config(|c| c.hud_g_meter = !c.hud_g_meter); }
        80 => if enter || lr != 0 { update_config(|c| c.hud_ffb_graph = !c.hud_ffb_graph); }
        77 => if enter || lr != 0 {
            let d = if lr < 0 { 5u8 } else { 1u8 };
            update_config(|c| {
                c.hud_pos = (c.hud_pos + d) % 6;
                c.hud_custom_x = -1;
                c.hud_custom_y = -1;
            });
        }
        78 => if lr != 0 { update_config(|c| c.hud_alpha = (c.hud_alpha + lr as f32 * 0.05).clamp(0.40, 1.0)); }
        85 => if lr != 0 { update_config(|c| c.hud_scale = (c.hud_scale + lr as f32 * 0.05).clamp(0.75, 1.50)); }
        86 => if enter || lr != 0 { update_config(|c| c.hud_stats = !c.hud_stats); }
        87 => if enter || lr != 0 { update_config(|c| c.sfx_enabled = !c.sfx_enabled); }
        88 => if lr != 0 { update_config(|c| c.sfx_volume = (c.sfx_volume + lr as f32 * 0.05).clamp(0.0, 1.50)); }
        89 => if enter || lr != 0 { update_config(|c| c.auto_reverse_cam = !c.auto_reverse_cam); }
        90 => if enter || lr != 0 {
            let d = if lr < 0 { 5u8 } else { 1u8 };
            update_config(|c| c.tc_level = (c.tc_level + d) % 6);
        }
        91 => if enter || lr != 0 { update_config(|c| c.abs_enabled = !c.abs_enabled); }
        92 => if lr != 0 { update_config(|c| c.handbrake_curve = (c.handbrake_curve + lr as f32 * 0.05).clamp(0.50, 2.00)); }
        93 => if enter { FFB_TEST_REQ.store(1, Relaxed); }
        94 => if enter { FFB_TEST_REQ.store(2, Relaxed); }
        95 => if enter { FFB_TEST_REQ.store(3, Relaxed); }
        96 => if enter { RESCAN_DEVS_REQ.store(true, Relaxed); SAVED_FLASH.store(20, Relaxed); }
        97 => if enter {
            let mh = CUR_MODEL_HASH.load(Relaxed);
            if mh != 0 {
                let cur = get_config();
                update_config(|c| {
                    c.veh_drive.insert(
                        mh,
                        crate::config::VehDrivePreset {
                            transmission: cur.transmission,
                            drift_mode: cur.drift_mode,
                            auto_blip: cur.auto_blip,
                            lock_angle: cur.lock_angle,
                            launch_rpm: cur.launch_rpm,
                        },
                    );
                });
                save_config(&get_config());
                SAVED_FLASH.store(24, Relaxed);
            }
        }
        98 => if enter {
            let mh = CUR_MODEL_HASH.load(Relaxed);
            if mh != 0 {
                update_config(|c| { c.veh_drive.remove(&mh); });
                save_config(&get_config());
                SAVED_FLASH.store(20, Relaxed);
            }
        }
        99 => if enter { crate::zones::request_set_a(); SAVED_FLASH.store(20, Relaxed); }
        140 => if enter { crate::zones::request_set_b(); SAVED_FLASH.store(20, Relaxed); }
        141 => if enter { crate::zones::request_clear(); SAVED_FLASH.store(20, Relaxed); }
        36 => if enter || lr != 0 { update_config(|c| c.shift_pulse = !c.shift_pulse); }
        37 => if enter || lr != 0 { update_config(|c| c.freewheel = !c.freewheel); }
        79 => if enter || lr != 0 { update_config(|c| c.cabin_wheel_anim = !c.cabin_wheel_anim); }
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
        50 => {
            if enter {
                if WIZARD_STEP.load(Relaxed) >= 0 {
                    cancel_learn();
                } else {
                    start_shifter_wizard();
                }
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
        56 => if enter {
            update_config(|c| {
                for idx in 0..=32 {
                    clear_binding(c, idx);
                }
            });
            save_config(&get_config());
            SAVED_FLASH.store(24, Relaxed);
        }
        57 => if lr != 0 { update_config(|c| c.ffb_smoothing = (c.ffb_smoothing + lr as f32 * 0.05).clamp(0.0, 0.95)); }
        58 => if enter || lr != 0 { update_config(|c| c.manual_ignition_only = !c.manual_ignition_only); }
        59 => if enter || lr != 0 { update_config(|c| c.keep_engine_on_exit = !c.keep_engine_on_exit); }
        142 => if enter || lr != 0 { update_config(|c| c.simhub_enabled = !c.simhub_enabled); }
        143 => if lr != 0 {
            update_config(|c| {
                let next = (c.simhub_port as i32 + lr * 100).clamp(1024, 65535);
                c.simhub_port = next as u16;
            });
        }
        100..=132 => {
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
        78 => update_config(|c| c.hud_alpha = ((0.40 + t * 0.60) * 20.0).round() / 20.0),
        85 => update_config(|c| c.hud_scale = ((0.75 + t * 0.75) * 20.0).round() / 20.0),
        88 => update_config(|c| c.sfx_volume = (t * 1.50 * 20.0).round() / 20.0),
        92 => update_config(|c| c.handbrake_curve = ((0.50 + t * 1.50) * 20.0).round() / 20.0),
        11 => update_config(|c| c.ffb_gain = (t * 2.0 * 20.0).round() / 20.0),
        12 => update_config(|c| c.sat_gain = (t * 2.0 * 20.0).round() / 20.0),
        13 => update_config(|c| c.damper = (t * 50.0).round() / 50.0),
        14 => update_config(|c| c.min_force = (t * 0.25 * 100.0).round() / 100.0),
        15 => update_config(|c| c.road_gain = (t * 2.0 * 20.0).round() / 20.0),
        16 => update_config(|c| c.vibe_gain = (t * 2.0 * 20.0).round() / 20.0),
        17 => update_config(|c| c.hw_angle = ((180.0 + t * 1260.0) / 30.0).round() * 30.0),
        18 => update_config(|c| c.lock_angle = ((180.0 + t * 900.0) / 30.0).round() * 30.0),
        19 => update_config(|c| c.anti_deadzone = (t * 0.40 * 50.0).round() / 50.0),
        28 => {
            let mh = CUR_MODEL_HASH.load(Relaxed);
            if mh != 0 {
                let next = ((0.40 + t * 1.20) * 20.0).round() / 20.0;
                update_config(|c| {
                    if (next - 1.0).abs() < 0.01 {
                        c.veh_ffb.remove(&mh);
                    } else {
                        c.veh_ffb.insert(mh, next);
                    }
                });
                save_config(&get_config());
            }
        }
        29 => update_config(|c| c.engine_brake = (t * 20.0).round() / 20.0),
        57 => update_config(|c| c.ffb_smoothing = (t * 0.95 * 20.0).round() / 20.0),
        143 => update_config(|c| c.simhub_port = (1024.0 + t * (65535.0 - 1024.0)).round() as u16),
        32 => update_config(|c| c.clutch_realism = (t * 20.0).round() / 20.0),
        34 => update_config(|c| c.pedal_deadzone = (t * 0.15 * 100.0).round() / 100.0),
        35 => update_config(|c| c.clutch_bite = ((0.40 + t * 0.52) * 50.0).round() / 50.0),
        41 => update_config(|c| c.cam_follow = ((0.1 + t * 1.9) * 20.0).round() / 20.0),
        42 => update_config(|c| c.cam_apex = (t * 1.5 * 20.0).round() / 20.0),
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

fn draw_menu_canvas(cv: &mut Canvas) {
    // Palette in standard 0xRRGGBB hex (matches HUD cluster)
    const M_BG_TOP: u32 = 0x151820;
    const M_BG_BOT: u32 = 0x0B0D12;
    const M_HDR_TOP: u32 = 0x202633;
    const M_HDR_BOT: u32 = 0x131720;
    const M_CARD: u32 = 0x171B23;
    const M_ROW_A: u32 = 0x141820;
    const M_ROW_B: u32 = 0x181C26;
    const M_SEL_TOP: u32 = 0x2A3242;
    const M_SEL_BOT: u32 = 0x1F2532;
    const M_BORDER: u32 = 0x343B48;
    const M_BORDER_SOFT: u32 = 0x232833;
    const M_TRACK: u32 = 0x252B36;
    const M_TXT: u32 = 0xF2F5F9;
    const M_MUTED: u32 = 0x8B94A4;
    const M_DIM: u32 = 0x5E6676;
    const M_ACCENT: u32 = 0xFF9F1C;
    const M_GREEN: u32 = 0x2EE57D;
    const M_RED: u32 = 0xFF3B4E;
    const M_CYAN: u32 = 0x22E5FF;
    const M_BLUE: u32 = 0x38BDF8;
    const M_GOLD: u32 = 0xFACC15;

    let page = Page::from_i32(PAGE_ID.load(Relaxed));
    let cfg = get_config();
    let items = build_items(page, &cfg);
    let total = items.len() as i32;
    let sel = SEL_ROW.load(Relaxed).clamp(0, (total - 1).max(0));
    ensure_scroll(sel, total);
    let top = SCROLL_TOP.load(Relaxed);

    // Outer glass frame
    cv.clear(M_BG_BOT);
    cv.round_rect_grad_v(
        0.5,
        0.5,
        WIN_W as f32 - 0.5,
        WIN_H as f32 - 0.5,
        14.0,
        M_BG_TOP,
        M_BG_BOT,
        M_BORDER,
        1.2,
        0.05,
    );

    // 1. Sleek Motorsport Header Banner
    cv.round_rect_grad_v(
        2.0,
        2.0,
        WIN_W as f32 - 2.0,
        BANNER_H as f32,
        12.0,
        M_HDR_TOP,
        M_HDR_BOT,
        0,
        0.0,
        0.07,
    );
    cv.fill_grad_v(
        2,
        BANNER_H - 12,
        WIN_W - 2,
        BANNER_H,
        lerp_rgb(M_HDR_TOP, M_HDR_BOT, (BANNER_H - 14) as f32 / (BANNER_H - 2) as f32),
        M_HDR_BOT,
    );
    cv.glow_circle(54.0, 26.0, 72.0, M_ACCENT, 0.14);
    cv.fill_grad_h(10, 2, WIN_W - 10, 4, M_ACCENT, M_BLUE, 0.90);
    cv.fill_grad_h(12, BANNER_H - 1, WIN_W - 12, BANNER_H, M_ACCENT, M_BORDER_SOFT, 0.70);

    let gear = SHOWN_GEAR.load(Relaxed);
    let g_str = match gear {
        -2 => "--".to_string(),
        -1 => "N".to_string(),
        0 => "R".to_string(),
        g => format!("G{g}"),
    };
    let lang = crate::i18n::Language::from_i32(cfg.language);
    let (badge_txt, badge_rgb, badge_bg) = if is_stalled() {
        (crate::i18n::ui(lang, "STALLED"), M_RED, 0x35141A)
    } else if is_grinding() {
        (crate::i18n::ui(lang, "GRIND"), M_ACCENT, 0x2F2212)
    } else if is_hooked() {
        (crate::i18n::ui(lang, "ACTIVE"), M_GREEN, 0x122E1E)
    } else {
        (crate::i18n::ui(lang, "STANDBY"), M_MUTED, 0x222731)
    };
    cv.round_rect(WIN_W as f32 - 88.0, 14.0, WIN_W as f32 - 14.0, 35.0, 10.0, badge_bg, 1.0, badge_rgb, 1.0);
    cv.round_rect(WIN_W as f32 - 120.0, 41.0, WIN_W as f32 - 14.0, 61.0, 6.0, 0x101319, 0.95, M_BORDER_SOFT, 1.0);

    // 2. Breadcrumb + Counter Bar
    cv.fill_rect(2, BANNER_H, WIN_W - 2, LIST_Y, 0x0F1218, 1.0);
    cv.fill_rect(8, LIST_Y - 1, WIN_W - 8, LIST_Y, M_BORDER_SOFT, 1.0);
    let saved = SAVED_FLASH.load(Relaxed);
    if saved > 0 {
        cv.round_rect(WIN_W as f32 - 108.0, BANNER_H as f32 + 4.0, WIN_W as f32 - 58.0, LIST_Y as f32 - 4.0, 6.0, 0x122E1E, 1.0, M_GREEN, 1.0);
    }
    cv.round_rect(WIN_W as f32 - 52.0, BANNER_H as f32 + 4.0, WIN_W as f32 - 12.0, LIST_Y as f32 - 4.0, 6.0, M_TRACK, 1.0, M_BORDER_SOFT, 1.0);

    // 3. Modern Rounded Rows + SDF Toggle Switches + Gradient Sliders
    for slot in 0..VISIBLE_ROWS {
        let idx = top + slot;
        let ry = LIST_Y + slot * ROW_H;
        let base_bg = if slot % 2 == 0 { M_ROW_A } else { M_ROW_B };
        if idx >= total {
            cv.fill_rect(2, ry, WIN_W - 2, ry + ROW_H, base_bg, 1.0);
            continue;
        }
        let item = &items[idx as usize];
        let is_sel = idx == sel;
        if is_sel {
            cv.fill_rect(2, ry, WIN_W - 2, ry + ROW_H, base_bg, 1.0);
            cv.round_rect_grad_v(
                6.0,
                ry as f32 + 1.5,
                WIN_W as f32 - 6.0,
                (ry + ROW_H) as f32 - 1.5,
                7.0,
                M_SEL_TOP,
                M_SEL_BOT,
                M_ACCENT,
                1.0,
                0.08,
            );
            cv.round_rect(8.0, ry as f32 + 6.0, 11.5, (ry + ROW_H) as f32 - 6.0, 1.8, M_ACCENT, 1.0, 0, 0.0);
        } else {
            cv.fill_rect(2, ry, WIN_W - 2, ry + ROW_H, base_bg, 1.0);
            cv.fill_rect(12, ry + ROW_H - 1, WIN_W - 12, ry + ROW_H, M_BORDER_SOFT, 0.45);
        }

        match &item.kind {
            RowKind::Toggle(on) => {
                let sw_r = WIN_W as f32 - 14.0;
                let sw_l = sw_r - 36.0;
                let sw_t = ry as f32 + 7.5;
                let sw_b = sw_t + 16.0;
                let track = if *on { 0x163825 } else { 0x222731 };
                let rim = if *on { M_GREEN } else { M_BORDER };
                cv.round_rect(sw_l, sw_t, sw_r, sw_b, 8.0, track, 1.0, rim, 1.1);
                let kx = if *on { sw_r - 8.5 } else { sw_l + 8.5 };
                let ky = (sw_t + sw_b) * 0.5;
                if *on {
                    cv.glow_circle(kx, ky, 9.0, M_GREEN, 0.35);
                }
                cv.circle(kx, ky, 5.5, if *on { M_GREEN } else { M_MUTED }, 1.0, 0, 0.0);
            }
            RowKind::Value { frac, .. } => {
                let bw = 118.0f32;
                let bx = WIN_W as f32 - 14.0 - bw;
                let by = (ry + ROW_H) as f32 - 5.5;
                cv.round_rect(bx, by, bx + bw, by + 3.5, 1.8, M_TRACK, 1.0, 0, 0.0);
                let f = frac.clamp(0.0, 1.0);
                if f > 0.01 {
                    let fw = bw * f;
                    cv.fill_grad_h(
                        bx.round() as i32,
                        by.round() as i32,
                        (bx + fw).round() as i32,
                        (by + 3.5).round() as i32,
                        lerp_rgb(M_ACCENT, M_BLUE, 0.25),
                        M_ACCENT,
                        1.0,
                    );
                    if is_sel {
                        cv.circle(bx + fw, by + 1.75, 3.6, M_TXT, 1.0, M_ACCENT, 1.0);
                    }
                }
            }
            RowKind::Action => {
                cv.round_rect(WIN_W as f32 - 60.0, ry as f32 + 6.0, WIN_W as f32 - 14.0, ry as f32 + 25.0, 6.0, 0x122634, 1.0, M_CYAN, 1.0);
            }
            RowKind::Submenu(_) => {
                cv.round_rect(WIN_W as f32 - 38.0, ry as f32 + 7.0, WIN_W as f32 - 14.0, ry as f32 + 24.0, 6.0, 0x242A36, 1.0, if is_sel { M_ACCENT } else { M_BORDER_SOFT }, 1.0);
            }
            RowKind::Binding { learning, .. } => {
                if *learning {
                    cv.round_rect(WIN_W as f32 - 112.0, ry as f32 + 6.0, WIN_W as f32 - 14.0, ry as f32 + 25.0, 6.0, 0x2F2212, 1.0, M_ACCENT, 1.0);
                }
            }
        }
    }

    // 4. Description / Live Input Tester Box
    cv.fill_grad_h(8, DESC_Y, WIN_W - 8, DESC_Y + 2, M_ACCENT, M_BLUE, 0.85);
    cv.round_rect(8.0, DESC_Y as f32 + 6.0, WIN_W as f32 - 8.0, FOOT_Y as f32 - 4.0, 8.0, M_CARD, 0.96, M_BORDER_SOFT, 1.0);

    // 5. Telemetry Footer Bars
    cv.round_rect(2.0, FOOT_Y as f32, WIN_W as f32 - 2.0, WIN_H as f32 - 2.0, 12.0, 0x0E1117, 1.0, 0, 0.0);
    cv.fill_rect(2, FOOT_Y, WIN_W - 2, FOOT_Y + 14, 0x0E1117, 1.0);
    cv.fill_rect(10, FOOT_Y, WIN_W - 10, FOOT_Y + 1, M_BORDER_SOFT, 1.0);
    let steer = f32::from_bits(LIVE_STEER_BITS.load(Relaxed)).clamp(-1.0, 1.0);
    let gas = f32::from_bits(LIVE_GAS_BITS.load(Relaxed)).clamp(0.0, 1.0);
    let brk = f32::from_bits(LIVE_BRAKE_BITS.load(Relaxed)).clamp(0.0, 1.0);
    let clt = f32::from_bits(LIVE_CLUTCH_BITS.load(Relaxed)).clamp(0.0, 1.0);
    let bars: [(f32, u32, bool); 4] = [
        (steer, M_ACCENT, true),
        (gas, M_GREEN, false),
        (brk, M_RED, false),
        (clt, M_GOLD, false),
    ];
    for (i, (val, col, centered)) in bars.iter().enumerate() {
        let bx = (12 + i as i32 * 94) as f32;
        let by = (FOOT_Y + 46) as f32;
        let bw = 86.0f32;
        cv.round_rect(bx, by, bx + bw, by + 10.0, 4.0, M_TRACK, 1.0, M_BORDER_SOFT, 1.0);
        if *centered {
            let mid = bx + bw * 0.5;
            let dx = *val * (bw * 0.47);
            let (l, r) = if dx >= 0.0 { (mid, mid + dx) } else { (mid + dx, mid) };
            if r - l > 1.0 {
                cv.round_rect(l, by + 2.0, r, by + 8.0, 2.5, *col, 1.0, 0, 0.0);
            }
            cv.fill_rect(mid.round() as i32, by.round() as i32, mid.round() as i32 + 1, (by + 10.0).round() as i32, M_TXT, 0.6);
        } else {
            let fw = *val * (bw - 4.0);
            if fw > 1.5 {
                let dim = lerp_rgb(M_TRACK, *col, 0.55);
                cv.fill_grad_h(
                    (bx + 2.0).round() as i32,
                    (by + 2.0).round() as i32,
                    (bx + 2.0 + fw).round() as i32,
                    (by + 8.0).round() as i32,
                    dim,
                    *col,
                    1.0,
                );
            }
        }
    }

    // ---- Crisp ClearType Text Layer ----
    let hdc = cv.hdc();
    let f_title = unsafe {
        CreateFontW(
            30, 0, 0, 0, 800, 1, 0, 0,
            FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5), 0,
            PCWSTR(to_wide("Bahnschrift").as_ptr()),
        )
    };
    let f_bold = unsafe {
        CreateFontW(
            15, 0, 0, 0, 700, 0, 0, 0,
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
            13, 0, 0, 0, 600, 0, 0, 0,
            FONT_CHARSET(0), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0), FONT_QUALITY(5), 0,
            PCWSTR(to_wide("Segoe UI").as_ptr()),
        )
    };

    unsafe {
        let _ = SetBkMode(hdc, TRANSPARENT);
        let old = SelectObject(hdc, f_title.into());
        draw_text(hdc, 16, 12, "WHEELFFB", rgb_to_cref(M_TXT));
        SelectObject(hdc, f_sm.into());
        draw_text(hdc, 18, 47, crate::i18n::ui(lang, "SUBTITLE"), rgb_to_cref(M_ACCENT));

        draw_text_right(hdc, WIN_W - 24, 18, badge_txt, rgb_to_cref(badge_rgb), 7);
        let rpm = f32::from_bits(SHOWN_RPM.load(Relaxed));
        draw_text_right(hdc, WIN_W - 20, 44, &format!("{g_str}  |  {rpm:.0} RPM"), rgb_to_cref(M_TXT), 7);

        let p_title = crate::i18n::page_title(lang, page as i32);
        let crumb = if page == Page::Main {
            p_title.to_string()
        } else {
            format!("\u{2039}  {p_title}")
        };
        draw_text(hdc, 12, BANNER_H + 6, &crumb, rgb_to_cref(M_ACCENT));

        if saved > 0 {
            SAVED_FLASH.store(saved - 1, Relaxed);
            draw_text_right(hdc, WIN_W - 64, BANNER_H + 6, crate::i18n::ui(lang, "SAVED"), rgb_to_cref(M_GREEN), 7);
        }
        draw_text_right(hdc, WIN_W - 18, BANNER_H + 6, &format!("{}/{}", sel + 1, total), rgb_to_cref(M_TXT), 7);

        for slot in 0..VISIBLE_ROWS {
            let idx = top + slot;
            if idx >= total {
                continue;
            }
            let ry = LIST_Y + slot * ROW_H;
            let item = &items[idx as usize];
            let is_sel = idx == sel;
            SelectObject(hdc, if is_sel { f_bold.into() } else { f_reg.into() });
            draw_text(
                hdc,
                if is_sel { 18 } else { 14 },
                ry + 7,
                crate::i18n::item_label(lang, item.id, item.label),
                rgb_to_cref(if is_sel { M_TXT } else { 0xD2D8E2 }),
            );
            match &item.kind {
                RowKind::Submenu(_) => {
                    draw_text_right(hdc, WIN_W - 22, ry + 7, "\u{203A}", rgb_to_cref(if is_sel { M_ACCENT } else { M_MUTED }), 7);
                }
                RowKind::Toggle(_) => {}
                RowKind::Value { text, .. } => {
                    let val_s = format!("\u{2039}  {text}  \u{203A}");
                    draw_text_right(hdc, WIN_W - 16, ry + 5, &val_s, rgb_to_cref(if is_sel { M_TXT } else { M_MUTED }), 7);
                }
                RowKind::Action => {
                    let tag = if item.id == 50 && WIZARD_STEP.load(Relaxed) >= 0 { "..." } else { crate::i18n::ui(lang, "RUN") };
                    draw_text_right(hdc, WIN_W - 24, ry + 7, tag, rgb_to_cref(M_CYAN), 7);
                }
                RowKind::Binding { text, learning, .. } => {
                    let s = if *learning { crate::i18n::ui(lang, "PRESS_INPUT") } else { text.as_str() };
                    let col = if *learning { M_ACCENT } else if is_sel { M_TXT } else { M_MUTED };
                    draw_text_right(hdc, WIN_W - 20, ry + 7, s, rgb_to_cref(col), 7);
                }
            }
        }

        // Description box text
        SelectObject(hdc, f_sm.into());
        if page == Page::Bindings {
            let calib_txt = CALIB_STATUS.lock().map(|g| g.clone()).unwrap_or_default();
            let live_txt = LIVE_INPUT_SUMMARY
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            if !calib_txt.is_empty() {
                draw_text(hdc, 16, DESC_Y + 11, &calib_txt, rgb_to_cref(M_ACCENT));
            } else if let Some(cur) = items.get(sel as usize) {
                draw_text(hdc, 16, DESC_Y + 11, cur.desc, rgb_to_cref(M_TXT));
            }
            if !live_txt.is_empty() {
                draw_text(hdc, 16, DESC_Y + 29, &format!("{}: {live_txt}", crate::i18n::ui(lang, "LIVE")), rgb_to_cref(M_CYAN));
            }
        } else if let Some(cur) = items.get(sel as usize) {
            let status_override = if page == Page::Main && cur.id == 55 {
                crate::updater::STATUS.lock().ok().filter(|s| !s.is_empty()).map(|s| s.clone())
            } else if page == Page::Main && (cur.id == 53 || cur.id == 54) {
                SETUP_STATUS.lock().ok().filter(|s| !s.is_empty()).map(|s| s.clone())
            } else {
                None
            };
            let desc_str = status_override
                .as_deref()
                .unwrap_or_else(|| crate::i18n::item_desc(lang, cur.id, cur.desc));
            let words: Vec<&str> = desc_str.split_whitespace().collect();
            let mut l1 = String::new();
            let mut l2 = String::new();
            for w in words {
                if l1.len() + w.len() + 1 <= 52 && l2.is_empty() {
                    if !l1.is_empty() { l1.push(' '); }
                    l1.push_str(w);
                } else {
                    if !l2.is_empty() { l2.push(' '); }
                    l2.push_str(w);
                }
            }
            draw_text(hdc, 16, DESC_Y + 11, &l1, rgb_to_cref(M_TXT));
            if !l2.is_empty() {
                draw_text(hdc, 16, DESC_Y + 29, &l2, rgb_to_cref(M_MUTED));
            }
        }

        // Telemetry footer text
        let spd = f32::from_bits(LIVE_SPEED_BITS.load(Relaxed)) * if cfg.hud_mph { 2.23694 } else { 3.6 };
        let unit = if cfg.hud_mph { "MPH" } else { "KM/H" };
        let dev0 = DEV_NAMES.lock().ok().and_then(|g| g.first().cloned()).unwrap_or_default();
        let dev_lbl = if dev0.is_empty() { crate::i18n::ui(lang, "NO_WHEEL") } else { dev0.as_str() };
        draw_text(hdc, 12, FOOT_Y + 8, dev_lbl, rgb_to_cref(M_MUTED));
        draw_text_right(
            hdc,
            WIN_W - 12,
            FOOT_Y + 8,
            &format!("{spd:.0} {unit}  |  Cam: {}", if camera::is_hooked() { "OK" } else { "--" }),
            rgb_to_cref(M_TXT),
            7,
        );
        for (i, lbl) in ["STR", "GAS", "BRK", "CLT"].iter().enumerate() {
            draw_text(hdc, 12 + i as i32 * 94, FOOT_Y + 30, lbl, rgb_to_cref(M_DIM));
        }
        draw_text(hdc, 12, WIN_H - 24, crate::i18n::ui(lang, "FOOTER_HINT"), rgb_to_cref(M_DIM));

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
            if let Some(mut cv) = Canvas::new(hdc, w, h) {
                draw_menu_canvas(&mut cv);
                cv.present(hdc);
            }
            unsafe { let _ = EndPaint(hwnd, &ps); }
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
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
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
    unsafe {
        let rgn = CreateRoundRectRgn(0, 0, WIN_W + 1, WIN_H + 1, 28, 28);
        let _ = SetWindowRgn(hwnd, Some(rgn), true);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 242, LWA_ALPHA);
    }

    let mut kb_hook: Option<windows::Win32::UI::WindowsAndMessaging::HHOOK> = None;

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
        let f8 = down(VK_F8.0);
        if f8 && !prev_f8 {
            let now_open = !MENU_OPEN.load(Relaxed);
            MENU_OPEN.store(now_open, Relaxed);
        }
        prev_f8 = f8;

        let open = MENU_OPEN.load(Relaxed);
        if open != was_open {
            unsafe {
                if open {
                    if kb_hook.is_none() {
                        if let Ok(hh) = SetWindowsHookExW(
                            WH_KEYBOARD_LL,
                            Some(ll_kb_proc),
                            Some(HINSTANCE(hinst.0)),
                            0,
                        ) {
                            kb_hook = Some(hh);
                        }
                    }
                    for f in [&LL_UP, &LL_DN, &LL_LT, &LL_RT, &LL_ENT, &LL_BKS, &LL_DEL, &LL_PGU, &LL_PGD] {
                        f.store(false, Relaxed);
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

            let wnav = WHEEL_NAV_MASK.swap(0, Relaxed);
            let e_up = e_up || (wnav & 1) != 0;
            let e_dn = e_dn || (wnav & 2) != 0;
            let e_lt = e_lt || (wnav & 4) != 0;
            let e_rt = e_rt || (wnav & 8) != 0;
            let e_ent = e_ent || (wnav & 16) != 0;
            let e_bks = e_bks || (wnav & 32) != 0;

            if e_pgu {
                let p = (PAGE_ID.load(Relaxed) - 1).rem_euclid(7);
                open_page(Page::from_i32(p));
            }
            if e_pgd {
                let p = (PAGE_ID.load(Relaxed) + 1).rem_euclid(7);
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
        std::thread::sleep(Duration::from_millis(16));
    }
    if let Some(hh) = kb_hook.take() {
        unsafe { let _ = UnhookWindowsHookEx(hh); }
    }
}
