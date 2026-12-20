//! Universal multi-device DirectInput 8 wheel, pedals, H-shifter, and FFB backend.

use std::ffi::c_void;
use std::mem::offset_of;
use std::sync::Mutex;

use windows::Win32::Devices::HumanInterfaceDevice::{
    DI_FFNOMINALMAX, DI8DEVCLASS_GAMECTRL, DICONDITION, DICONSTANTFORCE, DIDATAFORMAT,
    DIDEVCAPS, DIDEVICEINSTANCEW, DIDFT_ANYINSTANCE, DIDFT_AXIS, DIDFT_BUTTON, DIDFT_POV,
    DIEDFL_ATTACHEDONLY, DIEFFECT, DIEP_NORESTART, DIEP_START, DIEP_TYPESPECIFICPARAMS,
    DIJOYSTATE2, DIOBJECTDATAFORMAT, DIPERIODIC, DIPH_BYOFFSET, DIPH_DEVICE, DIPROPDWORD,
    DIPROPHEADER, DIPROPRANGE, DISCL_BACKGROUND, DISCL_EXCLUSIVE, DISCL_NONEXCLUSIVE,
    DISFFC_RESET, DISFFC_SETACTUATORSON, DISFFC_STOPALL, DirectInput8Create, GUID_ConstantForce,
    GUID_Damper, GUID_POV, GUID_RxAxis, GUID_RyAxis, GUID_RzAxis, GUID_Sine, GUID_Slider,
    GUID_XAxis, GUID_YAxis, GUID_ZAxis, IDirectInput8W, IDirectInputDevice8W, IDirectInputEffect,
};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
    WS_OVERLAPPED,
};
use windows::core::{BOOL, GUID, Interface};

use crate::config::{AxisBind, AxisId, ButtonBind};

const DIRECTINPUT_VERSION: u32 = 0x0800;
const DIDFT_OPTIONAL: u32 = 0x8000_0000;
const DIPROPAUTOCENTER_OFF: u32 = 0;
const INFINITE: u32 = 0xFFFF_FFFF;
const DIEB_NOTRIGGER: u32 = 0xFFFF_FFFF;
const DIEFF_CARTESIAN: u32 = 0x10;
const DIEFF_OBJECTOFFSETS: u32 = 0x02;
const DIENUM_CONTINUE: BOOL = BOOL(1);
const DIPROP_RANGE_ID: *const GUID = 4usize as *const GUID;
const DIPROP_AUTOCENTER_ID: *const GUID = 9usize as *const GUID;
const DIDC_FORCEFEEDBACK_FLAG: u32 = 0x0000_0100;

pub const MAX_DEVS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LearnTarget {
    Steer,
    Gas,
    Brake,
    Clutch,
    ShiftUp,
    ShiftDown,
    Handbrake,
    ClutchBtn,
    Starter,
    Horn,
    Lights,
    Cruise,
    CenterView,
    SignalLeft,
    SignalRight,
    Hazards,
    CruiseUp,
    CruiseDown,
    LineLock,
    FlashLights,
    LookLeft,
    LookRight,
    LookBack,
    ZoneSetA,
    ZoneSetB,
    AutoReverse,
    Gear(usize), // 0 = R, 1..=6 = 1..6
}

impl LearnTarget {
    pub fn is_axis(self) -> bool {
        matches!(self, Self::Steer | Self::Gas | Self::Brake | Self::Clutch)
    }
}

pub const POV_BTN_BASE: usize = 128; // 128=Up, 129=Right, 130=Down, 131=Left

pub struct LearnState {
    pub target: LearnTarget,
    pub baseline_axes: [[i32; 8]; MAX_DEVS],
    pub baseline_btns: [[bool; 132]; MAX_DEVS],
}

#[inline]
fn pov_dir_down(pov: u32, dir: usize) -> bool {
    if (pov & 0xFFFF) == 0xFFFF || pov > 36000 {
        return false;
    }
    match dir {
        0 => pov <= 4500 || pov >= 31500,    // Up
        1 => (4500..=13500).contains(&pov),  // Right
        2 => (13500..=22500).contains(&pov), // Down
        3 => (22500..=31500).contains(&pov), // Left
        _ => false,
    }
}

pub static LEARN_MODE: Mutex<Option<LearnState>> = Mutex::new(None);
pub static DEV_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
pub enum PedalCalib {
    Uncalibrated,
    InvertedSeparate,
    NormalSeparate,
    Combined,
}

pub struct InputDevice {
    pub name: String,
    pub dev: IDirectInputDevice8W,
    pub has_ffb: bool,
    pub x_range: (i32, i32),
    pub axis_ranges: [(i32, i32); 8],
    pub state: DIJOYSTATE2,
    pub poll_ok: bool,
    pub pedal_calib: PedalCalib,
    pub fail_count: u32,
}

pub struct FfbRig {
    pub damper_fx: Option<IDirectInputEffect>,
    pub low_fx: Option<IDirectInputEffect>,
    pub high_fx: Option<IDirectInputEffect>,
    pub road_fx: Option<IDirectInputEffect>,
    pub cf_fx: Option<IDirectInputEffect>,
    pub last_damper: i32,
    pub last_low: u32,
    pub last_high: u32,
    pub last_road: u32,
    pub last_road_period: u32,
    pub last_cf: i32,
}

impl FfbRig {
    pub fn new(dev: &IDirectInputDevice8W, has_ffb: bool, damper_coeff: i32) -> Self {
        let damper_fx = if has_ffb && damper_coeff > 0 {
            create_damper_effect(dev, damper_coeff)
        } else {
            None
        };
        let high_fx = if has_ffb { create_periodic_effect(dev, 18_000) } else { None };
        let low_fx = if has_ffb { create_periodic_effect(dev, 45_000) } else { None };
        let road_fx = if has_ffb { create_periodic_effect(dev, 30_000) } else { None };
        let cf_fx = if has_ffb { create_constant_effect(dev) } else { None };
        crate::log_msg(&format!(
            "FfbRig::new has_ffb={} cf={} damper={} low={} high={} road={}",
            has_ffb,
            cf_fx.is_some(),
            damper_fx.is_some(),
            low_fx.is_some(),
            high_fx.is_some(),
            road_fx.is_some()
        ));
        Self {
            damper_fx,
            low_fx,
            high_fx,
            road_fx,
            cf_fx,
            last_damper: damper_coeff,
            last_low: u32::MAX,
            last_high: u32::MAX,
            last_road: u32::MAX,
            last_road_period: 30_000,
            last_cf: 0,
        }
    }

    pub fn update(
        &mut self,
        dev: &IDirectInputDevice8W,
        cf: i32,
        low: u32,
        high: u32,
        road: u32,
        road_period: u32,
        damper: i32,
    ) {
        if (damper - self.last_damper).abs() > 200 {
            self.last_damper = damper;
            if let Some(ref fx) = self.damper_fx {
                update_damper_effect(fx, damper);
            } else if damper > 0 {
                self.damper_fx = create_damper_effect(dev, damper);
            }
        }
        if low.abs_diff(self.last_low) > 150 || (low == 0 && self.last_low != 0) {
            self.last_low = low;
            update_periodic(&self.low_fx, low, 45_000);
        }
        if high.abs_diff(self.last_high) > 150 || (high == 0 && self.last_high != 0) {
            self.last_high = high;
            update_periodic(&self.high_fx, high, 18_000);
        }
        let rp = road_period.clamp(14_000, 75_000);
        if road.abs_diff(self.last_road) > 140
            || (road == 0 && self.last_road != 0)
            || (road > 0 && rp.abs_diff(self.last_road_period) > 3_000)
        {
            self.last_road = road;
            self.last_road_period = rp;
            update_periodic(&self.road_fx, road, rp);
        }
        if (cf - self.last_cf).abs() > 60 || (cf == 0 && self.last_cf != 0) {
            let start_from_zero = self.last_cf == 0 && cf != 0;
            self.last_cf = cf;
            update_constant(&self.cf_fx, cf, start_from_zero);
        }
    }
}

struct EnumItem {
    guid: GUID,
    name: String,
    score: i32,
}

unsafe extern "system" fn enum_cb(inst: *mut DIDEVICEINSTANCEW, pv: *mut c_void) -> BOOL {
    let (inst, list) = unsafe { (&*inst, &mut *(pv as *mut Vec<EnumItem>)) };
    let end = inst
        .tszProductName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(inst.tszProductName.len());
    let name = String::from_utf16_lossy(&inst.tszProductName[..end]);
    let lower = name.to_ascii_lowercase();
    let score = if lower.contains("shifter")
        || lower.contains("pedal")
        || lower.contains("handbrake")
        || lower.contains("heusinkveld")
        || lower.contains("mt-12")
        || lower.contains("mt12")
        || lower.contains("th8")
    {
        40
    } else if lower.contains("driving force gt") {
        110
    } else if lower.contains("wheel")
        || lower.contains("driving force")
        || lower.contains("moza")
        || lower.contains("fanatec")
        || lower.contains("simagic")
        || lower.contains("simucube")
        || lower.contains("thrustmaster")
        || lower.contains("t300")
        || lower.contains("t500")
        || lower.contains("t818")
        || lower.contains("t150")
        || lower.contains("t248")
        || lower.contains("tmx")
        || lower.contains("t-gt")
        || lower.contains("ts-pc")
        || lower.contains("ts-xw")
        || lower.contains("g29")
        || lower.contains("g920")
        || lower.contains("g923")
        || lower.contains("g27")
        || lower.contains("g25")
        || lower.contains("g pro")
        || lower.contains("cammus")
        || lower.contains("asetek")
        || lower.contains("vrs")
        || lower.contains("directforce")
        || lower.contains("accuforce")
        || lower.contains("simxperience")
        || lower.contains("openffboard")
        || lower.contains("pxn")
        || lower.contains("velocityone")
        || lower.contains("sidewinder")
        || lower.contains("bodnar")
        || lower.contains("csl")
        || lower.contains("podium")
        || lower.contains("clubsport")
    {
        100
    } else {
        20
    };
    let is_gamepad = lower.contains("xbox")
        || lower.contains("xinput")
        || lower.contains("wireless controller")
        || lower.contains("dualsense")
        || lower.contains("dualshock")
        || lower.contains("gamepad")
        || lower.contains("8bitdo")
        || lower.contains("switch pro");
    if score < 40 && is_gamepad {
        crate::log_msg(&format!("dinput: skipping standard gamepad '{name}'"));
        return DIENUM_CONTINUE;
    }
    list.push(EnumItem {
        guid: inst.guidInstance,
        name,
        score,
    });
    DIENUM_CONTINUE
}

fn build_joystate2_format() -> (Vec<DIOBJECTDATAFORMAT>, DIDATAFORMAT) {
    let mut objs = Vec::with_capacity(44);
    let axis_ofs = [
        (&GUID_XAxis as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, lX)),
        (&GUID_YAxis as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, lY)),
        (&GUID_ZAxis as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, lZ)),
        (&GUID_RxAxis as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, lRx)),
        (&GUID_RyAxis as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, lRy)),
        (&GUID_RzAxis as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, lRz)),
        (&GUID_Slider as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, rglSlider)),
        (&GUID_Slider as *const GUID as *mut GUID, offset_of!(DIJOYSTATE2, rglSlider) + 4),
    ];
    for (pguid, ofs) in axis_ofs {
        objs.push(DIOBJECTDATAFORMAT {
            pguid,
            dwOfs: ofs as u32,
            dwType: DIDFT_OPTIONAL | DIDFT_AXIS | DIDFT_ANYINSTANCE,
            dwFlags: 0,
        });
    }
    for i in 0..4 {
        objs.push(DIOBJECTDATAFORMAT {
            pguid: &GUID_POV as *const GUID as *mut GUID,
            dwOfs: (offset_of!(DIJOYSTATE2, rgdwPOV) + i * 4) as u32,
            dwType: DIDFT_OPTIONAL | DIDFT_POV | DIDFT_ANYINSTANCE,
            dwFlags: 0,
        });
    }
    for i in 0..128 {
        objs.push(DIOBJECTDATAFORMAT {
            pguid: std::ptr::null_mut(),
            dwOfs: (offset_of!(DIJOYSTATE2, rgbButtons) + i) as u32,
            dwType: DIDFT_OPTIONAL | DIDFT_BUTTON | DIDFT_ANYINSTANCE,
            dwFlags: 0,
        });
    }
    let fmt = DIDATAFORMAT {
        dwSize: size_of::<DIDATAFORMAT>() as u32,
        dwObjSize: size_of::<DIOBJECTDATAFORMAT>() as u32,
        dwFlags: 1,
        dwDataSize: size_of::<DIJOYSTATE2>() as u32,
        dwNumObjs: objs.len() as u32,
        rgodf: objs.as_mut_ptr(),
    };
    (objs, fmt)
}

fn set_prop_dword(dev: &IDirectInputDevice8W, prop: *const GUID, how: u32, obj: u32, data: u32) {
    let mut pd = DIPROPDWORD {
        diph: DIPROPHEADER {
            dwSize: size_of::<DIPROPDWORD>() as u32,
            dwHeaderSize: size_of::<DIPROPHEADER>() as u32,
            dwObj: obj,
            dwHow: how,
        },
        dwData: data,
    };
    let _ = unsafe { dev.SetProperty(prop, &mut pd.diph) };
}

fn set_axis_range(dev: &IDirectInputDevice8W, ofs: u32, min: i32, max: i32) {
    let mut pr = DIPROPRANGE {
        diph: DIPROPHEADER {
            dwSize: size_of::<DIPROPRANGE>() as u32,
            dwHeaderSize: size_of::<DIPROPHEADER>() as u32,
            dwObj: ofs,
            dwHow: DIPH_BYOFFSET,
        },
        lMin: min,
        lMax: max,
    };
    let _ = unsafe { dev.SetProperty(DIPROP_RANGE_ID, &mut pr.diph) };
}

fn get_axis_range(dev: &IDirectInputDevice8W, ofs: u32) -> (i32, i32) {
    let mut pr = DIPROPRANGE {
        diph: DIPROPHEADER {
            dwSize: size_of::<DIPROPRANGE>() as u32,
            dwHeaderSize: size_of::<DIPROPHEADER>() as u32,
            dwObj: ofs,
            dwHow: DIPH_BYOFFSET,
        },
        lMin: 0,
        lMax: 65535,
    };
    if unsafe { dev.GetProperty(DIPROP_RANGE_ID, &mut pr.diph) }.is_ok() && pr.lMax > pr.lMin {
        (pr.lMin, pr.lMax)
    } else {
        (0, 65535)
    }
}

pub fn axis_raw(state: &DIJOYSTATE2, axis: AxisId) -> i32 {
    match axis {
        AxisId::X => state.lX,
        AxisId::Y => state.lY,
        AxisId::Z => state.lZ,
        AxisId::Rx => state.lRx,
        AxisId::Ry => state.lRy,
        AxisId::Rz => state.lRz,
        AxisId::Slider0 => state.rglSlider[0],
        AxisId::Slider1 => state.rglSlider[1],
    }
}

unsafe extern "system" fn enum_win_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let target_pid = unsafe { GetCurrentProcessId() };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == target_pid && unsafe { IsWindowVisible(hwnd) }.as_bool() {
        let mut cls = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut cls) } as usize;
        let cls_name = String::from_utf16_lossy(&cls[..n]);
        if cls_name != "ConsoleWindowClass" && cls_name != "WheelFFBMenuClass" && cls_name != "WheelFFBHudClass" {
            let out = unsafe { &mut *(lparam.0 as *mut HWND) };
            *out = hwnd;
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn find_process_hwnd() -> Option<HWND> {
    let mut found = HWND::default();
    let _ = unsafe { EnumWindows(Some(enum_win_cb), LPARAM(&mut found as *mut HWND as isize)) };
    if found.0.is_null() { None } else { Some(found) }
}

pub fn init_devices() -> Vec<InputDevice> {
    let Ok(hinst) = (unsafe { GetModuleHandleW(None) }) else {
        return Vec::new();
    };
    let mut di_ptr: *mut c_void = std::ptr::null_mut();
    if unsafe {
        DirectInput8Create(
            hinst.into(),
            DIRECTINPUT_VERSION,
            &IDirectInput8W::IID,
            &mut di_ptr,
            None,
        )
    }
    .is_err()
        || di_ptr.is_null()
    {
        return Vec::new();
    }
    let di = unsafe { IDirectInput8W::from_raw(di_ptr) };

    let mut items: Vec<EnumItem> = Vec::new();
    let _ = unsafe {
        di.EnumDevices(
            DI8DEVCLASS_GAMECTRL,
            Some(enum_cb),
            (&mut items as *mut Vec<EnumItem>).cast(),
            DIEDFL_ATTACHEDONLY,
        )
    };
    // Put FFB / highest-scoring wheel first, then secondary pedals/shifters.
    items.sort_by(|a, b| b.score.cmp(&a.score));

    let mut game_hwnd = find_process_hwnd();
    for _ in 0..30 {
        if game_hwnd.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        game_hwnd = find_process_hwnd();
    }
    let hwnd = if let Some(game_hwnd) = game_hwnd {
        crate::log_msg(&format!("dinput: using game HWND {:#x}", game_hwnd.0 as usize));
        game_hwnd
    } else {
        let class: [u16; 7] = [b'S' as u16, b'T' as u16, b'A' as u16, b'T' as u16, b'I' as u16, b'C' as u16, 0];
        let raw_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                windows::core::PCWSTR(class.as_ptr()),
                windows::core::PCWSTR(class.as_ptr()),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            )
        }
        .unwrap_or_default();
        crate::log_msg(&format!("dinput: fallback STATIC HWND {:#x}", raw_hwnd.0 as usize));
        HWND(raw_hwnd.0)
    };

    let mut out = Vec::new();
    let axis_offsets = [
        offset_of!(DIJOYSTATE2, lX) as u32,
        offset_of!(DIJOYSTATE2, lY) as u32,
        offset_of!(DIJOYSTATE2, lZ) as u32,
        offset_of!(DIJOYSTATE2, lRx) as u32,
        offset_of!(DIJOYSTATE2, lRy) as u32,
        offset_of!(DIJOYSTATE2, lRz) as u32,
        offset_of!(DIJOYSTATE2, rglSlider) as u32,
        (offset_of!(DIJOYSTATE2, rglSlider) + 4) as u32,
    ];
    for item in items.into_iter().take(MAX_DEVS) {
        let mut dev = None;
        if unsafe { di.CreateDevice(&item.guid, &mut dev, None) }.is_err() {
            continue;
        }
        let Some(dev) = dev else { continue };
        let (_objs, mut fmt) = build_joystate2_format();
        if unsafe { dev.SetDataFormat(&mut fmt) }.is_err() {
            continue;
        }
        let mut caps = DIDEVCAPS {
            dwSize: size_of::<DIDEVCAPS>() as u32,
            ..Default::default()
        };
        let hw_ffb = unsafe { dev.GetCapabilities(&mut caps) }.is_ok()
            && (caps.dwFlags & DIDC_FORCEFEEDBACK_FLAG) != 0;
        let has_ffb = if out.is_empty() && (hw_ffb || item.score >= 100) {
            unsafe { dev.SetCooperativeLevel(hwnd, DISCL_BACKGROUND | DISCL_EXCLUSIVE) }.is_ok()
        } else {
            false
        };
        if !has_ffb {
            let _ = unsafe { dev.SetCooperativeLevel(hwnd, DISCL_BACKGROUND | DISCL_NONEXCLUSIVE) };
        }
        if has_ffb {
            set_prop_dword(&dev, DIPROP_AUTOCENTER_ID, DIPH_DEVICE, 0, DIPROPAUTOCENTER_OFF);
        }
        set_axis_range(&dev, axis_offsets[0], -32768, 32767);
        for &ofs in &axis_offsets[1..] {
            set_axis_range(&dev, ofs, 0, 65535);
        }
        let mut axis_ranges = [(0, 65535); 8];
        for (ai, &ofs) in axis_offsets.iter().enumerate() {
            axis_ranges[ai] = get_axis_range(&dev, ofs);
        }
        let x_range = axis_ranges[0];
        let _ = unsafe { dev.Acquire() };
        if has_ffb {
            unsafe {
                let _ = dev.SendForceFeedbackCommand(DISFFC_RESET);
                let _ = dev.SendForceFeedbackCommand(DISFFC_SETACTUATORSON);
            }
        }
        out.push(InputDevice {
            name: item.name,
            dev,
            has_ffb,
            x_range,
            axis_ranges,
            state: DIJOYSTATE2::default(),
            poll_ok: false,
            pedal_calib: PedalCalib::Uncalibrated,
            fail_count: 0,
        });
    }
    // Ensure hardware-confirmed FFB wheel is always devs[0].
    out.sort_by_key(|d| !d.has_ffb);
    if let Ok(mut names) = DEV_NAMES.lock() {
        *names = out.iter().map(|d| d.name.clone()).collect();
    }
    out
}

pub fn poll_all(
    devs: &mut [InputDevice],
    ffb_damper: Option<&IDirectInputEffect>,
    ffb_cf: Option<&IDirectInputEffect>,
) {
    static LOG_POLL_ERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    for (i, d) in devs.iter_mut().enumerate() {
        let poll_res = unsafe { d.dev.Poll() };
        let mut st = DIJOYSTATE2::default();
        let read_res = unsafe {
            d.dev.GetDeviceState(size_of::<DIJOYSTATE2>() as u32, (&mut st as *mut DIJOYSTATE2).cast())
        };
        if poll_res.is_ok() && read_res.is_ok() {
            d.state = st;
            d.poll_ok = true;
            d.fail_count = 0;
        } else {
            d.poll_ok = false;
            d.fail_count = d.fail_count.saturating_add(1);
            if !LOG_POLL_ERR.swap(true, std::sync::atomic::Ordering::Relaxed) {
                crate::log_msg(&format!(
                    "dinput poll err dev[{i}] '{}': poll={:?} read={:?}",
                    d.name, poll_res, read_res
                ));
            }
            if unsafe { d.dev.Acquire() }.is_ok() && i == 0 && d.has_ffb {
                unsafe { let _ = d.dev.SendForceFeedbackCommand(DISFFC_SETACTUATORSON); }
                if let Some(fx) = ffb_damper {
                    let _ = unsafe { fx.Start(1, 0) };
                }
                if let Some(fx) = ffb_cf {
                    let _ = unsafe { fx.Start(1, 0) };
                }
            }
        }
    }
}

pub fn check_learn_mode(devs: &[InputDevice]) -> Option<(LearnTarget, Option<AxisBind>, Option<ButtonBind>)> {
    let mut guard = LEARN_MODE.lock().ok()?;
    let learn = guard.as_ref()?;
    let check_axis = learn.target.is_axis() || learn.target == LearnTarget::Handbrake;
    let check_btn = !learn.target.is_axis();
    if check_axis {
        for (di, d) in devs.iter().enumerate().take(MAX_DEVS) {
            if !d.poll_ok { continue; }
            for (ai, &ax) in AxisId::ALL.iter().enumerate() {
                let cur = axis_raw(&d.state, ax);
                let base = learn.baseline_axes[di][ai];
                let (lo, hi) = d.axis_ranges[ai];
                let thresh = ((hi - lo).abs() / 4).max(200);
                if (cur - base).abs() > thresh {
                    let invert = cur < base;
                    let target = learn.target;
                    *guard = None;
                    return Some((target, Some(AxisBind { dev: di, axis: ax, invert }), None));
                }
            }
        }
    }
    if check_btn {
        for (di, d) in devs.iter().enumerate().take(MAX_DEVS) {
            if !d.poll_ok { continue; }
            for (bi, &b) in d.state.rgbButtons.iter().enumerate() {
                let down = (b & 0x80) != 0;
                if down && !learn.baseline_btns[di][bi] {
                    let target = learn.target;
                    *guard = None;
                    return Some((target, None, Some(ButtonBind { dev: di, btn: bi })));
                }
            }
            let pov = d.state.rgdwPOV[0];
            for dir in 0..4 {
                let bi = POV_BTN_BASE + dir;
                if pov_dir_down(pov, dir) && !learn.baseline_btns[di][bi] {
                    let target = learn.target;
                    *guard = None;
                    return Some((target, None, Some(ButtonBind { dev: di, btn: bi })));
                }
            }
        }
    }
    None
}

pub fn start_learn(target: LearnTarget, devs: &[InputDevice]) {
    let mut baseline_axes = [[0i32; 8]; MAX_DEVS];
    let mut baseline_btns = [[false; 132]; MAX_DEVS];
    for (di, d) in devs.iter().enumerate().take(MAX_DEVS) {
        for (ai, &ax) in AxisId::ALL.iter().enumerate() {
            baseline_axes[di][ai] = axis_raw(&d.state, ax);
        }
        for (bi, &b) in d.state.rgbButtons.iter().enumerate() {
            baseline_btns[di][bi] = (b & 0x80) != 0;
        }
        let pov = d.state.rgdwPOV[0];
        for dir in 0..4 {
            baseline_btns[di][POV_BTN_BASE + dir] = pov_dir_down(pov, dir);
        }
    }
    if let Ok(mut g) = LEARN_MODE.lock() {
        *g = Some(LearnState {
            target,
            baseline_axes,
            baseline_btns,
        });
    }
}

pub fn read_bound_steer(devs: &[InputDevice], bind: AxisBind) -> f32 {
    let Some(d) = devs.get(bind.dev).filter(|d| d.poll_ok) else { return 0.0 };
    let (lo, hi) = d.axis_ranges[bind.axis as usize];
    let raw = axis_raw(&d.state, bind.axis).clamp(lo, hi) as f32;
    let mid = (lo as f32 + hi as f32) * 0.5;
    let half = ((hi as f32 - lo as f32) * 0.5).max(1.0);
    let centered = ((raw - mid) / half).clamp(-1.0, 1.0);
    if bind.invert { -centered } else { centered }
}

pub fn read_bound_pedal(devs: &[InputDevice], bind: AxisBind) -> f32 {
    read_bound_pedal_calib(devs, bind, None)
}

pub fn read_bound_pedal_calib(
    devs: &[InputDevice],
    bind: AxisBind,
    calib: Option<(i32, i32, f32)>,
) -> f32 {
    let Some(d) = devs.get(bind.dev).filter(|d| d.poll_ok) else { return 0.0 };
    if let Some((rest, full, dz)) = calib {
        let span = (full - rest) as f32;
        if span.abs() > 100.0 {
            let raw = axis_raw(&d.state, bind.axis) as f32;
            let norm = ((raw - rest as f32) / span).clamp(0.0, 1.0);
            let dz = dz.clamp(0.0, 0.20);
            return if norm <= dz { 0.0 } else { ((norm - dz) / (1.0 - dz)).clamp(0.0, 1.0) };
        }
    }
    let (lo, hi) = d.axis_ranges[bind.axis as usize];
    let span = (hi - lo).max(1) as f32;
    let raw = axis_raw(&d.state, bind.axis).clamp(lo, hi) as f32;
    let norm = if bind.invert {
        (hi as f32 - raw) / span
    } else {
        (raw - lo as f32) / span
    };
    if norm < 0.03 { 0.0 } else { ((norm - 0.03) / 0.97).clamp(0.0, 1.0) }
}

pub fn read_bound_button(devs: &[InputDevice], bind: ButtonBind) -> bool {
    let Some(d) = devs.get(bind.dev).filter(|d| d.poll_ok) else { return false };
    if (POV_BTN_BASE..POV_BTN_BASE + 4).contains(&bind.btn) {
        return pov_dir_down(d.state.rgdwPOV[0], bind.btn - POV_BTN_BASE);
    }
    d.state.rgbButtons.get(bind.btn).is_some_and(|&b| (b & 0x80) != 0)
}

/// Summarizes currently pressed buttons and moved axes across all DirectInput devices for the F8 Input Tester.
pub fn summarize_active_inputs(devs: &[InputDevice], reset_base: bool) -> String {
    static BASE: Mutex<Option<[[i32; 8]; MAX_DEVS]>> = Mutex::new(None);
    let mut guard = match BASE.lock() {
        Ok(g) => g,
        Err(_) => return String::new(),
    };
    if reset_base || guard.is_none() {
        let mut snap = [[0i32; 8]; MAX_DEVS];
        for (di, d) in devs.iter().enumerate().take(MAX_DEVS) {
            for (ai, &ax) in AxisId::ALL.iter().enumerate() {
                snap[di][ai] = axis_raw(&d.state, ax);
            }
        }
        *guard = Some(snap);
        if reset_base {
            return String::new();
        }
    }
    let base = guard.unwrap();
    let mut parts: Vec<String> = Vec::new();
    for (di, d) in devs.iter().enumerate().take(MAX_DEVS) {
        for (bi, &b) in d.state.rgbButtons.iter().enumerate() {
            if (b & 0x80) != 0 && parts.len() < 4 {
                parts.push(format!("B{di}:{bi}"));
            }
        }
        for (ai, &ax) in AxisId::ALL.iter().enumerate() {
            let cur = axis_raw(&d.state, ax);
            let (lo, hi) = d.axis_ranges[ai];
            let span = (hi - lo).abs().max(1) as f32;
            let delta = (cur - base[di][ai]).abs() as f32;
            if delta / span > 0.08 && parts.len() < 4 {
                let pct = ((delta / span) * 100.0).round().clamp(0.0, 100.0) as i32;
                parts.push(format!("D{di}:{} {pct}%", ax.name()));
            }
        }
    }
    if parts.is_empty() {
        "Move any wheel/pedal or press a button...".to_owned()
    } else {
        parts.join("  |  ")
    }
}

pub fn map_pedals_auto(mode: &mut PedalCalib, raw_y: i32, raw_rz: i32) -> (f32, f32) {
    if matches!(mode, PedalCalib::Uncalibrated) {
        if raw_y == 0 && raw_rz == 0 {
            return (0.0, 0.0);
        }
        *mode = if raw_y > 50_000 {
            PedalCalib::InvertedSeparate
        } else if raw_y < 15_000 {
            PedalCalib::NormalSeparate
        } else {
            PedalCalib::Combined
        };
    } else if matches!(mode, PedalCalib::Combined) && (raw_y > 48_000 || raw_rz > 48_000) {
        *mode = PedalCalib::InvertedSeparate;
    } else if matches!(mode, PedalCalib::NormalSeparate) && raw_y > 55_000 && raw_rz > 55_000 {
        *mode = PedalCalib::InvertedSeparate;
    }
    let dz = |v: f32| if v < 0.03 { 0.0 } else { ((v - 0.03) / 0.97).clamp(0.0, 1.0) };
    match mode {
        PedalCalib::InvertedSeparate => (
            dz((65535 - raw_y) as f32 / 65535.0),
            dz((65535 - raw_rz) as f32 / 65535.0),
        ),
        PedalCalib::NormalSeparate => (
            dz(raw_y as f32 / 65535.0),
            dz(raw_rz as f32 / 65535.0),
        ),
        PedalCalib::Combined => (
            dz((32767 - raw_y) as f32 / 32767.0),
            dz((raw_y - 32767) as f32 / 32767.0),
        ),
        PedalCalib::Uncalibrated => (0.0, 0.0),
    }
}

fn create_damper_effect(dev: &IDirectInputDevice8W, coeff: i32) -> Option<IDirectInputEffect> {
    let mut axis = offset_of!(DIJOYSTATE2, lX) as u32;
    let mut dir = 1i32;
    let mut cond = DICONDITION {
        lOffset: 0,
        lPositiveCoefficient: coeff,
        lNegativeCoefficient: coeff,
        dwPositiveSaturation: DI_FFNOMINALMAX,
        dwNegativeSaturation: DI_FFNOMINALMAX,
        lDeadBand: 0,
    };
    let mut eff = DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
        dwDuration: INFINITE,
        dwGain: DI_FFNOMINALMAX,
        dwTriggerButton: DIEB_NOTRIGGER,
        cAxes: 1,
        rgdwAxes: &mut axis,
        rglDirection: &mut dir,
        cbTypeSpecificParams: size_of::<DICONDITION>() as u32,
        lpvTypeSpecificParams: (&mut cond as *mut DICONDITION).cast(),
        ..Default::default()
    };
    let mut out: Option<IDirectInputEffect> = None;
    if unsafe { dev.CreateEffect(&GUID_Damper, &mut eff, &mut out, None) }.is_ok()
        && let Some(ref fx) = out
    {
        let _ = unsafe { fx.Start(1, 0) };
    }
    out
}

fn update_damper_effect(fx: &IDirectInputEffect, coeff: i32) {
    let mut cond = DICONDITION {
        lOffset: 0,
        lPositiveCoefficient: coeff,
        lNegativeCoefficient: coeff,
        dwPositiveSaturation: DI_FFNOMINALMAX,
        dwNegativeSaturation: DI_FFNOMINALMAX,
        lDeadBand: 0,
    };
    let mut eff = DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
        cbTypeSpecificParams: size_of::<DICONDITION>() as u32,
        lpvTypeSpecificParams: (&mut cond as *mut DICONDITION).cast(),
        ..Default::default()
    };
    let _ = unsafe { fx.SetParameters(&mut eff, DIEP_TYPESPECIFICPARAMS | DIEP_NORESTART) };
}

fn create_periodic_effect(dev: &IDirectInputDevice8W, period_us: u32) -> Option<IDirectInputEffect> {
    let mut axis = offset_of!(DIJOYSTATE2, lX) as u32;
    let mut dir = 1i32;
    let mut per = DIPERIODIC {
        dwMagnitude: 0,
        lOffset: 0,
        dwPhase: 0,
        dwPeriod: period_us,
    };
    let mut eff = DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
        dwDuration: INFINITE,
        dwGain: DI_FFNOMINALMAX,
        dwTriggerButton: DIEB_NOTRIGGER,
        cAxes: 1,
        rgdwAxes: &mut axis,
        rglDirection: &mut dir,
        cbTypeSpecificParams: size_of::<DIPERIODIC>() as u32,
        lpvTypeSpecificParams: (&mut per as *mut DIPERIODIC).cast(),
        ..Default::default()
    };
    let mut out: Option<IDirectInputEffect> = None;
    if unsafe { dev.CreateEffect(&GUID_Sine, &mut eff, &mut out, None) }.is_ok()
        && let Some(ref fx) = out
    {
        let _ = unsafe { fx.Start(1, 0) };
    }
    out
}

fn update_periodic(fx: &Option<IDirectInputEffect>, magnitude: u32, period_us: u32) {
    let Some(fx) = fx else { return };
    let mut per = DIPERIODIC {
        dwMagnitude: magnitude.min(DI_FFNOMINALMAX),
        lOffset: 0,
        dwPhase: 0,
        dwPeriod: period_us,
    };
    let mut eff = DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
        cbTypeSpecificParams: size_of::<DIPERIODIC>() as u32,
        lpvTypeSpecificParams: (&mut per as *mut DIPERIODIC).cast(),
        ..Default::default()
    };
    let flags = DIEP_TYPESPECIFICPARAMS | DIEP_NORESTART;
    let _ = unsafe { fx.SetParameters(&mut eff, flags) };
}

fn create_constant_effect(dev: &IDirectInputDevice8W) -> Option<IDirectInputEffect> {
    let mut axis = offset_of!(DIJOYSTATE2, lX) as u32;
    let mut dir = 1i32;
    let mut cf = DICONSTANTFORCE { lMagnitude: 0 };
    let mut eff = DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
        dwDuration: INFINITE,
        dwGain: DI_FFNOMINALMAX,
        dwTriggerButton: DIEB_NOTRIGGER,
        cAxes: 1,
        rgdwAxes: &mut axis,
        rglDirection: &mut dir,
        cbTypeSpecificParams: size_of::<DICONSTANTFORCE>() as u32,
        lpvTypeSpecificParams: (&mut cf as *mut DICONSTANTFORCE).cast(),
        ..Default::default()
    };
    let mut out: Option<IDirectInputEffect> = None;
    if unsafe { dev.CreateEffect(&GUID_ConstantForce, &mut eff, &mut out, None) }.is_ok()
        && let Some(ref fx) = out
    {
        let _ = unsafe { fx.Start(1, 0) };
    }
    out
}

fn update_constant(fx: &Option<IDirectInputEffect>, magnitude: i32, start: bool) {
    let Some(fx) = fx else { return };
    let mut cf = DICONSTANTFORCE {
        lMagnitude: magnitude.clamp(-(DI_FFNOMINALMAX as i32), DI_FFNOMINALMAX as i32),
    };
    let mut eff = DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: DIEFF_CARTESIAN | DIEFF_OBJECTOFFSETS,
        cbTypeSpecificParams: size_of::<DICONSTANTFORCE>() as u32,
        lpvTypeSpecificParams: (&mut cf as *mut DICONSTANTFORCE).cast(),
        ..Default::default()
    };
    let flags = if start && magnitude != 0 {
        DIEP_TYPESPECIFICPARAMS | DIEP_START
    } else {
        DIEP_TYPESPECIFICPARAMS | DIEP_NORESTART
    };
    let res = unsafe { fx.SetParameters(&mut eff, flags) };
    if let Err(e) = res {
        static LOG_CF_ERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOG_CF_ERR.swap(true, std::sync::atomic::Ordering::Relaxed) {
            crate::log_msg(&format!("update_constant SetParameters err: {e:?}"));
        }
    }
}

pub fn any_device_lost(devs: &[InputDevice]) -> bool {
    devs.iter().any(|d| d.fail_count >= 150)
}

pub fn shutdown(devs: &mut [InputDevice]) {
    for (i, d) in devs.iter().enumerate() {
        unsafe {
            if i == 0 && d.has_ffb {
                let _ = d.dev.SendForceFeedbackCommand(DISFFC_STOPALL);
            }
            let _ = d.dev.Unacquire();
        }
    }
}
