//! Standalone `WheelFFB.asi` mod for GTA 6 (`larp` / `ViceHook`).
//!
//! Drop `WheelFFB.asi` + `WheelFFB.ini` into `larp_bin\mods\`.
//! Universal DirectInput wheel, multi-device pedals/H-shifter, physics-based FFB,
//! Automatic/Sequential/H-Shifter + Realistic Clutch, and in-game `F8` settings menu.

#![allow(non_snake_case)]

mod camera;
mod config;
mod dinput;
mod gearbox;
mod gfx;
mod hud;
mod i18n;
mod leds;
mod safety;
mod sfx;
mod simhub;
mod steering;
mod updater;
mod wheel_anim;
mod zones;
mod menu;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration};

use windows::Win32::Devices::HumanInterfaceDevice::DI_FFNOMINALMAX;
use windows::Win32::Foundation::{HINSTANCE, HMODULE};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleFileNameW};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows::Win32::System::ProcessStatus::{
    EnumProcessModules, GetModuleBaseNameA, GetModuleInformation, MODULEINFO,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput,
};
use windows::core::BOOL;

use config::{AxisId, Config, TransmissionMode};
use dinput::{FfbRig, LearnTarget, PedalCalib};

static INI_DIR: OnceLock<PathBuf> = OnceLock::new();
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static CONNECTED: AtomicBool = AtomicBool::new(false);
static LEFT_STICK_HOOKED: AtomicBool = AtomicBool::new(false);
static SPEED_STEER_HOOKED: AtomicBool = AtomicBool::new(false);
static DRIVING_ACTIVE: AtomicBool = AtomicBool::new(false);
static WHEEL_ENABLED: AtomicBool = AtomicBool::new(true);

static LINEAR_STEER_BITS: AtomicU32 = AtomicU32::new(0);
static RAW_STEER_BITS: AtomicU32 = AtomicU32::new(0);
static ANALOG_MODE_ACTIVE: AtomicBool = AtomicBool::new(false);
static ANALOG_GAS_BITS: AtomicU32 = AtomicU32::new(0);
static ANALOG_BRAKE_BITS: AtomicU32 = AtomicU32::new(0);
static ANALOG_HANDBRAKE_BITS: AtomicU32 = AtomicU32::new(0);
static TC_CAP_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0 (no cap)
static ABS_CAP_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0 (no cap)
static PAD_HORN: AtomicBool = AtomicBool::new(false);
static PAD_LIGHTS: AtomicBool = AtomicBool::new(false);
static CUR_VEH_PTR: AtomicUsize = AtomicUsize::new(0);
static SET_ENGINE_ON_FN: AtomicUsize = AtomicUsize::new(0);
static mut ORIG_SET_LEFT_STICK: usize = 0;
static mut ORIG_SPEED_STEER: usize = 0;

fn module_dir(hmod: HMODULE) -> PathBuf {
    let mut buf = [0u16; 512];
    let len = unsafe { GetModuleFileNameW(Some(hmod), &mut buf) } as usize;
    if len > 0 {
        PathBuf::from(String::from_utf16_lossy(&buf[..len]))
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        PathBuf::from(".")
    }
}

pub(crate) fn log_msg(msg: &str) {
    if !config::get_config().log {
        return;
    }
    let path = INI_DIR
        .get()
        .map(|d| d.join("WheelFFB.log"))
        .unwrap_or_else(|| PathBuf::from("WheelFFB.log"));
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{msg}\n").as_bytes()));
}

#[repr(C, align(16))]
#[derive(Copy, Clone, Default)]
struct Vec4 {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

#[derive(Copy, Clone, Default)]
struct WheelTelemetry {
    valid: bool,
    v_fwd: f32,
    v_lat: f32,
    yaw_rate: f32,
    fwd_x: f32,
    fwd_y: f32,
    vel_x: f32,
    vel_y: f32,
    pos_x: f32,
    pos_y: f32,
    num_wheels: u32,
    susp_comp: [f32; 4],
    slip_lat: [f32; 4],
    skid: [f32; 4],
    grounded: [bool; 4],
    offroad: [bool; 4],
    water: [bool; 4],
    flat: [bool; 4],
    model_hash: u64,
    is_boat: bool,
    roll: f32,
    pitch: f32,
    vz: f32,
}

struct Addrs {
    g_local_ped: usize,
    ped_get_veh: usize,
    get_seat_mgr_owner: usize,
    get_ped_in_seat: usize,
    get_phys_comp: usize,
    get_vel: usize,
    ang_vel: usize,
    get_veh_comp: usize,
    set_left_stick: usize,
    speed_steer_curve: Option<usize>,
}

fn aob_scan(mem: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if pattern.is_empty() || mem.len() < pattern.len() {
        return None;
    }
    let first = pattern[0]?;
    let mut i = 0;
    let end = mem.len() - pattern.len();
    while i <= end {
        if mem[i] == first {
            let mut matched = true;
            for (j, &p) in pattern.iter().enumerate().skip(1) {
                if let Some(b) = p {
                    if mem[i + j] != b {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_title_module() -> Option<(usize, usize)> {
    let proc = unsafe { GetCurrentProcess() };
    let mut mods = [HMODULE::default(); 512];
    let mut needed = 0u32;
    if unsafe { EnumProcessModules(proc, mods.as_mut_ptr(), size_of_val(&mods) as u32, &mut needed) }.is_err() {
        return None;
    }
    let count = (needed as usize / size_of::<HMODULE>()).min(mods.len());
    for &m in &mods[..count] {
        let mut name_buf = [0u8; 260];
        let n = unsafe { GetModuleBaseNameA(proc, Some(m), &mut name_buf) } as usize;
        if n == 0 {
            continue;
        }
        let name = String::from_utf8_lossy(&name_buf[..n]).to_ascii_lowercase();
        if name.starts_with("larp-image-") || name.starts_with("game_scarlett") {
            let mut info = MODULEINFO::default();
            if unsafe { GetModuleInformation(proc, m, &mut info, size_of::<MODULEINFO>() as u32) }.is_ok() {
                return Some((info.lpBaseOfDll as usize, info.SizeOfImage as usize));
            }
        }
    }
    None
}

fn resolve_addrs(base: usize, size: usize) -> Option<Addrs> {
    let mem = unsafe { std::slice::from_raw_parts(base as *const u8, size) };

    let p_player = aob_scan(
        mem,
        &[
            Some(0xC5), Some(0xF8), Some(0x57), Some(0xC0), Some(0x48), Some(0x89), Some(0xCA),
            Some(0xC5), Some(0xF8), Some(0x11), Some(0x01), Some(0x48), Some(0x8B), Some(0x0D),
            None, None, None, None, Some(0x48), Some(0x85), Some(0xC9), Some(0x74), Some(0x0B),
        ],
    )?;
    let disp = i32::from_le_bytes(mem[p_player + 14..p_player + 18].try_into().ok()?);
    let g_local_ped = (base + p_player + 18).wrapping_add_signed(disp as isize);

    let ped_get_veh = base
        + aob_scan(
            mem,
            &[
                Some(0x48), Some(0x83), Some(0xEC), Some(0x28), Some(0xE8), None, None, None, None,
                Some(0x48), Some(0x85), Some(0xC0), Some(0x74), Some(0x0F), Some(0xF6), Some(0x40),
                Some(0x10), Some(0x20), Some(0x74), Some(0x09), Some(0x48), Some(0x8B), Some(0x80),
                Some(0x98), Some(0x08), Some(0x00), Some(0x00),
            ],
        )?;

    let p_seat_fn = aob_scan(
        mem,
        &[
            Some(0x56), Some(0x57), Some(0x48), Some(0x83), Some(0xEC), Some(0x38), Some(0x48),
            Some(0x89), Some(0xCE), Some(0x48), Some(0x8B), Some(0x02), Some(0x48), Some(0x8B),
            Some(0x4A), Some(0x08), Some(0x48), Some(0x89), Some(0x44), Some(0x24), Some(0x28),
            Some(0x48), Some(0x89), Some(0x4C), Some(0x24), Some(0x30), Some(0x48), Some(0x85),
            Some(0xC0), Some(0x74), Some(0x61), Some(0x48), Some(0x8D), Some(0x4C), Some(0x24),
            Some(0x28), Some(0x44), Some(0x89), Some(0xC7), Some(0xE8),
        ],
    )?;
    let call_site = p_seat_fn + 0x4C;
    let get_seat_mgr_owner = if call_site + 5 <= size && mem[call_site] == 0xE8 {
        let rel = i32::from_le_bytes(mem[call_site + 1..call_site + 5].try_into().ok()?);
        (base + call_site + 5).wrapping_add_signed(rel as isize)
    } else {
        base + 0x4EB_3780
    };

    let get_ped_in_seat = base
        + aob_scan(
            mem,
            &[
                Some(0x83), Some(0xFA), Some(0x0F), Some(0x77), Some(0x5F), Some(0x89), Some(0xD0),
                Some(0x8B), Some(0x54), Some(0x81), Some(0x44), Some(0x48), Some(0x81), Some(0xFA),
                Some(0xFF), Some(0xFF), Some(0x01), Some(0x00), Some(0x75), Some(0x03), Some(0x31),
                Some(0xC0), Some(0xC3),
            ],
        )?;

    let get_phys_comp = base
        + aob_scan(
            mem,
            &[
                Some(0xB8), Some(0x11), Some(0x05), Some(0x00), Some(0x00), Some(0x48), Some(0x8D),
                Some(0x15), None, None, None, None, Some(0xC4), Some(0xE2), Some(0x78), Some(0xF7),
                Some(0xC1), Some(0x4C), Some(0x69), Some(0xC0), Some(0x38), Some(0x02), Some(0x00),
                Some(0x00),
            ],
        )?;

    let get_vel = base
        + aob_scan(
            mem,
            &[
                Some(0x41), Some(0x57), Some(0x41), Some(0x56), Some(0x41), Some(0x55), Some(0x41),
                Some(0x54), Some(0x56), Some(0x57), Some(0x55), Some(0x53), Some(0x48), Some(0x81),
                Some(0xEC), Some(0xF8), Some(0x00), Some(0x00), Some(0x00), Some(0xC5), Some(0xF8),
                Some(0x29), Some(0xBC), Some(0x24), Some(0xE0), Some(0x00), Some(0x00), Some(0x00),
            ],
        )?;

    let ang_vel = base
        + aob_scan(
            mem,
            &[
                Some(0x41), Some(0x57), Some(0x41), Some(0x56), Some(0x41), Some(0x55), Some(0x41),
                Some(0x54), Some(0x56), Some(0x57), Some(0x55), Some(0x53), Some(0x48), Some(0x81),
                Some(0xEC), Some(0x88), Some(0x00), Some(0x00), Some(0x00), Some(0xC5), Some(0xF8),
                Some(0x29), Some(0x74), Some(0x24), Some(0x70),
            ],
        )?;

    let get_veh_comp = base
        + aob_scan(
            mem,
            &[
                Some(0x89), Some(0xC8), Some(0x25), Some(0x00), Some(0x00), Some(0x3E), Some(0x00),
                Some(0x3D), Some(0x00), Some(0x00), Some(0x04), Some(0x00), Some(0x75), Some(0x3A),
                Some(0x81), Some(0xE1), Some(0xFF), Some(0xFF), Some(0x01), Some(0x00), Some(0x0F),
                Some(0xAF), Some(0x0D), None, None, None, None, Some(0x48), Some(0x8B), Some(0x05),
                None, None, None, None, Some(0x83), Some(0xC1), Some(0x32),
            ],
        )?;

    let set_left_stick = base
        + aob_scan(
            mem,
            &[
                Some(0x56), Some(0x48), Some(0x83), Some(0xEC), Some(0x60), Some(0xC5), Some(0x78),
                Some(0x29), Some(0x44), Some(0x24), Some(0x50), Some(0xC5), Some(0xF8), Some(0x29),
                Some(0x7C), Some(0x24), Some(0x40),
            ],
        )?;

    let speed_steer_curve = aob_scan(
        mem,
        &[
            Some(0x48), Some(0x83), Some(0xEC), Some(0x48), Some(0xC5), Some(0xF8), Some(0x29),
            Some(0x7C), Some(0x24), Some(0x30), Some(0xC5), Some(0xF8), Some(0x29), Some(0x74),
            Some(0x24), Some(0x20), Some(0xC5), Some(0xEA), Some(0x59), Some(0x1D), None, None,
            None, None, Some(0xC5), Some(0xC0), Some(0x57), Some(0xFF), Some(0xC5), Some(0xF8),
            Some(0x28), Some(0xF0),
        ],
    )
    .map(|off| base + off);

    if let Some(off) = aob_scan(
        mem,
        &[
            Some(0x41), Some(0x56), Some(0x56), Some(0x57), Some(0x55), Some(0x53), Some(0x48),
            Some(0x83), Some(0xEC), Some(0x30), Some(0xC5), Some(0xF8), Some(0x29), Some(0x74),
            Some(0x24), Some(0x20), Some(0x48), Some(0x85), Some(0xC9), Some(0x74), Some(0x71),
            Some(0xC5), Some(0xF8), Some(0x28), Some(0xF3), Some(0x44), Some(0x89), Some(0xC3),
            Some(0x89), Some(0xD5),
        ],
    ) {
        SET_ENGINE_ON_FN.store(base + off, Ordering::Relaxed);
        log_msg(&format!("SetVehicleEngineOnInternal found at {:#x}", base + off));
    }

    Some(Addrs {
        g_local_ped,
        ped_get_veh,
        get_seat_mgr_owner,
        get_ped_in_seat,
        get_phys_comp,
        get_vel,
        ang_vel,
        get_veh_comp,
        set_left_stick,
        speed_steer_curve,
    })
}

unsafe extern "C" fn hook_set_left_stick(io_pad: *mut u8) {
    let orig: unsafe extern "C" fn(*mut u8) = unsafe { std::mem::transmute(ORIG_SET_LEFT_STICK) };
    unsafe { orig(io_pad) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    camera::tick_view_mode();
    let cmd = gearbox::take_engine_cmd();
    if cmd != 0 && DRIVING_ACTIVE.load(Ordering::Relaxed) {
        let veh = CUR_VEH_PTR.load(Ordering::Relaxed);
        let engine_fn = SET_ENGINE_ON_FN.load(Ordering::Relaxed);
        if ptr_ok(veh) && engine_fn != 0 {
            let f: unsafe extern "C" fn(*const u8, bool, bool, f32, bool) =
                unsafe { std::mem::transmute(engine_fn) };
            if cmd == 1 {
                unsafe { f(veh as *const u8, false, true, -1.0, true) };
            } else if cmd == 2 {
                unsafe { f(veh as *const u8, true, true, -1.0, false) };
            }
        }
    }
    if !io_pad.is_null() && CONNECTED.load(Ordering::Relaxed) && DRIVING_ACTIVE.load(Ordering::Relaxed) && WHEEL_ENABLED.load(Ordering::Relaxed) && !gearbox::is_sim_paused()
    {
        // Let controller right stick pan the camera freely without camera follow fighting it.
        let rx = unsafe { *(io_pad.add(0x40) as *const f32) };
        let ry = unsafe { *(io_pad.add(0x44) as *const f32) };
        if rx.is_finite() && ry.is_finite() && (rx.abs() > 0.08 || ry.abs() > 0.08) {
            camera::notify_user_orbit();
        }

        let linear = f32::from_bits(LINEAR_STEER_BITS.load(Ordering::Relaxed));
        if linear.abs() > 0.002 {
            // Gentle high-speed steering boost (up to 1.45x at 145+ km/h) to cure understeer without twitchiness.
            let spd = f32::from_bits(menu::LIVE_SPEED_BITS.load(Ordering::Relaxed));
            let hi_spd_boost = 1.0 + ((spd - 14.0) / 26.0).clamp(0.0, 1.0) * 0.45;
            let out_steer = (linear * hi_spd_boost).clamp(-1.0, 1.0);
            unsafe { *(io_pad.add(0x38) as *mut f32) = out_steer };
            static LOG_STICK: AtomicBool = AtomicBool::new(false);
            if !LOG_STICK.swap(true, Ordering::Relaxed) {
                log_msg(&format!("hook_set_left_stick active linear={out_steer:.3}"));
            }
        }
        if ANALOG_MODE_ACTIVE.load(Ordering::Relaxed) {
            let gas = f32::from_bits(ANALOG_GAS_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            let brk = f32::from_bits(ANALOG_BRAKE_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            unsafe {
                let lt_ptr = io_pad.add(0x48) as *mut f32;
                let rt_ptr = io_pad.add(0x4C) as *mut f32;
                let tc_cap = f32::from_bits(TC_CAP_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                let abs_cap = f32::from_bits(ABS_CAP_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                let lt_val = (*lt_ptr).max(brk).min(abs_cap);
                let rt_val = (*rt_ptr).max(gas).min(tc_cap);
                *lt_ptr = lt_val;
                *rt_ptr = rt_val;
                let btns = io_pad.add(0x30) as *mut u32;
                if lt_val > 0.05 {
                    *btns |= 1 << 0;
                }
                if rt_val > 0.05 {
                    *btns |= 1 << 1;
                }
            }
        }

        unsafe {
            let btns = io_pad.add(0x30) as *mut u32;
            let hb_f = f32::from_bits(ANALOG_HANDBRAKE_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            if hb_f > 0.06 {
                if hb_f > 0.10 {
                    *btns |= 1 << 3; // RB
                }
                *(io_pad.add(0x54) as *mut f32) = (*(io_pad.add(0x54) as *const f32)).max(hb_f);
            }
            if PAD_HORN.load(Ordering::Relaxed) {
                *btns |= 1 << 9; // L3
                *(io_pad.add(0x6C) as *mut f32) = 1.0;
            }
            if PAD_LIGHTS.load(Ordering::Relaxed) {
                *btns |= 1 << 13; // DPad Right
                *(io_pad.add(0x7C) as *mut f32) = 1.0;
            }
        }
    }
    }));
}

fn install_left_stick_hook(target: usize) {
    let tramp = unsafe {
        VirtualAlloc(None, 64, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
    } as *mut u8;
    if tramp.is_null() {
        return;
    }
    let jump_abs = |dst: usize| -> [u8; 14] {
        let mut b = [0xFF, 0x25, 0x00, 0x00, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
        b[6..14].copy_from_slice(&(dst as u64).to_le_bytes());
        b
    };
    unsafe {
        std::ptr::copy_nonoverlapping(target as *const u8, tramp, 17);
        let back = jump_abs(target + 17);
        std::ptr::copy_nonoverlapping(back.as_ptr(), tramp.add(17), 14);
        ORIG_SET_LEFT_STICK = tramp as usize;

        let mut patch = [0x90u8; 17];
        patch[..14].copy_from_slice(&jump_abs(hook_set_left_stick as *const () as usize));
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        if VirtualProtect(target as *const c_void, patch.len(), PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), target as *mut u8, patch.len());
            let _ = VirtualProtect(target as *const c_void, patch.len(), old, &mut old);
            LEFT_STICK_HOOKED.store(true, Ordering::Release);
            log_msg("WheelFFB: ioPad::SetLeftStick hooked");
        }
    }
}

unsafe extern "C" fn hook_speed_steer(x0: f32, x1: f32, x2: f32, x3: f32) -> f32 {
    let orig: unsafe extern "C" fn(f32, f32, f32, f32) -> f32 =
        unsafe { std::mem::transmute(ORIG_SPEED_STEER) };
    let out = unsafe { orig(x0, x1, x2, x3) };
    if CONNECTED.load(Ordering::Relaxed) && DRIVING_ACTIVE.load(Ordering::Relaxed) && WHEEL_ENABLED.load(Ordering::Relaxed) {
        let raw = f32::from_bits(RAW_STEER_BITS.load(Ordering::Relaxed));
        if raw.abs() > 0.01 && x0.abs() > 0.01 && x0.signum() == raw.signum() {
            // 100% bypass of GTA's high-speed steering reduction so high-speed turns stay responsive.
            return x0;
        }
    }
    out
}

fn install_speed_steer_hook(target: usize) {
    let tramp = unsafe {
        VirtualAlloc(None, 64, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
    } as *mut u8;
    if tramp.is_null() {
        return;
    }
    let jump_abs = |dst: usize| -> [u8; 14] {
        let mut b = [0xFF, 0x25, 0x00, 0x00, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
        b[6..14].copy_from_slice(&(dst as u64).to_le_bytes());
        b
    };
    unsafe {
        std::ptr::copy_nonoverlapping(target as *const u8, tramp, 16);
        let back = jump_abs(target + 16);
        std::ptr::copy_nonoverlapping(back.as_ptr(), tramp.add(16), 14);
        ORIG_SPEED_STEER = tramp as usize;

        let mut patch = [0x90u8; 16];
        patch[..14].copy_from_slice(&jump_abs(hook_speed_steer as *const () as usize));
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        if VirtualProtect(target as *const c_void, patch.len(), PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), target as *mut u8, patch.len());
            let _ = VirtualProtect(target as *const c_void, patch.len(), old, &mut old);
            SPEED_STEER_HOOKED.store(true, Ordering::Release);
            log_msg("WheelFFB: speed_steer_curve hooked (high-speed steering unlocked)");
        }
    }
}

#[inline]
fn ptr_ok(p: usize) -> bool {
    p >= 0x1_0000 && p < 0x7FFF_FFFF_FFFF && (p & 3) == 0
}

unsafe fn read_telemetry(a: &Addrs) -> WheelTelemetry {
    CUR_VEH_PTR.store(0, Ordering::Relaxed);
    unsafe {
        let ped = *(a.g_local_ped as *const *const u8);
        if !ptr_ok(ped as usize) {
            return WheelTelemetry::default();
        }
        let ped_ecs_id = *(ped.add(0x9C) as *const u32);
        if (ped_ecs_id & 0x3E_0000) != 0x6_0000 {
            return WheelTelemetry::default();
        }
        let ped_get_veh: unsafe extern "C" fn(u32) -> *const u8 = std::mem::transmute(a.ped_get_veh);
        let veh = ped_get_veh(ped_ecs_id);
        if !ptr_ok(veh as usize) {
            return WheelTelemetry::default();
        }
        static LOG_VEH: AtomicBool = AtomicBool::new(false);
        let first_veh = !LOG_VEH.swap(true, Ordering::Relaxed);
        if first_veh {
            log_msg(&format!("telem: veh={:#x}", veh as usize));
        }

        static LAST_FAIL: AtomicU32 = AtomicU32::new(0);
        let log_fail = |code: u32, msg: &str| {
            if LAST_FAIL.swap(code, Ordering::Relaxed) != code {
                log_msg(msg);
            }
        };

        let veh_ecs_id = *(veh.add(0x9C) as *const u32);
        if (veh_ecs_id & 0x3E_0000) != 0x4_0000 {
            log_fail(1, &format!("telem fail: veh_ecs_id={veh_ecs_id:#x}"));
            return WheelTelemetry::default();
        }
        let get_seat_mgr_owner: unsafe extern "C" fn(u32) -> *const u8 =
            std::mem::transmute(a.get_seat_mgr_owner);
        let seat_owner = get_seat_mgr_owner(veh_ecs_id);
        if !ptr_ok(seat_owner as usize) {
            log_fail(2, &format!("telem fail: seat_owner={:#x}", seat_owner as usize));
            return WheelTelemetry::default();
        }
        let get_ped_in_seat: unsafe extern "C" fn(*const u8, i32) -> *const u8 =
            std::mem::transmute(a.get_ped_in_seat);
        let driver = get_ped_in_seat(seat_owner.add(0x40), 0);
        if driver != ped {
            log_fail(3, &format!("telem fail: driver={:#x} != ped={:#x}", driver as usize, ped as usize));
            return WheelTelemetry::default();
        }
        let get_phys_comp: unsafe extern "C" fn(u32) -> *const u8 = std::mem::transmute(a.get_phys_comp);
        let get_veh_comp: unsafe extern "C" fn(u32) -> *const u8 = std::mem::transmute(a.get_veh_comp);
        let phys_comp = get_phys_comp(veh_ecs_id);
        let veh_comp = get_veh_comp(veh_ecs_id);
        if !ptr_ok(phys_comp as usize) || !ptr_ok(veh_comp as usize) {
            log_fail(4, &format!("telem fail: phys={:#x} veh_comp={:#x}", phys_comp as usize, veh_comp as usize));
            return WheelTelemetry::default();
        }
        CUR_VEH_PTR.store(veh as usize, Ordering::Relaxed);
        let archetype = *(veh.add(0x20) as *const usize);
        let model_hash = if ptr_ok(archetype) {
            *((archetype as *const u8).add(0x60) as *const u64)
        } else {
            0
        };
        let ph_inst = (*(phys_comp.add(0x08) as *const usize)) & !0xFusize;
        let (mut vel_w, mut ang_l) = if ptr_ok(ph_inst) {
            let ph_collider = *((ph_inst as *const u8).add(0x38) as *const *const u8);
            if ptr_ok(ph_collider as usize) && (*ph_collider.add(0x1A) & 0x20) == 0 {
                let ph_state = *(ph_collider.add(0x28) as *const *const u8);
                if ptr_ok(ph_state as usize) {
                    (
                        *(ph_state.add(0x80) as *const Vec4),
                        *(ph_state.add(0x90) as *const Vec4),
                    )
                } else {
                    (Vec4::default(), Vec4::default())
                }
            } else {
                (Vec4::default(), Vec4::default())
            }
        } else {
            (Vec4::default(), Vec4::default())
        };
        LAST_FAIL.store(0, Ordering::Relaxed);

        let right = *(veh.add(0x40) as *const Vec4);
        let forward = *(veh.add(0x50) as *const Vec4);
        let pos = *(veh.add(0x70) as *const Vec4);

        // Fallback: if ph_state returned zero velocity, derive world velocity & yaw rate only when transform actually advances.
        static PREV_VEH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static PREV_TIME_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static PREV_POS: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([0.0; 4]);
        static VEL_CACHE: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([0.0; 4]);
        static START_TELEM: std::sync::LazyLock<std::time::Instant> =
            std::sync::LazyLock::new(std::time::Instant::now);
        let now_ms = START_TELEM.elapsed().as_millis() as u64;
        let cur_yaw = (-forward.x).atan2(forward.y);
        let prev_veh = PREV_VEH.swap(veh as usize, Ordering::Relaxed);
        if vel_w.x == 0.0 && vel_w.y == 0.0 && vel_w.z == 0.0 {
            if let (Ok(mut pp), Ok(mut vc)) = (PREV_POS.lock(), VEL_CACHE.lock()) {
                if prev_veh != veh as usize {
                    *pp = [pos.x, pos.y, pos.z, cur_yaw];
                    *vc = [0.0; 4];
                    PREV_TIME_MS.store(now_ms, Ordering::Relaxed);
                } else {
                    let prev_ms = PREV_TIME_MS.load(Ordering::Relaxed);
                    let dt = (now_ms.saturating_sub(prev_ms) as f32) / 1000.0;
                    let dx = pos.x - pp[0];
                    let dy = pos.y - pp[1];
                    let dz = pos.z - pp[2];
                    let moved = (dx * dx + dy * dy + dz * dz) > 1e-7;
                    let mut dyaw = cur_yaw - pp[3];
                    while dyaw > std::f32::consts::PI {
                        dyaw -= std::f32::consts::TAU;
                    }
                    while dyaw < -std::f32::consts::PI {
                        dyaw += std::f32::consts::TAU;
                    }
                    if (moved || dyaw.abs() > 1e-4) && (0.016..0.30).contains(&dt) {
                        let vx = (dx / dt).clamp(-80.0, 80.0);
                        let vy = (dy / dt).clamp(-80.0, 80.0);
                        let vz = (dz / dt).clamp(-80.0, 80.0);
                        let wz = (dyaw / dt).clamp(-5.0, 5.0);
                        // Heavy smoothing on frame-stepped velocity/yaw so 250 Hz FFB has zero spikes.
                        vc[0] = vc[0] * 0.78 + vx * 0.22;
                        vc[1] = vc[1] * 0.78 + vy * 0.22;
                        vc[2] = vc[2] * 0.78 + vz * 0.22;
                        vc[3] = vc[3] * 0.80 + wz * 0.20;
                        *pp = [pos.x, pos.y, pos.z, cur_yaw];
                        PREV_TIME_MS.store(now_ms, Ordering::Relaxed);
                    } else if dt >= 0.22 {
                        for x in vc.iter_mut() {
                            *x *= 0.85;
                        }
                        *pp = [pos.x, pos.y, pos.z, cur_yaw];
                        PREV_TIME_MS.store(now_ms, Ordering::Relaxed);
                    }
                    vel_w.x = vc[0];
                    vel_w.y = vc[1];
                    vel_w.z = vc[2];
                    if ang_l.z == 0.0 {
                        ang_l.z = vc[3];
                    }
                }
            }
        } else if let (Ok(mut pp), Ok(mut vc)) = (PREV_POS.lock(), VEL_CACHE.lock()) {
            *pp = [pos.x, pos.y, pos.z, cur_yaw];
            *vc = [vel_w.x, vel_w.y, vel_w.z, ang_l.z];
            PREV_TIME_MS.store(now_ms, Ordering::Relaxed);
        }

        let v_fwd_raw = vel_w.x * forward.x + vel_w.y * forward.y + vel_w.z * forward.z;
        let v_lat_raw = vel_w.x * right.x + vel_w.y * right.y + vel_w.z * right.z;
        let yaw_raw = ang_l.z;

        // Glitch-reject + low-pass filter telemetry so 1-frame ph_state spikes/drops never jerk FFB or camera.
        static SMOOTH_TELEM: std::sync::Mutex<[f32; 5]> = std::sync::Mutex::new([0.0; 5]); // v_fwd, v_lat, yaw, vx, vy
        static SMOOTH_VEH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static GLITCH_HOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let (v_fwd, v_lat, yaw_rate, vel_x_clean, vel_y_clean) =
            if let Ok(mut st) = SMOOTH_TELEM.lock() {
                if SMOOTH_VEH.swap(veh as usize, Ordering::Relaxed) != veh as usize {
                    *st = [v_fwd_raw, v_lat_raw, yaw_raw, vel_w.x, vel_w.y];
                    GLITCH_HOLD.store(0, Ordering::Relaxed);
                } else {
                    let prev_spd = (st[0] * st[0] + st[1] * st[1]).sqrt();
                    let raw_spd = (v_fwd_raw * v_fwd_raw + v_lat_raw * v_lat_raw).sqrt();
                    let sudden_drop = prev_spd > 8.0 && raw_spd < prev_spd * 0.65;
                    let hold = GLITCH_HOLD.load(Ordering::Relaxed);
                    if sudden_drop && hold < 20 {
                        // Hold previous clean velocity for up to ~80ms when ph_state transiently drops/zeroes.
                        GLITCH_HOLD.store(hold + 1, Ordering::Relaxed);
                    } else {
                        GLITCH_HOLD.store(0, Ordering::Relaxed);
                        let clamp_step = |prev: f32, raw: f32, max_d: f32| -> f32 {
                            let d = (raw - prev).clamp(-max_d, max_d);
                            prev * 0.80 + (prev + d) * 0.20
                        };
                        st[0] = clamp_step(st[0], v_fwd_raw, 3.0);
                        st[1] = clamp_step(st[1], v_lat_raw, 1.0);
                        st[2] = clamp_step(st[2], yaw_raw, 0.30);
                        st[3] = clamp_step(st[3], vel_w.x, 3.0);
                        st[4] = clamp_step(st[4], vel_w.y, 3.0);
                    }
                }
                (st[0], st[1], st[2], st[3], st[4])
            } else {
                (v_fwd_raw, v_lat_raw, yaw_raw, vel_w.x, vel_w.y)
            };

        let num_wheels = *(veh_comp.add(0x94) as *const u32);
        let wheels_ptr = *(veh_comp.add(0x98) as *const *const *const u8);
        let veh_kind = *veh.add(0xFA);
        let is_boat = (9..=11).contains(&veh_kind);
        let roll = right.z.clamp(-1.0, 1.0).asin();
        let pitch = forward.z.clamp(-1.0, 1.0).asin();
        let mut out = WheelTelemetry {
            valid: true,
            v_fwd,
            v_lat,
            yaw_rate,
            fwd_x: forward.x,
            fwd_y: forward.y,
            vel_x: vel_x_clean,
            vel_y: vel_y_clean,
            pos_x: pos.x,
            pos_y: pos.y,
            num_wheels,
            model_hash,
            is_boat,
            roll,
            pitch,
            vz: vel_w.z,
            ..Default::default()
        };
        if !wheels_ptr.is_null() {
            let count = (num_wheels as usize).min(4);
            for i in 0..count {
                let w = *wheels_ptr.add(i);
                if w.is_null() {
                    continue;
                }
                let contact_handle = *(w.add(0xA0) as *const u64);
                let skid1 = *(w.add(0x84) as *const f32);
                let skid2 = *(w.add(0x8C) as *const f32);
                let offroad = *w.add(0xBC) != 0;
                let susp_comp = *(w.add(0x940) as *const f32);
                let slip_lat = *(w.add(0xBB4) as *const f32);
                let flags = *(w.add(0x1190) as *const u64);
                out.skid[i] = skid1.abs().max(skid2.abs());
                out.offroad[i] = offroad;
                out.susp_comp[i] = susp_comp.clamp(0.0, 1.0);
                out.slip_lat[i] = slip_lat;
                out.grounded[i] = (flags & 0x8) != 0 || contact_handle != 0;
                // Water depth (0x13D8), rain puddle hash (0x139C == 0x600D_74FE),
                // and flat/burst/missing wheel offsets (research credited to kipavy/gta6-wheel).
                let water_depth = *(w.add(0x13D8) as *const f32);
                let surf_hash = *(w.add(0x139C) as *const u32);
                out.water[i] = (flags & 0x1_0000) != 0
                    || (water_depth.is_finite() && water_depth > 0.02)
                    || surf_hash == 0x600D_74FE;
                let integrity = *(w.add(0x12D0) as *const f32);
                let burst_mark = *(w.add(0x12CC) as *const f32);
                let missing = (flags & (1u64 << 31)) != 0;
                out.flat[i] = missing
                    || (integrity.is_finite()
                        && burst_mark.is_finite()
                        && integrity < 0.5
                        && (0.5..=3.0).contains(&burst_mark));
            }
        }
        out
    }
}

#[repr(C)]
struct JoyInfoEx {
    dw_size: u32,
    dw_flags: u32,
    dw_xpos: u32,
    dw_ypos: u32,
    dw_zpos: u32,
    dw_rpos: u32,
    dw_upos: u32,
    dw_vpos: u32,
    dw_buttons: u32,
    dw_button_number: u32,
    dw_pov: u32,
    dw_reserved1: u32,
    dw_reserved2: u32,
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn joyGetPosEx(uJoyID: u32, pji: *mut JoyInfoEx) -> u32;
}

fn read_winmm_steer(joy_id: u32) -> f32 {
    let mut ji = JoyInfoEx {
        dw_size: size_of::<JoyInfoEx>() as u32,
        dw_flags: 0x01, // JOY_RETURNX
        dw_xpos: 32767,
        dw_ypos: 0,
        dw_zpos: 0,
        dw_rpos: 0,
        dw_upos: 0,
        dw_vpos: 0,
        dw_buttons: 0,
        dw_button_number: 0,
        dw_pov: 0,
        dw_reserved1: 0,
        dw_reserved2: 0,
    };
    if unsafe { joyGetPosEx(joy_id, &mut ji) } == 0 {
        ((ji.dw_xpos as f32 - 32767.5) / 32767.5).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn send_key(scancode: u16, down: bool) {
    let mut flags = KEYEVENTF_SCANCODE;
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: Default::default(),
                wScan: scancode,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[inp], size_of::<INPUT>() as i32) };
}

fn send_ext_key(scancode: u16, down: bool) {
    let mut flags = KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY;
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: Default::default(),
                wScan: scancode,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[inp], size_of::<INPUT>() as i32) };
}

fn apply_learn_result(cfg: &mut Config, target: LearnTarget, ax: Option<config::AxisBind>, btn: Option<config::ButtonBind>) {
    match target {
        LearnTarget::Steer => if let Some(b) = ax { cfg.bind_steer = Some(b); },
        LearnTarget::Gas => if let Some(b) = ax { cfg.bind_gas = Some(b); },
        LearnTarget::Brake => if let Some(b) = ax { cfg.bind_brake = Some(b); },
        LearnTarget::Clutch => if let Some(b) = ax { cfg.bind_clutch = Some(b); },
        LearnTarget::Handbrake => {
            if let Some(b) = ax {
                cfg.bind_handbrake_axis = Some(b);
                cfg.bind_handbrake = None;
            } else if let Some(b) = btn {
                cfg.bind_handbrake = Some(b);
                cfg.bind_handbrake_axis = None;
            }
        }
        LearnTarget::ShiftUp => if let Some(b) = btn { cfg.bind_shift_up = Some(b); },
        LearnTarget::ShiftDown => if let Some(b) = btn { cfg.bind_shift_down = Some(b); },
        LearnTarget::ClutchBtn => if let Some(b) = btn { cfg.bind_clutch_btn = Some(b); },
        LearnTarget::Starter => if let Some(b) = btn { cfg.bind_starter = Some(b); },
        LearnTarget::Horn => if let Some(b) = btn { cfg.bind_horn = Some(b); },
        LearnTarget::Lights => if let Some(b) = btn { cfg.bind_lights = Some(b); },
        LearnTarget::Cruise => if let Some(b) = btn { cfg.bind_cruise = Some(b); },
        LearnTarget::CruiseUp => if let Some(b) = btn { cfg.bind_cruise_up = Some(b); },
        LearnTarget::CruiseDown => if let Some(b) = btn { cfg.bind_cruise_down = Some(b); },
        LearnTarget::CenterView => if let Some(b) = btn { cfg.bind_center_view = Some(b); },
        LearnTarget::SignalLeft => if let Some(b) = btn { cfg.bind_signal_left = Some(b); },
        LearnTarget::SignalRight => if let Some(b) = btn { cfg.bind_signal_right = Some(b); },
        LearnTarget::Hazards => if let Some(b) = btn { cfg.bind_hazards = Some(b); },
        LearnTarget::LineLock => if let Some(b) = btn { cfg.bind_line_lock = Some(b); },
        LearnTarget::FlashLights => if let Some(b) = btn { cfg.bind_flash_lights = Some(b); },
        LearnTarget::LookLeft => if let Some(b) = btn { cfg.bind_look_left = Some(b); },
        LearnTarget::LookRight => if let Some(b) = btn { cfg.bind_look_right = Some(b); },
        LearnTarget::LookBack => if let Some(b) = btn { cfg.bind_look_back = Some(b); },
        LearnTarget::ZoneSetA => if let Some(b) = btn { cfg.bind_zone_a = Some(b); },
        LearnTarget::ZoneSetB => if let Some(b) = btn { cfg.bind_zone_b = Some(b); },
        LearnTarget::AutoReverse => if let Some(b) = btn { cfg.bind_auto_reverse = Some(b); },
        LearnTarget::Gear(idx) => if let Some(b) = btn && idx < 7 { cfg.bind_gears[idx] = Some(b); },
    }
}

fn read_h_shifter(devs: &[dinput::InputDevice], cfg: &Config) -> i32 {
    if cfg.bind_gears.iter().any(|b| b.is_some()) {
        for (idx, bind_opt) in cfg.bind_gears.iter().enumerate() {
            if let Some(bind) = bind_opt {
                if dinput::read_bound_button(devs, *bind) {
                    return idx as i32; // 0 = Reverse, 1..6 = Gears 1..6
                }
            }
        }
        return -1;
    }

    // Auto-detect common USB H-shifters & Logitech G-series shifters when unbound
    for d in devs.iter().skip(1) {
        let lower = d.name.to_ascii_lowercase();
        if lower.contains("shifter")
            || lower.contains("th8")
            || lower.contains("hgp")
            || lower.contains("ssh")
            || lower.contains("simjack")
            || lower.contains("arduino")
        {
            for g in 0..6 {
                if (d.state.rgbButtons[g] & 0x80) != 0 {
                    return (g + 1) as i32;
                }
            }
            if (d.state.rgbButtons[6] & 0x80) != 0 {
                return 0; // Reverse
            }
        }
    }
    if let Some(d0) = devs.first() {
        let lower = d0.name.to_ascii_lowercase();
        if lower.contains("g29") || lower.contains("g920") || lower.contains("g923") {
            for g in 0..6 {
                if (d0.state.rgbButtons[12 + g] & 0x80) != 0 {
                    return (g + 1) as i32;
                }
            }
            if (d0.state.rgbButtons[18] & 0x80) != 0 {
                return 0;
            }
        } else if lower.contains("g25") || lower.contains("g27") {
            for g in 0..6 {
                if (d0.state.rgbButtons[8 + g] & 0x80) != 0 {
                    return (g + 1) as i32;
                }
            }
            if (d0.state.rgbButtons[14] & 0x80) != 0 {
                return 0;
            }
        }
    }
    -1 // Neutral
}

fn auto_shift_buttons(devs: &[dinput::InputDevice]) -> (bool, bool) {
    // Common wheel paddle / sequential shifter buttons across Logitech/Thrustmaster/Moza/Fanatec
    let primary = &devs[0].state;
    let mut up = (primary.rgbButtons[4] & 0x80) != 0 || (primary.rgbButtons[14] & 0x80) != 0;
    let mut down = (primary.rgbButtons[5] & 0x80) != 0 || (primary.rgbButtons[15] & 0x80) != 0;
    if devs.len() > 1 {
        let sec = &devs[1].state;
        up |= (sec.rgbButtons[4] & 0x80) != 0 || (sec.rgbButtons[14] & 0x80) != 0;
        down |= (sec.rgbButtons[5] & 0x80) != 0 || (sec.rgbButtons[15] & 0x80) != 0;
    }
    (up, down)
}

fn worker() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let mut addrs = None;
    while !STOP_REQUESTED.load(Ordering::Acquire) {
        if let Some((base, size)) = find_title_module() {
            gearbox::install(base, size);
            steering::install(base, size);
            wheel_anim::install(base, size);
            camera::install(base, size);
            if let Some(a) = resolve_addrs(base, size) {
                install_left_stick_hook(a.set_left_stick);
                if let Some(ss) = a.speed_steer_curve {
                    install_speed_steer_hook(ss);
                }
                addrs = Some(a);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let Some(addrs) = addrs else {
        return;
    };

    let mut devs = dinput::init_devices();
    if devs.is_empty() {
        log_msg("WheelFFB: no DirectInput game controller detected");
        return;
    }

    let init_cfg = config::get_config();
    let damper_coeff = (init_cfg.damper * init_cfg.ffb_gain * DI_FFNOMINALMAX as f32) as i32;
    let mut ffb = FfbRig::new(&devs[0].dev, devs[0].has_ffb, damper_coeff);
    let wheel_leds = leds::WheelLeds::open();

    for (i, d) in devs.iter().enumerate() {
        log_msg(&format!(
            "WheelFFB dev[{i}]: '{}' ffb={} x_range=({},{})",
            d.name, d.has_ffb, d.x_range.0, d.x_range.1
        ));
    }
    CONNECTED.store(true, Ordering::Release);

    let mut pedal_mode = PedalCalib::Uncalibrated;
    let mut sec_pedal_mode = PedalCalib::Uncalibrated;
    let mut prev_susp = [0.0f32; 2];
    let mut prev_vfwd = 0.0f32;
    let mut prev_vlat = 0.0f32;
    let mut crash_kick = 0.0f32;
    let mut ffb_smooth = 0.0f32;
    let mut safety_filter = safety::FfbSafety::new();
    let mut simhub_bridge = simhub::SimHubBridge::new(init_cfg.simhub_port);
    let mut cf_out_smooth = 0.0f32;
    let mut last_ffb_ts = std::time::Instant::now();
    let mut prev_starter = false;
    let mut prev_auto_rev = false;
    let mut prev_np5 = false;
    let mut prev_np8 = false;
    let mut prev_np2 = false;
    let mut prev_np6 = false;
    let mut prev_np4 = false;
    let mut prev_np_sub = false;
    let mut prev_np_add = false;
    let mut prev_np_mul = false;
    let mut ffb_hist_tick: u32 = 0;
    let mut prev_up = false;
    let mut prev_down = false;
    let mut gas_held = false;
    let mut brake_held = false;
    let mut hb_held = false;
    let mut horn_held = false;
    let mut prev_lights = false;
    let mut lights_release_at: Option<std::time::Instant> = None;
    let mut prev_cruise = false;
    let mut prev_center_view = false;
    let mut prev_fov_dec = false;
    let mut prev_fov_inc = false;
    let mut prev_fov_rst = false;
    let mut prev_seat_up = false;
    let mut prev_seat_dn = false;
    let mut prev_seat_fw = false;
    let mut prev_seat_bk = false;
    let mut cruise_target_ms = 0.0f32;

    let mut prev_valid = false;
    let mut gas_acc: f32 = 0.0;
    let mut brk_acc: f32 = 0.0;
    let mut prev_menu_open = false;
    let mut last_rescan = std::time::Instant::now();
    let mut last_preset_model: u64 = 0;
    let mut prev_grind_sfx = false;
    let mut prev_crank_sfx = false;
    let mut prev_sig_blink = false;
    let mut prev_hb_sfx = false;
    let mut hb_acc: f32 = 0.0;
    let mut odo_accum_m: f32 = 0.0;
    let mut clip_ticks: u64 = 0;
    let mut total_ffb_ticks: u64 = 0;
    let mut ffb_test_state: (u32, std::time::Instant) = (0, std::time::Instant::now());
    sfx::ensure_started();

    while !STOP_REQUESTED.load(Ordering::Acquire) {
        // Hot-reconnect USB devices if unplugged or manually rescanned via F8.
        let manual_rescan = menu::RESCAN_DEVS_REQ.swap(false, Ordering::Relaxed);
        let lost_dev = dinput::any_device_lost(&devs)
            && last_rescan.elapsed() > Duration::from_secs(3);
        if manual_rescan || lost_dev {
            last_rescan = std::time::Instant::now();
            dinput::shutdown(&mut devs);
            let new_devs = dinput::init_devices();
            if !new_devs.is_empty() {
                devs = new_devs;
                let c_now = config::get_config();
                let d_coeff = (c_now.damper * c_now.ffb_gain * DI_FFNOMINALMAX as f32) as i32;
                ffb = FfbRig::new(&devs[0].dev, devs[0].has_ffb, d_coeff);
                log_msg(&format!("dinput: hot-reconnected {} device(s)", devs.len()));
            }
        }

        dinput::poll_all(&mut devs, ffb.damper_fx.as_ref(), ffb.cf_fx.as_ref());

        let menu_open = menu::MENU_OPEN.load(Ordering::Relaxed);
        if menu_open {
            let summary = dinput::summarize_active_inputs(&devs, !prev_menu_open);
            if !summary.is_empty()
                && let Ok(mut g) = menu::LIVE_INPUT_SUMMARY.lock()
            {
                *g = summary;
            }
        }
        prev_menu_open = menu_open;

        if let Some(target) = menu::take_pending_learn() {
            dinput::start_learn(target, &devs);
        }
        if let Some((target, ax, btn)) = dinput::check_learn_mode(&devs) {
            config::update_config(|c| apply_learn_result(c, target, ax, btn));
            menu::on_learn_completed(target);
        }

        let cfg = config::get_config();
        WHEEL_ENABLED.store(cfg.enabled, Ordering::Relaxed);
        let telem = unsafe { read_telemetry(&addrs) };
        if telem.valid && !prev_valid {
            log_msg(&format!(
                "WheelFFB: entered vehicle (v_fwd={:.2}, wheels={})",
                telem.v_fwd, telem.num_wheels
            ));
        }
        // Auto-apply per-vehicle driving preset when entering a car model with saved overrides.
        if telem.valid && telem.model_hash != 0 && telem.model_hash != last_preset_model {
            last_preset_model = telem.model_hash;
            if let Some(&drv) = cfg.veh_drive.get(&telem.model_hash) {
                config::update_config(|c| {
                    c.transmission = drv.transmission;
                    c.drift_mode = drv.drift_mode;
                    c.auto_blip = drv.auto_blip;
                    c.lock_angle = drv.lock_angle;
                    c.launch_rpm = drv.launch_rpm;
                });
                log_msg(&format!("preset: loaded driving preset for 0x{:016X}", telem.model_hash));
            }
        } else if !telem.valid {
            last_preset_model = 0;
        }
        prev_valid = telem.valid;
        DRIVING_ACTIVE.store(telem.valid, Ordering::Relaxed);

        // Steering (DirectInput primary; only fall back to winmm if no DirectInput device is bound/present)
        let di_steer = if let Some(bind) = cfg.bind_steer {
            dinput::read_bound_steer(&devs, bind)
        } else {
            let dev0 = &devs[0];
            let mid = (dev0.x_range.0 as f32 + dev0.x_range.1 as f32) * 0.5;
            let half = ((dev0.x_range.1 as f32 - dev0.x_range.0 as f32) * 0.5).max(1.0);
            ((dev0.state.lX as f32 - mid) / half).clamp(-1.0, 1.0)
        };
        let steer_norm = if !devs.is_empty() || di_steer.abs() > 0.002 {
            di_steer
        } else {
            read_winmm_steer(0)
        };
        let hw_angle = cfg.hw_angle.clamp(180.0, 1440.0);
        let auto_lock_deg = gearbox::player_lock_deg();
        let lock_angle = if cfg.auto_lock && auto_lock_deg >= 12.0 {
            (auto_lock_deg * 2.0 * 10.3).clamp(360.0, 1080.0)
        } else {
            cfg.lock_angle.clamp(180.0, 1080.0)
        };
        let unclamped_steer = steer_norm * (hw_angle / lock_angle);
        let raw_steer = unclamped_steer.clamp(-1.0, 1.0);
        RAW_STEER_BITS.store(raw_steer.to_bits(), Ordering::Relaxed);

        let shaped_steer = if raw_steer.abs() < 0.002 {
            0.0
        } else {
            // Slight progressive curve gives better turn-in authority at 100+ km/h on 900-deg wheels.
            raw_steer.signum() * raw_steer.abs().powf(0.78)
        };
        let linear = if shaped_steer.abs() < 0.002 {
            0.0
        } else {
            shaped_steer.signum()
                * (cfg.anti_deadzone + shaped_steer.abs() * (1.0 - cfg.anti_deadzone))
        };
        LINEAR_STEER_BITS.store(linear.to_bits(), Ordering::Relaxed);
        if telem.valid && raw_steer.abs() > 0.10 {
            static LOG_STEER: AtomicBool = AtomicBool::new(false);
            if !LOG_STEER.swap(true, Ordering::Relaxed) {
                log_msg(&format!(
                    "steer active: lX={} range=({},{}) raw={raw_steer:.3} linear={linear:.3}",
                    devs[0].state.lX, devs[0].x_range.0, devs[0].x_range.1
                ));
            }
        }

        // Progressive soft-lock endstop when wheel approaches/exceeds Steer Lock (Game).
        let wall = if unclamped_steer.abs() > 0.96 {
            unclamped_steer.signum() * ((unclamped_steer.abs() - 0.96) / 0.14).clamp(0.0, 1.0) * 0.95
        } else {
            0.0
        };

        // One-click Diagnostics Report Exporter (`WheelFFB_diag.txt`)
        if menu::DIAG_EXPORT_REQ.swap(false, Ordering::Relaxed) {
            let dir = config::INI_DIR
                .get()
                .cloned()
                .unwrap_or_else(|| PathBuf::from("."));
            let dev_list: Vec<String> = devs
                .iter()
                .enumerate()
                .map(|(i, d)| format!("  [{i}] '{}' has_ffb={}", d.name, d.has_ffb))
                .collect();
            let log_tail = std::fs::read_to_string(dir.join("WheelFFB.log"))
                .map(|s| {
                    let lines: Vec<&str> = s.lines().collect();
                    lines[lines.len().saturating_sub(60)..].join("\n")
                })
                .unwrap_or_else(|_| "(no log yet)".to_owned());
            let report = format!(
                "=== WheelFFB Diagnostics Report ===\n\
                 Version: 3.1.0\n\
                 Language: {} (resolved: {})\n\
                 Hooks: gearbox={} exact_link={} direct_steer={} cabin_wheel={} camera={}\n\
                 SimHub: enabled={} port={} | FFB smoothing: {:.2}\n\
                 Vehicle: hash=0x{:016X} lock={:.1}deg mass={:.0}kg class={} is_boat={}\n\
                 Transmission: {} | realistic_clutch={} | bite={:.2} | freewheel={} | hill_hold={}\n\
                 Pedal Calib: gas={:?} brake={:?} clutch={:?}\n\
                 Devices ({}):\n{}\n\
                 --- Last 60 Log Lines ---\n{}\n",
                crate::i18n::Language::from_i32(cfg.language).label(),
                crate::i18n::resolve(crate::i18n::Language::from_i32(cfg.language)).label(),
                gearbox::is_hooked(),
                gearbox::is_linked(),
                steering::is_hooked(),
                wheel_anim::is_hooked(),
                camera::is_hooked(),
                cfg.simhub_enabled,
                cfg.simhub_port,
                cfg.ffb_smoothing,
                telem.model_hash,
                gearbox::player_lock_deg(),
                gearbox::player_mass_kg(),
                menu::LIVE_VEH_CLASS.load(Ordering::Relaxed),
                telem.is_boat,
                cfg.transmission.label(),
                cfg.realistic_clutch,
                cfg.clutch_bite,
                cfg.freewheel,
                cfg.hill_hold,
                cfg.calib_gas,
                cfg.calib_brake,
                cfg.calib_clutch,
                devs.len(),
                dev_list.join("\n"),
                log_tail,
            );
            let _ = std::fs::write(dir.join("WheelFFB_diag.txt"), report);
            log_msg("diag: exported WheelFFB_diag.txt");
        }

        // One-Click Pedal Calibration Wizard (1.5s release -> 3.5s floor Gas/Brake/Clutch)
        {
            static CAL_START: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            static CAL_REST: std::sync::Mutex<[i32; 3]> = std::sync::Mutex::new([0; 3]);
            static CAL_PEAK: std::sync::Mutex<[i32; 3]> = std::sync::Mutex::new([0; 3]);
            static CAL_PEAK_D: std::sync::Mutex<[i32; 3]> = std::sync::Mutex::new([0; 3]);
            if menu::CALIB_REQ.swap(0, Ordering::Relaxed) == 1 {
                if let Ok(mut g) = CAL_START.lock() { *g = Some(std::time::Instant::now()); }
                if let Ok(mut g) = CAL_PEAK_D.lock() { *g = [0; 3]; }
                if let Ok(mut s) = menu::CALIB_STATUS.lock() {
                    *s = "Calib 1/2: RELEASE all pedals...".to_owned();
                }
            }
            let cal_t = CAL_START.lock().ok().and_then(|g| g.map(|t| t.elapsed().as_secs_f32()));
            if let Some(el) = cal_t {
                let binds = [cfg.bind_gas, cfg.bind_brake, cfg.bind_clutch];
                let raw_of = |b_opt: Option<config::AxisBind>| -> Option<i32> {
                    let b = b_opt?;
                    let d = devs.get(b.dev)?;
                    Some(dinput::axis_raw(&d.state, b.axis))
                };
                if el < 1.5 {
                    if let (Ok(mut r), Ok(mut p)) = (CAL_REST.lock(), CAL_PEAK.lock()) {
                        for i in 0..3 {
                            if let Some(v) = raw_of(binds[i]) {
                                r[i] = v;
                                p[i] = v;
                            }
                        }
                    }
                    if let Ok(mut s) = menu::CALIB_STATUS.lock() {
                        *s = format!("Calib 1/2: RELEASE all pedals ({:.1}s)...", (1.5 - el).max(0.0));
                    }
                } else if el < 5.0 {
                    if let (Ok(r), Ok(mut p), Ok(mut pd)) = (CAL_REST.lock(), CAL_PEAK.lock(), CAL_PEAK_D.lock()) {
                        for i in 0..3 {
                            if let Some(v) = raw_of(binds[i]) {
                                let d = (v - r[i]).abs();
                                if d > pd[i] {
                                    pd[i] = d;
                                    p[i] = v;
                                }
                            }
                        }
                    }
                    if let Ok(mut s) = menu::CALIB_STATUS.lock() {
                        *s = format!("Calib 2/2: FLOOR Gas/Brake/Clutch ({:.1}s)...", (5.0 - el).max(0.0));
                    }
                } else {
                    if let (Ok(r), Ok(p), Ok(pd)) = (CAL_REST.lock(), CAL_PEAK.lock(), CAL_PEAK_D.lock()) {
                        config::update_config(|c| {
                            if c.bind_gas.is_some() && pd[0] > 500 { c.calib_gas = Some((r[0], p[0], c.pedal_deadzone.max(0.02))); }
                            if c.bind_brake.is_some() && pd[1] > 500 { c.calib_brake = Some((r[1], p[1], c.pedal_deadzone.max(0.02))); }
                            if c.bind_clutch.is_some() && pd[2] > 500 { c.calib_clutch = Some((r[2], p[2], c.pedal_deadzone.max(0.02))); }
                        });
                        config::save_config(&config::get_config());
                        log_msg("calib: pedal calibration complete & saved");
                    }
                    if let Ok(mut g) = CAL_START.lock() { *g = None; }
                    if let Ok(mut s) = menu::CALIB_STATUS.lock() {
                        *s = "Calibration saved! Ready to drive.".to_owned();
                    }
                }
            }
        }

        // Pedals & Handbrake (+ optional calibration + user-configurable deadzone)
        let apply_dz = |v: f32| -> f32 {
            let dz = cfg.pedal_deadzone.clamp(0.0, 0.15);
            if v <= dz { 0.0 } else { ((v - dz) / (1.0 - dz)).clamp(0.0, 1.0) }
        };
        let (raw_gas_p, raw_brk_p) = if let (Some(gb), Some(bb)) = (cfg.bind_gas, cfg.bind_brake) {
            (
                dinput::read_bound_pedal_calib(&devs, gb, cfg.calib_gas),
                dinput::read_bound_pedal_calib(&devs, bb, cfg.calib_brake),
            )
        } else if devs.len() > 1 {
            let (sg, sb) = dinput::map_pedals_auto(&mut sec_pedal_mode, devs[1].state.lY, devs[1].state.lRz);
            if !matches!(sec_pedal_mode, PedalCalib::Uncalibrated) {
                (sg, sb)
            } else {
                dinput::map_pedals_auto(&mut pedal_mode, devs[0].state.lY, devs[0].state.lRz)
            }
        } else {
            dinput::map_pedals_auto(&mut pedal_mode, devs[0].state.lY, devs[0].state.lRz)
        };
        let gas = apply_dz(raw_gas_p);
        let brake = apply_dz(raw_brk_p);

        let mut clutch = if let Some(cb) = cfg.bind_clutch {
            let v = dinput::read_bound_pedal_calib(&devs, cb, cfg.calib_clutch);
            if cfg.calib_clutch.is_some() { v } else { apply_dz(v) }
        } else if devs.len() > 1 {
            // Auto-calibrate G25 clutch on Slider0 (65535->0 inverted, ignoring 32768 uninitialized)
            let raw = dinput::axis_raw(&devs[1].state, AxisId::Slider0);
            if raw == 32768 {
                0.0
            } else {
                let norm = (65535 - raw) as f32 / 65535.0;
                apply_dz(norm)
            }
        } else {
            0.0
        };
        if let Some(cbtn) = cfg.bind_clutch_btn && dinput::read_bound_button(&devs, cbtn) {
            clutch = 1.0;
        }
        let starter_now = cfg.bind_starter.is_some_and(|b| dinput::read_bound_button(&devs, b));
        if starter_now && !prev_starter && telem.valid {
            gearbox::toggle_manual_engine();
        }
        prev_starter = starter_now;
        gearbox::set_starter_held(starter_now);
        let auto_rev_now = cfg.bind_auto_reverse.is_some_and(|b| dinput::read_bound_button(&devs, b));
        if auto_rev_now && !prev_auto_rev && telem.valid {
            config::update_config(|c| {
                c.transmission = match c.transmission {
                    config::TransmissionMode::Automatic => config::TransmissionMode::Sequential,
                    config::TransmissionMode::Sequential => config::TransmissionMode::Automatic,
                    config::TransmissionMode::HShifter => config::TransmissionMode::Automatic,
                };
            });
        }
        prev_auto_rev = auto_rev_now;
        if telem.valid {
            let horn_now = cfg.bind_horn.is_some_and(|b| dinput::read_bound_button(&devs, b));
            PAD_HORN.store(horn_now, Ordering::Relaxed);
            if horn_now != horn_held {
                horn_held = horn_now;
                send_key(0x12, horn_now); // E = Horn
            }
            let lights_now = cfg.bind_lights.is_some_and(|b| dinput::read_bound_button(&devs, b));
            if lights_now && !prev_lights {
                lights_release_at = Some(std::time::Instant::now() + Duration::from_millis(80));
                PAD_LIGHTS.store(true, Ordering::Relaxed);
                send_key(0x23, true); // H = Headlights
            }
            if let Some(until) = lights_release_at
                && std::time::Instant::now() >= until
            {
                lights_release_at = None;
                PAD_LIGHTS.store(false, Ordering::Relaxed);
                send_key(0x23, false);
            }
            prev_lights = lights_now;

            // Headlight Flash-to-Pass (double high-beam burst via H scancode 0x23)
            static PREV_FLASH: AtomicBool = AtomicBool::new(false);
            static FLASH_BUSY: AtomicBool = AtomicBool::new(false);
            let flash_now = cfg.bind_flash_lights.is_some_and(|b| dinput::read_bound_button(&devs, b));
            if flash_now && !PREV_FLASH.swap(true, Ordering::Relaxed) && !FLASH_BUSY.swap(true, Ordering::Relaxed) {
                std::thread::spawn(|| {
                    for _ in 0..2 {
                        send_key(0x23, true);
                        std::thread::sleep(Duration::from_millis(90));
                        send_key(0x23, false);
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    FLASH_BUSY.store(false, Ordering::Relaxed);
                });
            } else if !flash_now {
                PREV_FLASH.store(false, Ordering::Relaxed);
            }

            let cruise_btn = cfg.bind_cruise.is_some_and(|b| dinput::read_bound_button(&devs, b));
            let cruise_req = menu::CRUISE_TOGGLE_REQ.swap(false, Ordering::Relaxed)
                || (cruise_btn && !prev_cruise);
            prev_cruise = cruise_btn;
            if cruise_req {
                let next = !menu::CRUISE_ACTIVE.load(Ordering::Relaxed);
                if next && telem.v_fwd > 4.0 {
                    cruise_target_ms = telem.v_fwd;
                    menu::CRUISE_ACTIVE.store(true, Ordering::Relaxed);
                } else {
                    menu::CRUISE_ACTIVE.store(false, Ordering::Relaxed);
                }
            }
            static PREV_CRU_UP: AtomicBool = AtomicBool::new(false);
            static PREV_CRU_DN: AtomicBool = AtomicBool::new(false);
            let cu = cfg.bind_cruise_up.is_some_and(|b| dinput::read_bound_button(&devs, b));
            let cd = cfg.bind_cruise_down.is_some_and(|b| dinput::read_bound_button(&devs, b));
            if menu::CRUISE_ACTIVE.load(Ordering::Relaxed) {
                let step = 5.0 / 3.6;
                if cu && !PREV_CRU_UP.load(Ordering::Relaxed) {
                    cruise_target_ms = (cruise_target_ms + step).min(65.0);
                }
                if cd && !PREV_CRU_DN.load(Ordering::Relaxed) {
                    cruise_target_ms = (cruise_target_ms - step).max(5.5);
                }
            }
            PREV_CRU_UP.store(cu, Ordering::Relaxed);
            PREV_CRU_DN.store(cd, Ordering::Relaxed);
            let center_btn = cfg.bind_center_view.is_some_and(|b| dinput::read_bound_button(&devs, b));
            if center_btn && !prev_center_view {
                camera::request_recenter();
            }
            prev_center_view = center_btn;

            // Bindable turn signals (Left / Right / Hazards) with auto-cancel after completing a turn.
            static PREV_SIG_L: AtomicBool = AtomicBool::new(false);
            static PREV_SIG_R: AtomicBool = AtomicBool::new(false);
            static PREV_SIG_H: AtomicBool = AtomicBool::new(false);
            static SIG_ARMED: AtomicBool = AtomicBool::new(false);
            static SIG_REL_AT: std::sync::Mutex<Option<(u16, std::time::Instant)>> = std::sync::Mutex::new(None);
            let sl = cfg.bind_signal_left.is_some_and(|b| dinput::read_bound_button(&devs, b));
            let sr = cfg.bind_signal_right.is_some_and(|b| dinput::read_bound_button(&devs, b));
            let sh = cfg.bind_hazards.is_some_and(|b| dinput::read_bound_button(&devs, b));
            let cur_sig = menu::LIVE_SIGNAL_STATE.load(Ordering::Relaxed);
            if sl && !PREV_SIG_L.load(Ordering::Relaxed) {
                let next = if cur_sig == 1 { 0 } else { 1 };
                menu::LIVE_SIGNAL_STATE.store(next, Ordering::Relaxed);
                SIG_ARMED.store(false, Ordering::Relaxed);
                send_ext_key(0x4B, true);
                if let Ok(mut g) = SIG_REL_AT.lock() { *g = Some((0x4B, std::time::Instant::now() + Duration::from_millis(70))); }
            }
            if sr && !PREV_SIG_R.load(Ordering::Relaxed) {
                let next = if cur_sig == 2 { 0 } else { 2 };
                menu::LIVE_SIGNAL_STATE.store(next, Ordering::Relaxed);
                SIG_ARMED.store(false, Ordering::Relaxed);
                send_ext_key(0x4D, true);
                if let Ok(mut g) = SIG_REL_AT.lock() { *g = Some((0x4D, std::time::Instant::now() + Duration::from_millis(70))); }
            }
            if sh && !PREV_SIG_H.load(Ordering::Relaxed) {
                let next = if cur_sig == 3 { 0 } else { 3 };
                menu::LIVE_SIGNAL_STATE.store(next, Ordering::Relaxed);
                SIG_ARMED.store(false, Ordering::Relaxed);
            }
            PREV_SIG_L.store(sl, Ordering::Relaxed);
            PREV_SIG_R.store(sr, Ordering::Relaxed);
            PREV_SIG_H.store(sh, Ordering::Relaxed);
            if let Ok(mut g) = SIG_REL_AT.lock()
                && let Some((sc, until)) = *g
                && std::time::Instant::now() >= until
            {
                send_ext_key(sc, false);
                *g = None;
            }
            if cur_sig == 1 || cur_sig == 2 {
                if (cur_sig == 1 && raw_steer < -0.35) || (cur_sig == 2 && raw_steer > 0.35) {
                    SIG_ARMED.store(true, Ordering::Relaxed);
                } else if SIG_ARMED.load(Ordering::Relaxed) && raw_steer.abs() < 0.12 {
                    menu::LIVE_SIGNAL_STATE.store(0, Ordering::Relaxed);
                    SIG_ARMED.store(false, Ordering::Relaxed);
                }
            }
            // Realistic automotive turn-signal relay tick-tock synced with HUD blink phase (380 ms).
            let blink_now = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() / 380)
                .unwrap_or(0))
                % 2
                == 0;
            if cur_sig != 0 {
                if blink_now != prev_sig_blink {
                    prev_sig_blink = blink_now;
                    sfx::play(
                        if blink_now { sfx::Sfx::SignalTick } else { sfx::Sfx::SignalTock },
                        0.68,
                    );
                }
            } else {
                prev_sig_blink = false;
            }

            // Custom Drift/Sprint Zone hotkeys (Gate A / Gate B)
            static PREV_ZA: AtomicBool = AtomicBool::new(false);
            static PREV_ZB: AtomicBool = AtomicBool::new(false);
            let za = cfg.bind_zone_a.is_some_and(|b| dinput::read_bound_button(&devs, b));
            let zb = cfg.bind_zone_b.is_some_and(|b| dinput::read_bound_button(&devs, b));
            if za && !PREV_ZA.swap(true, Ordering::Relaxed) {
                zones::request_set_a();
            } else if !za {
                PREV_ZA.store(false, Ordering::Relaxed);
            }
            if zb && !PREV_ZB.swap(true, Ordering::Relaxed) {
                zones::request_set_b();
            } else if !zb {
                PREV_ZB.store(false, Ordering::Relaxed);
            }

            if brake > 0.08 || clutch > 0.45 || gearbox::is_stalled() {
                menu::CRUISE_ACTIVE.store(false, Ordering::Relaxed);
            }
        } else {
            menu::CRUISE_ACTIVE.store(false, Ordering::Relaxed);
            menu::LIVE_SIGNAL_STATE.store(0, Ordering::Relaxed);
            PAD_HORN.store(false, Ordering::Relaxed);
            PAD_LIGHTS.store(false, Ordering::Relaxed);
            if horn_held {
                horn_held = false;
                send_key(0x12, false);
            }
            if lights_release_at.take().is_some() {
                send_key(0x23, false);
            }
        }
        menu::LIVE_STEER_BITS.store(raw_steer.to_bits(), Ordering::Relaxed);
        menu::LIVE_GAS_BITS.store(gas.to_bits(), Ordering::Relaxed);
        menu::LIVE_BRAKE_BITS.store(brake.to_bits(), Ordering::Relaxed);
        menu::LIVE_CLUTCH_BITS.store(clutch.to_bits(), Ordering::Relaxed);

        // 0-100 km/h (0-60 mph) + 1/4-mile launch timer, live drift angle, score & combo
        let speed_now = (telem.v_fwd * telem.v_fwd + telem.v_lat * telem.v_lat).sqrt();
        if telem.valid && !telem.is_boat {
            let now_i = std::time::Instant::now();
            static LAST_PERF_TICK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            let dt = if let Ok(mut lt) = LAST_PERF_TICK.lock() {
                let d = lt.map_or(0.004, |t| now_i.duration_since(t).as_secs_f32().clamp(0.001, 0.05));
                *lt = Some(now_i);
                d
            } else {
                0.004
            };

            let drift_deg = if speed_now > 4.0 {
                telem.v_lat.abs().atan2(telem.v_fwd.max(2.0)).to_degrees().clamp(0.0, 89.0)
            } else {
                0.0
            };
            menu::LIVE_DRIFT_DEG_BITS.store(drift_deg.to_bits(), Ordering::Relaxed);

            // Drift Score & Combo counter + saved personal best
            static DRIFT_SCORE_ACC: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
            static DRIFT_COMBO_ST: AtomicU32 = AtomicU32::new(1);
            static DRIFT_LAST_SIGN: AtomicU32 = AtomicU32::new(0); // 0=none, 1=pos, 2=neg
            static DRIFT_LAST_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            if speed_now > 6.0 && drift_deg >= 12.0 {
                let sign_id = if telem.v_lat >= 0.0 { 1u32 } else { 2u32 };
                let prev_sign = DRIFT_LAST_SIGN.swap(sign_id, Ordering::Relaxed);
                let recent = DRIFT_LAST_AT
                    .lock()
                    .ok()
                    .is_some_and(|g| g.is_some_and(|t| now_i.duration_since(t).as_secs_f32() < 2.4));
                let mut combo = DRIFT_COMBO_ST.load(Ordering::Relaxed).max(1);
                if recent && prev_sign != 0 && prev_sign != sign_id {
                    combo = (combo + 1).min(4);
                    DRIFT_COMBO_ST.store(combo, Ordering::Relaxed);
                }
                if let Ok(mut g) = DRIFT_LAST_AT.lock() { *g = Some(now_i); }
                if let Ok(mut sc) = DRIFT_SCORE_ACC.lock() {
                    *sc += speed_now * drift_deg * (combo as f32) * dt * 0.25;
                    menu::LIVE_DRIFT_SCORE.store(*sc as u32, Ordering::Relaxed);
                }
                menu::LIVE_DRIFT_COMBO.store(combo, Ordering::Relaxed);
            } else {
                let expired = DRIFT_LAST_AT
                    .lock()
                    .ok()
                    .is_some_and(|g| g.is_some_and(|t| now_i.duration_since(t).as_secs_f32() >= 2.6));
                if expired {
                    let final_pts = if let Ok(mut sc) = DRIFT_SCORE_ACC.lock() {
                        let v = *sc as u32;
                        *sc = 0.0;
                        v
                    } else {
                        0
                    };
                    if let Ok(mut g) = DRIFT_LAST_AT.lock() { *g = None; }
                    DRIFT_LAST_SIGN.store(0, Ordering::Relaxed);
                    DRIFT_COMBO_ST.store(1, Ordering::Relaxed);
                    menu::LIVE_DRIFT_SCORE.store(0, Ordering::Relaxed);
                    menu::LIVE_DRIFT_COMBO.store(1, Ordering::Relaxed);
                    if final_pts > cfg.best_drift_score {
                        config::update_config(|c| c.best_drift_score = final_pts);
                        config::save_config(&config::get_config());
                        log_msg(&format!("drift: new personal best score {final_pts}"));
                    }
                }
            }

            // 0-100 km/h (0-60 mph) & Quarter-Mile (402.336 m) timer + trap speed
            static LAUNCH_START: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            static LAUNCH_DIST_M: AtomicU32 = AtomicU32::new(0);
            static LAUNCH_STOPPED: AtomicBool = AtomicBool::new(false);
            static LAUNCH_HIT_0_100: AtomicBool = AtomicBool::new(false);
            let target_ms = if cfg.hud_mph { 26.8224 } else { 27.7778 };
            let cur_ls = menu::LIVE_LAUNCH_STATE.load(Ordering::Relaxed);
            if speed_now < 0.4 {
                LAUNCH_STOPPED.store(true, Ordering::Relaxed);
                if cur_ls != 1 && cur_ls != 3 && cur_ls != 4 {
                    menu::LIVE_LAUNCH_STATE.store(1, Ordering::Relaxed);
                    menu::LIVE_LAUNCH_S_BITS.store(0.0f32.to_bits(), Ordering::Relaxed);
                }
                if let Ok(mut g) = LAUNCH_START.lock() { *g = None; }
                LAUNCH_DIST_M.store(0, Ordering::Relaxed);
                LAUNCH_HIT_0_100.store(false, Ordering::Relaxed);
            } else if LAUNCH_STOPPED.load(Ordering::Relaxed)
                && (cur_ls == 1 || cur_ls == 3 || cur_ls == 4)
                && speed_now >= 0.7
                && gas > 0.2
            {
                LAUNCH_STOPPED.store(false, Ordering::Relaxed);
                if let Ok(mut g) = LAUNCH_START.lock() { *g = Some(now_i); }
                LAUNCH_DIST_M.store(0, Ordering::Relaxed);
                LAUNCH_HIT_0_100.store(false, Ordering::Relaxed);
                menu::LIVE_LAUNCH_S_BITS.store(0.0f32.to_bits(), Ordering::Relaxed);
                menu::LIVE_QMILE_S_BITS.store(0.0f32.to_bits(), Ordering::Relaxed);
                menu::LIVE_QMILE_TRAP_BITS.store(0.0f32.to_bits(), Ordering::Relaxed);
                menu::LIVE_LAUNCH_STATE.store(2, Ordering::Relaxed);
            } else if cur_ls == 2 || (cur_ls == 3 && LAUNCH_START.lock().ok().is_some_and(|g| g.is_some())) {
                if let Ok(mut g) = LAUNCH_START.lock()
                    && let Some(t0) = *g
                {
                    let el = now_i.duration_since(t0).as_secs_f32();
                    let dist = f32::from_bits(LAUNCH_DIST_M.load(Ordering::Relaxed)) + speed_now * dt;
                    LAUNCH_DIST_M.store(dist.to_bits(), Ordering::Relaxed);

                    if !LAUNCH_HIT_0_100.load(Ordering::Relaxed) {
                        menu::LIVE_LAUNCH_S_BITS.store(el.to_bits(), Ordering::Relaxed);
                        if speed_now >= target_ms {
                            LAUNCH_HIT_0_100.store(true, Ordering::Relaxed);
                            menu::LIVE_LAUNCH_STATE.store(3, Ordering::Relaxed);
                            if !cfg.hud_mph && (cfg.best_0_100 <= 0.0 || el < cfg.best_0_100) {
                                config::update_config(|c| c.best_0_100 = el);
                                config::save_config(&config::get_config());
                                log_msg(&format!("launch: new personal best 0-100 km/h {el:.2}s"));
                            }
                        }
                    }
                    if dist >= 402.336 {
                        menu::LIVE_QMILE_S_BITS.store(el.to_bits(), Ordering::Relaxed);
                        menu::LIVE_QMILE_TRAP_BITS.store(speed_now.to_bits(), Ordering::Relaxed);
                        menu::LIVE_LAUNCH_STATE.store(4, Ordering::Relaxed);
                        if cfg.best_qmile_s <= 0.0 || el < cfg.best_qmile_s {
                            config::update_config(|c| {
                                c.best_qmile_s = el;
                                c.best_qmile_trap = speed_now;
                            });
                            config::save_config(&config::get_config());
                            log_msg(&format!("launch: new personal best 1/4 mi {el:.2}s trap={speed_now:.1}m/s"));
                        }
                        *g = None;
                    } else if el > 28.0 {
                        *g = None;
                        if !LAUNCH_HIT_0_100.load(Ordering::Relaxed) {
                            menu::LIVE_LAUNCH_STATE.store(0, Ordering::Relaxed);
                        }
                    }
                }
            }

            // Custom Drift/Sprint Zone update + Session Vmax & Odometer tracking
            zones::update(true, telem.pos_x, telem.pos_y, speed_now, drift_deg, dt);
            let prev_vmax = f32::from_bits(menu::LIVE_VMAX_BITS.load(Ordering::Relaxed));
            if speed_now > prev_vmax && speed_now < 140.0 {
                menu::LIVE_VMAX_BITS.store(speed_now.to_bits(), Ordering::Relaxed);
            }
            if speed_now > 0.5 && speed_now < 140.0 {
                odo_accum_m += speed_now * dt;
                if odo_accum_m >= 500.0 {
                    let add_km = odo_accum_m * 0.001;
                    odo_accum_m = 0.0;
                    config::update_config(|c| c.odometer_km += add_km);
                    config::save_config(&config::get_config());
                }
            }
        } else {
            zones::update(false, 0.0, 0.0, 0.0, 0.0, 0.004);
            menu::LIVE_DRIFT_DEG_BITS.store(0, Ordering::Relaxed);
            menu::LIVE_DRIFT_SCORE.store(0, Ordering::Relaxed);
            menu::LIVE_DRIFT_COMBO.store(1, Ordering::Relaxed);
        }

        // Realistic mechanical sound FX edges: synchro gear grind & starter solenoid click
        let grind_now = telem.valid && gearbox::is_grinding();
        if grind_now && !prev_grind_sfx {
            sfx::play(sfx::Sfx::GearGrind, 0.85);
        }
        prev_grind_sfx = grind_now;
        let crank_now = telem.valid && gearbox::is_cranking();
        if crank_now && !prev_crank_sfx {
            sfx::play(sfx::Sfx::StarterClick, 0.78);
        }
        prev_crank_sfx = crank_now;

        // Hill-Hold Assist: briefly hold handbrake when stopped on a slope in manual gear.
        static HILL_HOLD_UNTIL: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
        let hill_hold_now = if cfg.hill_hold
            && cfg.transmission != TransmissionMode::Automatic
            && telem.valid
            && !telem.is_boat
            && !gearbox::is_stalled()
            && !gearbox::is_drive_cut()
            && telem.pitch.abs() > 0.045
            && speed_now < 0.8
            && gas <= 0.10
        {
            if brake > 0.10 {
                if let Ok(mut g) = HILL_HOLD_UNTIL.lock() {
                    *g = Some(std::time::Instant::now() + Duration::from_millis(1800));
                }
                false
            } else {
                HILL_HOLD_UNTIL
                    .lock()
                    .ok()
                    .is_some_and(|g| g.is_some_and(|t| std::time::Instant::now() < t))
            }
        } else {
            if gas > 0.20 || speed_now > 1.2 {
                if let Ok(mut g) = HILL_HOLD_UNTIL.lock() { *g = None; }
            }
            false
        };

        // Progressive / analog handbrake curve (smooth feathering for drifts)
        let hb_analog_raw = if let Some(hb_ax) = cfg.bind_handbrake_axis {
            let v = dinput::read_bound_pedal(&devs, hb_ax);
            if v <= 0.04 { 0.0 } else { ((v - 0.04) / 0.96).clamp(0.0, 1.0).powf(cfg.handbrake_curve.clamp(0.5, 2.0)) }
        } else if let Some(hb_bind) = cfg.bind_handbrake {
            if dinput::read_bound_button(&devs, hb_bind) { 1.0 } else { 0.0 }
        } else if (devs[0].state.rgbButtons[4] & 0x80) != 0
            || (devs[0].state.rgbButtons[12] & 0x80) != 0
            || devs.get(1).is_some_and(|d| (d.state.rgbButtons[0] & 0x80) != 0)
        {
            1.0
        } else {
            0.0
        };
        let hb = hb_analog_raw > 0.12;
        if telem.valid && hb && !prev_hb_sfx {
            sfx::play(sfx::Sfx::HandbrakeClick, 0.45);
        }
        prev_hb_sfx = hb;
        let line_lock_now = cfg.bind_line_lock.is_some_and(|b| dinput::read_bound_button(&devs, b));

        // Gearbox + Shift handling
        let (shift_up_now, shift_down_now) = if let (Some(ub), Some(db)) = (cfg.bind_shift_up, cfg.bind_shift_down) {
            (
                dinput::read_bound_button(&devs, ub),
                dinput::read_bound_button(&devs, db),
            )
        } else {
            auto_shift_buttons(&devs)
        };
        if telem.valid && cfg.transmission == TransmissionMode::Sequential {
            if shift_up_now && !prev_up {
                gearbox::request_shift(1);
            }
            if shift_down_now && !prev_down {
                gearbox::request_shift(-1);
            }
        }
        prev_up = shift_up_now;
        prev_down = shift_down_now;

        let h_gear = if cfg.transmission == TransmissionMode::HShifter {
            read_h_shifter(&devs, &cfg)
        } else {
            -1
        };
        let speed = (telem.v_fwd * telem.v_fwd + telem.v_lat * telem.v_lat).sqrt();
        menu::LIVE_SPEED_BITS.store(speed.to_bits(), Ordering::Relaxed);
        camera::set_vehicle_state(
            telem.valid,
            telem.fwd_x,
            telem.fwd_y,
            telem.vel_x,
            telem.vel_y,
            speed,
            raw_steer,
        );
        camera::set_vehicle_model(if telem.valid { telem.model_hash } else { 0 });
        // Numpad 5 toggles First-Person both in-car AND on-foot (ignored while F8 menu is open).
        if !menu::MENU_OPEN.load(Ordering::Relaxed) {
            let np5 = unsafe { GetAsyncKeyState(0x65) } < 0; // Numpad 5
            if np5 && !prev_np5 {
                camera::toggle_fp();
            }
            prev_np5 = np5;
        } else {
            prev_np5 = false;
        }
        if telem.valid && !menu::MENU_OPEN.load(Ordering::Relaxed) {
            let fov_dec = unsafe { GetAsyncKeyState(0xDB) } < 0; // [
            let fov_inc = unsafe { GetAsyncKeyState(0xDD) } < 0; // ]
            let fov_rst = unsafe { GetAsyncKeyState(0xDC) } < 0; // \
            let np_sub = unsafe { GetAsyncKeyState(0x6D) } < 0; // Numpad -
            let np_add = unsafe { GetAsyncKeyState(0x6B) } < 0; // Numpad +
            let np_mul = unsafe { GetAsyncKeyState(0x6A) } < 0; // Numpad *
            if (fov_dec && !prev_fov_dec) || (np_sub && !prev_np_sub) {
                camera::adjust_current_fov(-0.02);
            }
            if (fov_inc && !prev_fov_inc) || (np_add && !prev_np_add) {
                camera::adjust_current_fov(0.02);
            }
            if (fov_rst && !prev_fov_rst) || (np_mul && !prev_np_mul) {
                camera::reset_current_fov();
            }
            prev_fov_dec = fov_dec;
            prev_fov_inc = fov_inc;
            prev_fov_rst = fov_rst;
            prev_np_sub = np_sub;
            prev_np_add = np_add;
            prev_np_mul = np_mul;
            let alt = unsafe { GetAsyncKeyState(0x12) } < 0; // Alt
            let seat_up = alt && unsafe { GetAsyncKeyState(0x26) } < 0; // Alt + Up
            let seat_dn = alt && unsafe { GetAsyncKeyState(0x28) } < 0; // Alt + Down
            let seat_fw = alt && unsafe { GetAsyncKeyState(0x27) } < 0; // Alt + Right
            let seat_bk = alt && unsafe { GetAsyncKeyState(0x25) } < 0; // Alt + Left
            let np8 = unsafe { GetAsyncKeyState(0x68) } < 0; // Numpad 8
            let np2 = unsafe { GetAsyncKeyState(0x62) } < 0; // Numpad 2
            let np6 = unsafe { GetAsyncKeyState(0x66) } < 0; // Numpad 6
            let np4 = unsafe { GetAsyncKeyState(0x64) } < 0; // Numpad 4
            if (seat_up && !prev_seat_up) || (np8 && !prev_np8) { camera::adjust_current_seat_z(0.02); }
            if (seat_dn && !prev_seat_dn) || (np2 && !prev_np2) { camera::adjust_current_seat_z(-0.02); }
            if (seat_fw && !prev_seat_fw) || (np6 && !prev_np6) { camera::adjust_current_seat_y(0.02); }
            if (seat_bk && !prev_seat_bk) || (np4 && !prev_np4) { camera::adjust_current_seat_y(-0.02); }
            prev_seat_up = seat_up;
            prev_seat_dn = seat_dn;
            prev_seat_fw = seat_fw;
            prev_seat_bk = seat_bk;
            prev_np8 = np8;
            prev_np2 = np2;
            prev_np6 = np6;
            prev_np4 = np4;
        } else {
            prev_fov_dec = false;
            prev_fov_inc = false;
            prev_fov_rst = false;
            prev_seat_up = false;
            prev_seat_dn = false;
            prev_seat_fw = false;
            prev_seat_bk = false;
            prev_np8 = false;
            prev_np2 = false;
            prev_np6 = false;
            prev_np4 = false;
            prev_np_sub = false;
            prev_np_add = false;
            prev_np_mul = false;
        }
        camera::set_fp_dynamics(telem.v_fwd, telem.v_lat, telem.yaw_rate, gas, brake);
        // Bindable cockpit glance (Left / Right / Back) + Auto Reverse Camera
        let glance_dir = if !telem.valid || menu::MENU_OPEN.load(Ordering::Relaxed) {
            0
        } else if cfg.bind_look_back.is_some_and(|b| dinput::read_bound_button(&devs, b)) {
            2
        } else if cfg.bind_look_left.is_some_and(|b| dinput::read_bound_button(&devs, b)) {
            -1
        } else if cfg.bind_look_right.is_some_and(|b| dinput::read_bound_button(&devs, b)) {
            1
        } else {
            0
        };
        let in_rev_cam = telem.valid
            && !telem.is_boat
            && cfg.auto_reverse_cam
            && ((cfg.transmission != TransmissionMode::Automatic && gearbox::SHOWN_GEAR.load(Ordering::Relaxed) == 0)
                || telem.v_fwd < -1.0);
        camera::set_glance_and_reverse(glance_dir, in_rev_cam);
        let kb_gas = if !menu::MENU_OPEN.load(Ordering::Relaxed)
            && unsafe { GetAsyncKeyState(0x57) } < 0
        {
            1.0f32
        } else {
            0.0f32
        };
        gearbox::set_player_vehicle(if telem.valid { CUR_VEH_PTR.load(Ordering::Relaxed) } else { 0 });
        menu::CUR_MODEL_HASH.store(if telem.valid { telem.model_hash } else { 0 }, Ordering::Relaxed);

        // Wheel D-pad & button navigation while the F8 menu is open.
        if menu::MENU_OPEN.load(Ordering::Relaxed) {
            static PREV_POV: AtomicU32 = AtomicU32::new(u32::MAX);
            static PREV_NAV_BTN: AtomicU32 = AtomicU32::new(0);
            let pov = devs[0].state.rgdwPOV[0];
            let prev_pov = PREV_POV.swap(pov, Ordering::Relaxed);
            if pov != prev_pov && pov != u32::MAX {
                let deg = (pov / 100) % 360;
                if deg <= 30 || deg >= 330 { menu::push_wheel_nav(0); }
                else if (150..=210).contains(&deg) { menu::push_wheel_nav(1); }
                else if (240..=300).contains(&deg) { menu::push_wheel_nav(2); }
                else if (60..=120).contains(&deg) { menu::push_wheel_nav(3); }
            }
            let b_mask = (if (devs[0].state.rgbButtons[0] & 0x80) != 0 || (devs[0].state.rgbButtons[4] & 0x80) != 0 { 1u32 } else { 0 })
                | (if (devs[0].state.rgbButtons[1] & 0x80) != 0 || (devs[0].state.rgbButtons[5] & 0x80) != 0 { 2u32 } else { 0 });
            let pb = PREV_NAV_BTN.swap(b_mask, Ordering::Relaxed);
            if (b_mask & 1) != 0 && (pb & 1) == 0 { menu::push_wheel_nav(4); }
            if (b_mask & 2) != 0 && (pb & 2) == 0 { menu::push_wheel_nav(5); }
        }

        // Clean Assetto-style Drift Mode (NO CWheel friction hacks, NO yaw hacks, NO auto-handbrake):
        // Full quick-ratio turn-in (never fights initiation), progressive anti-spin catch above the
        // target angle band, real velocity-tracking FFB alignment, and crisp clutch-kick.
        let mut drift_steer = raw_steer;
        let gas_eff = gas.max(kb_gas);
        if telem.valid && !telem.is_boat && cfg.drift_mode > 0 && !menu::MENU_OPEN.load(Ordering::Relaxed) {
            let (qratio, target_deg, spin_guard, auto_kick) = match cfg.drift_mode {
                1 => (1.16f32, 26.0f32, 0.45f32, false), // Street
                2 => (1.28, 36.0, 0.65, true),           // Pro
                _ => (1.40, 48.0, 0.82, true),           // Angle King
            };
            drift_steer = (raw_steer * qratio).clamp(-1.0, 1.0);

            let slip_rad = if speed > 4.0 {
                telem.v_lat.atan2(telem.v_fwd.abs().max(2.5))
            } else {
                0.0
            };
            let slip_deg = slip_rad.to_degrees().abs();
            // Never fight initiation! Only step in once the car is genuinely sideways past target_deg
            // (or smoothly assist counter-steer when the driver is already releasing/matching the slide).
            if speed > 4.5 && (gas_eff > 0.06 || slip_deg > 12.0) && slip_deg > target_deg * 0.75 {
                let align_target = (slip_rad / 0.62).clamp(-1.0, 1.0); // ~35 deg full lock
                let over = ((slip_deg - target_deg * 0.75) / 22.0).clamp(0.0, 1.0);
                let assist_w = (cfg.drift_assist * 0.45 * over).clamp(0.0, 0.45);
                let catch_w = if slip_deg > target_deg {
                    (((slip_deg - target_deg) / 18.0).clamp(0.0, 1.0) * spin_guard).clamp(0.0, 0.82)
                } else {
                    0.0
                };
                let w = catch_w.max(assist_w);
                let driver_matching = raw_steer.abs() > 0.12
                    && raw_steer.signum() == slip_rad.signum()
                    && raw_steer.abs() >= align_target.abs() * 0.80;
                if w > 0.01 && !driver_matching {
                    drift_steer = (drift_steer * (1.0 - w) + align_target * w).clamp(-1.0, 1.0);
                }
            }
            // Keep ioPad left-stick synced with drift_steer so pad & direct-steer paths never fight.
            let ds_shaped = if drift_steer.abs() < 0.002 {
                0.0
            } else {
                drift_steer.signum() * drift_steer.abs().powf(0.82)
            };
            let ds_lin = if ds_shaped.abs() < 0.002 {
                0.0
            } else {
                ds_shaped.signum() * (cfg.anti_deadzone + ds_shaped.abs() * (1.0 - cfg.anti_deadzone))
            };
            LINEAR_STEER_BITS.store(ds_lin.to_bits(), Ordering::Relaxed);

            // Crisp 75ms real clutch-kick initiation on hard turn-in + throttle.
            static LAST_KICK: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
            let cur_g = gearbox::SHOWN_GEAR.load(Ordering::Relaxed);
            let gear_ok = cfg.transmission == TransmissionMode::Automatic || (2..=3).contains(&cur_g);
            if auto_kick
                && gear_ok
                && speed > 6.0
                && speed < 34.0
                && raw_steer.abs() > 0.30
                && gas_eff > 0.60
                && telem.v_lat.abs() < 4.5
            {
                let now_i = std::time::Instant::now();
                let ok = LAST_KICK.lock().ok().is_some_and(|g| g.is_none_or(|t| now_i.duration_since(t).as_millis() > 1100));
                if ok {
                    gearbox::trigger_clutch_kick(75);
                    if let Ok(mut g) = LAST_KICK.lock() { *g = Some(now_i); }
                }
            }
        }

        steering::set_target(
            if cfg.direct_steer && cfg.enabled && telem.valid && !menu::MENU_OPEN.load(Ordering::Relaxed) {
                gearbox::player_comp()
            } else {
                0
            },
            drift_steer,
        );
        wheel_anim::set_state(
            if cfg.cabin_wheel_anim && cfg.enabled && telem.valid {
                CUR_VEH_PTR.load(Ordering::Relaxed)
            } else {
                0
            },
            raw_steer * cfg.hw_angle * 0.5,
        );
        gearbox::set_inputs(telem.valid, speed, gas.max(kb_gas), clutch, h_gear);

        // Continuous throttle/brake output: either 250 Hz delta-sigma key PWM OR direct analog ioPad triggers.
        if telem.valid && cfg.enabled && !menu::MENU_OPEN.load(Ordering::Relaxed) {
            let stalled = gearbox::is_stalled();
            let creep = gearbox::should_creep();
            let in_rev = cfg.transmission != TransmissionMode::Automatic
                && gearbox::SHOWN_GEAR.load(Ordering::Relaxed) == 0;

            let duty_of = |v: f32, p: f32| -> f32 {
                if v <= 0.04 {
                    0.0
                } else if v >= 0.90 {
                    1.0
                } else {
                    v.powf(p).clamp(0.05, 1.0)
                }
            };

            let (mut w_target, mut s_target, hb_hold) = if in_rev {
                let rev_gas = if stalled {
                    0.0
                } else if gas <= 0.04 && creep {
                    0.28
                } else {
                    duty_of(gas, if cfg.pedals_as_keys { 1.15 } else { 1.0 })
                };
                let (rev_brk_w, rev_brk_hb) = if brake > 0.08 {
                    if telem.v_fwd < -0.4 {
                        (duty_of(brake, if cfg.pedals_as_keys { 1.10 } else { 1.0 }), false)
                    } else {
                        (0.0, true)
                    }
                } else {
                    (0.0, false)
                };
                (rev_brk_w, rev_gas, hb || rev_brk_hb)
            } else {
                let mut fwd_gas = if stalled || gearbox::is_ign_cutting() {
                    0.0
                } else if gearbox::is_blipping() {
                    1.0
                } else if gas <= 0.04 && creep {
                    0.28
                } else {
                    duty_of(gas, if cfg.pedals_as_keys { 1.15 } else { 1.0 })
                };
                if !stalled && menu::CRUISE_ACTIVE.load(Ordering::Relaxed) && gas <= 0.08 {
                    let err = cruise_target_ms - telem.v_fwd;
                    fwd_gas = (err * 0.35 + 0.18).clamp(0.0, 0.85);
                }
                if cfg.speed_limiter_kmh >= 20.0 {
                    let lim_ms = cfg.speed_limiter_kmh / 3.6;
                    if speed > lim_ms - 0.5 {
                        let scale = ((lim_ms - speed) / 1.5 + 0.25).clamp(0.0, 1.0);
                        fwd_gas *= scale;
                    }
                }
                let (fwd_brk_s, fwd_brk_hb) = if brake > 0.08 {
                    if telem.v_fwd > 0.35 || cfg.transmission == TransmissionMode::Automatic {
                        (duty_of(brake, if cfg.pedals_as_keys { 1.10 } else { 1.0 }), false)
                    } else {
                        (0.0, true)
                    }
                } else {
                    (0.0, false)
                };
                // One-button burnout / line lock: hold moderate brake while passing full gas.
                let line_lock_s = if line_lock_now && !stalled && speed_now < 4.5 && gas > 0.15 {
                    fwd_brk_s.max(0.65)
                } else {
                    fwd_brk_s
                };
                (fwd_gas, line_lock_s, hb || fwd_brk_hb || hill_hold_now)
            };

            // Freewheel coasting (idea credited to kipavy/gta6-wheel): when drive is cut
            // (neutral or clutch pressed past bite) and nobody is braking, send the smallest
            // trigger (~40/255 = 0.16) in the travel direction so GTA 6 doesn't auto-brake the car.
            // Also lets lowering `engine_brake` reduce off-throttle drag while in gear.
            let eng_brake_coast = cfg.engine_brake < 0.50
                && speed > 1.5
                && !gearbox::is_drive_cut()
                && ((ffb_hist_tick % 12) as f32 / 12.0) < (1.0 - cfg.engine_brake * 2.0).clamp(0.0, 1.0);
            if cfg.freewheel
                && cfg.transmission != TransmissionMode::Automatic
                && !stalled
                && (gearbox::is_drive_cut() || eng_brake_coast)
                && !hb_hold
                && brake <= 0.08
                && gas <= 0.04
                && speed > 0.35
            {
                const COAST_TRIG: f32 = 40.0 / 255.0;
                if telem.v_fwd < -0.5 {
                    s_target = s_target.max(COAST_TRIG);
                } else {
                    w_target = w_target.max(COAST_TRIG);
                }
            }

            // Sim-Style Traction Control (TC 1-5, progressive EMA ramp) & ABS Anti-Lock Brakes
            static TC_CUT_EMA_BITS: AtomicU32 = AtomicU32::new(0);
            let mut tc_active = false;
            let mut abs_active = false;
            let mut tc_cap_now = 1.0f32;
            let mut abs_cap_now = 1.0f32;
            if !telem.is_boat {
                let mut target_cut = 0.0f32;
                if cfg.tc_level > 0 && speed_now > 3.5 && !in_rev {
                    let slip_r = telem.v_lat.abs() / speed_now.max(1.0);
                    let lvl = cfg.tc_level.min(5) as f32;
                    let slip_thr = 0.32 - lvl * 0.04; // TC1=0.28 .. TC5=0.12
                    if slip_r > slip_thr {
                        let ramp = ((slip_r - slip_thr) / 0.18).clamp(0.0, 1.0);
                        let max_cut = (0.38 + lvl * 0.10).clamp(0.38, 0.88);
                        target_cut = ramp * max_cut;
                    }
                }
                let prev_cut = f32::from_bits(TC_CUT_EMA_BITS.load(Ordering::Relaxed));
                // Fast attack (catch slip promptly), smoother release (avoid jerky surge).
                let alpha = if target_cut > prev_cut { 0.35 } else { 0.12 };
                let tc_cut = (prev_cut + (target_cut - prev_cut) * alpha).clamp(0.0, 0.88);
                TC_CUT_EMA_BITS.store(tc_cut.to_bits(), Ordering::Relaxed);
                if tc_cut > 0.03 && (w_target > 0.15 || gas_eff > 0.15) {
                    tc_cap_now = 1.0 - tc_cut;
                    w_target *= tc_cap_now;
                    tc_active = true;
                }

                let g_lon_cur = f32::from_bits(menu::LIVE_G_LON_BITS.load(Ordering::Relaxed));
                if cfg.abs_enabled && speed_now > 7.0 && s_target > 0.60 && g_lon_cur < -0.58 && !in_rev && !line_lock_now {
                    let phase = ((ffb_hist_tick / 8) % 2) == 0;
                    abs_cap_now = if phase { 0.42 } else { 1.0 };
                    s_target *= abs_cap_now;
                    abs_active = true;
                }
            } else {
                TC_CUT_EMA_BITS.store(0, Ordering::Relaxed);
            }
            TC_CAP_BITS.store(tc_cap_now.to_bits(), Ordering::Relaxed);
            ABS_CAP_BITS.store(abs_cap_now.to_bits(), Ordering::Relaxed);
            menu::LIVE_TC_ACTIVE.store(tc_active, Ordering::Relaxed);
            menu::LIVE_ABS_ACTIVE.store(abs_active, Ordering::Relaxed);

            if cfg.pedals_as_keys {
                ANALOG_MODE_ACTIVE.store(false, Ordering::Relaxed);
                ANALOG_HANDBRAKE_BITS.store(0, Ordering::Relaxed);
                let step_ds = |acc: &mut f32, target: f32| -> bool {
                    if target <= 0.001 {
                        *acc = 0.0;
                        return false;
                    }
                    if target >= 0.999 {
                        *acc = 0.0;
                        return true;
                    }
                    *acc += target;
                    if *acc >= 1.0 {
                        *acc -= 1.0;
                        true
                    } else {
                        false
                    }
                };

                let g_now = step_ds(&mut gas_acc, w_target);
                let b_now = step_ds(&mut brk_acc, s_target);
                let hb_target = if hb_hold && hb_analog_raw < 0.05 { 1.0 } else { hb_analog_raw };
                let h_now = step_ds(&mut hb_acc, hb_target);
                if g_now != gas_held {
                    gas_held = g_now;
                    send_key(0x11, g_now); // W
                }
                if b_now != brake_held {
                    brake_held = b_now;
                    send_key(0x1F, b_now); // S
                }
                if h_now != hb_held {
                    hb_held = h_now;
                    send_key(0x39, h_now); // Space
                }
            } else {
                if gas_held { gas_held = false; send_key(0x11, false); }
                if brake_held { brake_held = false; send_key(0x1F, false); }
                let digital_hb = hb_hold && hb_analog_raw < 0.05;
                if digital_hb != hb_held {
                    hb_held = digital_hb;
                    send_key(0x39, digital_hb); // Space
                }
                ANALOG_GAS_BITS.store(w_target.to_bits(), Ordering::Relaxed);
                ANALOG_BRAKE_BITS.store(s_target.to_bits(), Ordering::Relaxed);
                let hb_out = if digital_hb { 1.0 } else { hb_analog_raw };
                ANALOG_HANDBRAKE_BITS.store(hb_out.to_bits(), Ordering::Relaxed);
                ANALOG_MODE_ACTIVE.store(true, Ordering::Relaxed);
            }
        } else {
            TC_CAP_BITS.store(1.0f32.to_bits(), Ordering::Relaxed);
            ABS_CAP_BITS.store(1.0f32.to_bits(), Ordering::Relaxed);
            menu::LIVE_TC_ACTIVE.store(false, Ordering::Relaxed);
            menu::LIVE_ABS_ACTIVE.store(false, Ordering::Relaxed);
            ANALOG_MODE_ACTIVE.store(false, Ordering::Relaxed);
            ANALOG_HANDBRAKE_BITS.store(0, Ordering::Relaxed);
            if gas_held { gas_held = false; send_key(0x11, false); }
            if brake_held { brake_held = false; send_key(0x1F, false); }
            if hb_held { hb_held = false; send_key(0x39, false); }
        }

        // Physics FFB + Engine RPM texture (+ Live FFB Test Tool: Left Kick / Right Kick / Sine Sweep)
        if devs[0].has_ffb {
            let new_test = menu::FFB_TEST_REQ.swap(0, Ordering::Relaxed);
            if new_test != 0 {
                ffb_test_state = (new_test, std::time::Instant::now());
            }
            if ffb_test_state.0 != 0 {
                let el = ffb_test_state.1.elapsed().as_secs_f32();
                let pol = if cfg.ffb_invert { -1.0f32 } else { 1.0 };
                let g = cfg.ffb_gain.clamp(0.1, 1.0);
                let out_norm = match ffb_test_state.0 {
                    1 if el < 0.45 => 0.65 * (1.0 - el / 0.45).max(0.2),
                    2 if el < 0.45 => -0.65 * (1.0 - el / 0.45).max(0.2),
                    3 if el < 2.2 => {
                        let f = 0.5 + el * 2.5;
                        (std::f32::consts::TAU * f * el).sin() * 0.52
                    }
                    _ => {
                        ffb_test_state.0 = 0;
                        0.0
                    }
                };
                if ffb_test_state.0 != 0 {
                    let cf_t = (out_norm * pol * g * DI_FFNOMINALMAX as f32) as i32;
                    ffb.update(&devs[0].dev, cf_t, 0, 0, 0, 30_000, (0.18 * DI_FFNOMINALMAX as f32) as i32);
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                }
            }
            if !cfg.enabled {
                ffb.update(&devs[0].dev, 0, 0, 0, 0, 30_000, 0);
                std::thread::sleep(Duration::from_millis(4));
                continue;
            }
            if gearbox::is_sim_paused() {
                // Hold wheel in place with steady damping and zero centering force;
                // do not decay ffb_smooth so tension resumes cleanly on unpause.
                let hold_damper = (0.45 * DI_FFNOMINALMAX as f32) as i32;
                ffb.update(&devs[0].dev, 0, 0, 0, 0, 30_000, hold_damper);
                std::thread::sleep(Duration::from_millis(4));
                continue;
            }
            let (target_cf, extra_low, extra_high, extra_road, road_period) = if telem.valid {
                let front_count = if telem.num_wheels >= 2 { 2 } else { 1 };
                let fl_g = telem.grounded[0];
                let fr_g = if front_count == 2 { telem.grounded[1] } else { fl_g };
                static AIR_TICKS: AtomicU32 = AtomicU32::new(0);
                let raw_any_g = telem.num_wheels == 0 || telem.grounded.iter().any(|&g| g);
                let air_t = if raw_any_g {
                    AIR_TICKS.store(0, Ordering::Relaxed);
                    0
                } else {
                    AIR_TICKS.fetch_add(1, Ordering::Relaxed) + 1
                };
                let any_g = raw_any_g || air_t < 30;
                let front_g = fl_g || fr_g || air_t < 30;

                let mut sat = 0.0f32;
                let mut susp_bump_low = 0.0f32;
                let mut offroad_low = 0.0f32;
                let mut skid_high = 0.0f32;
                let mut road_tex = 0.0f32;
                let mut road_period_us = 30_000u32;

                // Dedicated road-texture / puddle / boat state.
                static BOAT_ROLL_SLOW: AtomicU32 = AtomicU32::new(0);
                static BOAT_VZ_PREV: AtomicU32 = AtomicU32::new(0);
                static BOAT_SLAM_T: AtomicU32 = AtomicU32::new(0);
                if telem.is_boat {
                    let prev_rs = f32::from_bits(BOAT_ROLL_SLOW.load(Ordering::Relaxed));
                    let rs = prev_rs * 0.96 + telem.roll * 0.04;
                    BOAT_ROLL_SLOW.store(rs.to_bits(), Ordering::Relaxed);
                    let wave = ((telem.roll - rs) * 1.4).clamp(-0.18, 0.18);
                    let prev_vz = f32::from_bits(BOAT_VZ_PREV.load(Ordering::Relaxed));
                    BOAT_VZ_PREV.store(telem.vz.to_bits(), Ordering::Relaxed);
                    let mut slam = f32::from_bits(BOAT_SLAM_T.load(Ordering::Relaxed)) * 0.90;
                    if prev_vz < -2.6 && telem.vz > prev_vz + 1.4 {
                        slam = ((-prev_vz - 2.0) * 0.09).clamp(0.10, 0.42);
                    }
                    BOAT_SLAM_T.store(slam.to_bits(), Ordering::Relaxed);
                    let boat_spring = -(raw_steer * (speed / 22.0).clamp(0.12, 1.0) * 0.48);
                    sat = (boat_spring + wave).clamp(-1.0, 1.0);
                    susp_bump_low = slam;
                    // Gentle hull chop / scrape when moving fast or pitching low.
                    if speed > 1.5 && cfg.road_gain > 0.02 {
                        road_tex = ((speed / 18.0).clamp(0.1, 1.0) * 0.16 * cfg.road_gain).clamp(0.0, 0.35);
                        road_period_us = 36_000;
                    }
                } else {
                    BOAT_ROLL_SLOW.store(0, Ordering::Relaxed);
                    BOAT_SLAM_T.store(0, Ordering::Relaxed);
                }

                static SLIDE_EMA_BITS: AtomicU32 = AtomicU32::new(0);
                if telem.is_boat {
                    // Keep boat helm sway, wave landing slam, and hull chop calculated above.
                } else if any_g && speed > 0.6 {
                    // Clean progressive steering-rack feel + real drift counter-steer.
                    // Uses hardware GUID_Damper (no quantized 250Hz software vel_damp chatter).
                    let a = raw_steer.abs();
                    let steer_scaled = (a * 1.45).clamp(0.0, 1.0);
                    let steer_eq = raw_steer.signum() * steer_scaled.powf(0.85) * 0.90 * cfg.rack_weight;

                    // Drift counter-steer from lateral slip angle, smoothed with ~100ms EMA.
                    // Gated above 9.0 m/s (32 km/h) and >16 deg slip so start-off / slow turns never jerk.
                    let lat_slip = telem.v_lat.abs();
                    let slip_ratio = if speed > 1.0 { lat_slip / speed } else { 0.0 };
                    let raw_slide = if speed > 9.0
                        && telem.v_fwd > 4.5
                        && slip_ratio > 0.30
                        && (lat_slip > 3.2 || raw_steer.abs() > 0.05)
                    {
                        ((lat_slip - 3.0) / 3.2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let prev_slide = f32::from_bits(SLIDE_EMA_BITS.load(Ordering::Relaxed));
                    let slide_soft = prev_slide * 0.88 + raw_slide * 0.12;
                    SLIDE_EMA_BITS.store(slide_soft.to_bits(), Ordering::Relaxed);
                    let drift_angle = if slide_soft > 0.02 {
                        (-telem.v_lat)
                            .atan2(telem.v_fwd.abs().max(11.0))
                            .clamp(-0.75, 0.75)
                    } else {
                        0.0
                    };
                    // In Drift Mode, lighten centering pull while sideways so the wheel doesn't
                    // fight you with a 90% torque wall — lets real caster alignment dominate instead.
                    let drift_center_soft = if cfg.drift_mode > 0 && slide_soft > 0.08 {
                        let relief = match cfg.drift_mode {
                            1 => 0.32,
                            2 => 0.48,
                            _ => 0.60,
                        };
                        1.0 - slide_soft * relief
                    } else {
                        1.0
                    };
                    let cs_mode_bonus = match cfg.drift_mode {
                        1 => 0.28,
                        2 => 0.48,
                        3 => 0.68,
                        _ => 0.0,
                    };
                    let cs_gain = 1.05 + cfg.drift_assist * 0.65 + cs_mode_bonus;
                    let drift_cs = (drift_angle * cs_gain * slide_soft).clamp(-0.75, 0.75);
                    let sat_drive = steer_eq * drift_center_soft + drift_cs;
                    let avg_susp = if front_count == 2 {
                        (telem.susp_comp[0] + telem.susp_comp[1]) * 0.5
                    } else {
                        telem.susp_comp[0]
                    };
                    // Trail-braking weight transfer onto the front axle increases rack weight & bite.
                    let brake_load = if brake > 0.08 && telem.v_fwd > 2.0 {
                        1.0 + brake * 0.22
                    } else {
                        1.0
                    };
                    let load_factor = ((0.85 + avg_susp * 0.40) * brake_load).clamp(0.80, 1.35);

                    // Smooth front grip model (uses lateral speed + steer instead of raw wheel+0xBB4 enum).
                    let grip_scale = if front_g {
                        let understeer_scrub = if raw_steer.abs() > 0.35 && speed > 14.0 && slip_ratio < 0.12 {
                            ((raw_steer.abs() - 0.35) * 0.22).clamp(0.0, 0.16)
                        } else {
                            0.0
                        };
                        (1.0 - understeer_scrub).clamp(0.84, 1.0)
                    } else {
                        0.38
                    };

                    // Speed-dependent caster stiffness: light at parking speeds, firm & planted at 50-180 km/h.
                    let low_spd = ((speed - 0.8) / 12.2).clamp(0.0, 1.0) * 0.92;
                    let hi_spd = ((speed - 13.0) / 37.0).clamp(0.0, 1.0) * 0.24;
                    let speed_weight = (low_spd + hi_spd).clamp(0.0, 1.16);
                    let rev_t = ((telem.v_fwd + 2.5) / 1.5).clamp(0.0, 1.0);
                    let dir = if telem.v_fwd >= -1.0 { 1.0 } else { -0.50 + rev_t * 1.50 };

                    let sat_norm = (sat_drive * dir).clamp(-1.0, 1.0);
                    let sat_curve =
                        (sat_norm.signum() * sat_norm.abs().powf(0.90)).clamp(-1.0, 1.0);
                    let raw_sat = sat_curve * speed_weight * grip_scale * load_factor;

                    let d_fl = telem.susp_comp[0] - prev_susp[0];
                    let d_fr = if front_count == 2 {
                        telem.susp_comp[1] - prev_susp[1]
                    } else {
                        d_fl
                    };
                    let asym_kick = if cfg.road_gain > 0.02 {
                        let bump_asym = ((d_fl - d_fr).abs() - 0.11).max(0.0) * (d_fl - d_fr).signum();
                        (bump_asym * 0.9 * speed_weight * cfg.road_gain).clamp(-0.08, 0.08)
                    } else {
                        0.0
                    };
                    if cfg.road_gain > 0.02 {
                        let bump_sum = (d_fl.abs() - 0.08).max(0.0) + (d_fr.abs() - 0.08).max(0.0);
                        susp_bump_low =
                            (bump_sum * 0.6 * speed_weight * cfg.road_gain).clamp(0.0, 0.25);
                    }

                    let dv_fwd = telem.v_fwd - prev_vfwd;
                    let dv_lat = telem.v_lat - prev_vlat;
                    let impact = (dv_fwd * dv_fwd + dv_lat * dv_lat).sqrt();
                    if cfg.road_gain > 0.02 && impact > 14.0 && (dv_fwd.abs() > 4.0 || dv_lat.abs() > 4.0) && speed > 6.0 {
                        let kick_dir = if dv_lat.abs() > 1.0 {
                            -dv_lat.signum()
                        } else if raw_steer != 0.0 {
                            raw_steer.signum()
                        } else {
                            1.0
                        };
                        crash_kick =
                            (kick_dir * ((impact - 8.5) / 12.0).clamp(0.15, 0.55)).clamp(-0.55, 0.55);
                    } else {
                        crash_kick *= 0.80;
                    }

                    let target_sat = (raw_sat * cfg.sat_gain + asym_kick + crash_kick).clamp(-1.0, 1.0);
                    let max_step = 0.015;
                    let delta = (target_sat - ffb_smooth).clamp(-max_step, max_step);
                    ffb_smooth = (ffb_smooth + delta).clamp(-1.0, 1.0);
                    sat = ffb_smooth;

                    let max_skid =
                        telem.skid[0].max(if front_count == 2 { telem.skid[1] } else { 0.0 });

                    // Offroad / gravel / cobblestone / water surface texture (0% road_gain = completely silent).
                    if cfg.road_gain > 0.02
                        && (telem.offroad[0] || telem.offroad[1] || telem.water[0] || telem.water[1])
                        && speed > 2.5
                    {
                        offroad_low = (speed / 35.0).clamp(0.08, 0.24) * cfg.road_gain;
                    }

                    // Hard-braking ABS / front-lockup pulse when braking hard and front tires scrub.
                    if brake > 0.35 && speed > 6.0 && max_skid > 1.40 {
                        let abs_pulse = (((max_skid - 1.40) * 0.35).clamp(0.10, 0.32) * brake).clamp(0.0, 0.32);
                        susp_bump_low = susp_bump_low.max(abs_pulse);
                    }

                    if cfg.vibe_gain > 0.02 && max_skid > 1.55 && speed > 4.0 {
                        skid_high = ((max_skid - 1.55) * 0.25 * cfg.vibe_gain).clamp(0.0, 0.25);
                    }
                } else {
                    crash_kick *= 0.80;
                    // Smoothly decay FFB when wheels leave the ground (prevents sudden cf=0 dropouts over bumps).
                    let delta = (0.0 - ffb_smooth).clamp(-0.012, 0.012);
                    ffb_smooth += delta;
                    sat = ffb_smooth;
                    if speed <= 0.6 {
                        SLIDE_EMA_BITS.store(0, Ordering::Relaxed);
                    }
                }

                // Mechanical drivetrain feedback: gear grind clunk, starter cranking & brief pre-stall lugging.
                // Respects `vibe_gain` when zeroed so users can mute all periodic vibrations cleanly.
                let mech_low = if gearbox::is_grinding() {
                    0.35
                } else if cfg.vibe_gain <= 0.02 {
                    0.0
                } else if gearbox::is_cranking() {
                    (0.16 * cfg.vibe_gain).clamp(0.0, 0.28)
                } else if gearbox::is_lugging() && speed > 0.5 && speed < 4.5 && !gearbox::is_drive_cut() {
                    (0.18 * cfg.vibe_gain).clamp(0.0, 0.26)
                } else {
                    0.0
                };

                let g_lon = ((telem.v_fwd - prev_vfwd) / (0.004 * 9.81)).clamp(-1.5, 1.5);
                let g_lat = ((telem.v_lat - prev_vlat) / (0.004 * 9.81) + (telem.v_fwd * telem.yaw_rate) / 9.81).clamp(-1.5, 1.5);
                let prev_glon = f32::from_bits(menu::LIVE_G_LON_BITS.load(Ordering::Relaxed));
                let prev_glat = f32::from_bits(menu::LIVE_G_LAT_BITS.load(Ordering::Relaxed));
                let sm_glon = prev_glon * 0.85 + g_lon * 0.15;
                let sm_glat = prev_glat * 0.85 + g_lat * 0.15;
                menu::LIVE_G_LON_BITS.store(sm_glon.to_bits(), Ordering::Relaxed);
                menu::LIVE_G_LAT_BITS.store(sm_glat.to_bits(), Ordering::Relaxed);
                let g_tot = (sm_glon * sm_glon + sm_glat * sm_glat).sqrt();
                let prev_pg = f32::from_bits(menu::LIVE_PEAK_G_BITS.load(Ordering::Relaxed));
                if g_tot > prev_pg && g_tot < 4.5 {
                    menu::LIVE_PEAK_G_BITS.store(g_tot.to_bits(), Ordering::Relaxed);
                }

                prev_vfwd = telem.v_fwd;
                prev_vlat = telem.v_lat;
                prev_susp[0] = telem.susp_comp[0];
                prev_susp[1] = if front_count == 2 {
                    telem.susp_comp[1]
                } else {
                    telem.susp_comp[0]
                };

                // Optional Shift-Point Wheel Pulse (65ms tactile cue) & Redline Shift Beep (88%+ RPM).
                static PREV_SHIFT_ZONE: AtomicBool = AtomicBool::new(false);
                static SHIFT_PULSE_UNTIL: std::sync::Mutex<Option<std::time::Instant>> =
                    std::sync::Mutex::new(None);
                static SHIFT_COOLDOWN_UNTIL: std::sync::Mutex<Option<std::time::Instant>> =
                    std::sync::Mutex::new(None);
                static BEEP_COOLDOWN_UNTIL: std::sync::Mutex<Option<std::time::Instant>> =
                    std::sync::Mutex::new(None);
                let mut shift_high = 0.0f32;
                let rpm_now = f32::from_bits(gearbox::SHOWN_RPM.load(Ordering::Relaxed)).max(0.0);
                let top_now = f32::from_bits(gearbox::SHOWN_TOP_RPM.load(Ordering::Relaxed)).max(6500.0);
                let rpm_frac_now = (rpm_now / top_now).clamp(0.0, 1.0);
                if (cfg.shift_pulse || cfg.shift_beep)
                    && !gearbox::is_stalled()
                    && !gearbox::is_grinding()
                    && gearbox::SHOWN_GEAR.load(Ordering::Relaxed) > 0
                {
                    let in_zone = rpm_frac_now >= 0.88;
                    let was_in_zone = PREV_SHIFT_ZONE.swap(in_zone, Ordering::Relaxed);
                    let now_inst = std::time::Instant::now();
                    if in_zone && !was_in_zone {
                        if cfg.shift_pulse {
                            let cool_ok = SHIFT_COOLDOWN_UNTIL
                                .lock()
                                .ok()
                                .is_some_and(|g| g.is_none_or(|t| now_inst >= t));
                            if cool_ok {
                                if let Ok(mut u) = SHIFT_PULSE_UNTIL.lock() {
                                    *u = Some(now_inst + Duration::from_millis(65));
                                }
                                if let Ok(mut c) = SHIFT_COOLDOWN_UNTIL.lock() {
                                    *c = Some(now_inst + Duration::from_millis(450));
                                }
                            }
                        }
                        if cfg.shift_beep {
                            let beep_ok = BEEP_COOLDOWN_UNTIL
                                .lock()
                                .ok()
                                .is_some_and(|g| g.is_none_or(|t| now_inst >= t));
                            if beep_ok {
                                if let Ok(mut bc) = BEEP_COOLDOWN_UNTIL.lock() {
                                    *bc = Some(now_inst + Duration::from_millis(650));
                                }
                                sfx::play(sfx::Sfx::ShiftChime, 0.78);
                            }
                        }
                    }
                    if cfg.shift_pulse
                        && SHIFT_PULSE_UNTIL
                            .lock()
                            .ok()
                            .is_some_and(|g| g.is_some_and(|t| now_inst < t))
                    {
                        shift_high = 0.22;
                    }
                } else {
                    PREV_SHIFT_ZONE.store(false, Ordering::Relaxed);
                }

                // Pop-and-Bang / Backfire Wheel Kick on high-RPM throttle lift-off (or 2-step launch cut).
                static PREV_GAS_POP: AtomicU32 = AtomicU32::new(0);
                static POP_START: std::sync::Mutex<Option<(std::time::Instant, f32)>> =
                    std::sync::Mutex::new(None);
                static POP_SEED: AtomicU32 = AtomicU32::new(0x1357_9BDF);
                let prev_gas_pop = f32::from_bits(PREV_GAS_POP.swap(gas.to_bits(), Ordering::Relaxed));
                let mut pop_high = 0.0f32;
                if cfg.pop_bang && !telem.is_boat && !gearbox::is_stalled() {
                    let now_inst = std::time::Instant::now();
                    let lifted = gearbox::SHOWN_GEAR.load(Ordering::Relaxed) > 0
                        && rpm_frac_now > 0.58
                        && prev_gas_pop > 0.45
                        && gas < 0.12;
                    let two_step = gearbox::is_ign_cutting();
                    if lifted || two_step {
                        let idle = POP_START
                            .lock()
                            .ok()
                            .is_some_and(|g| g.is_none_or(|(t, _)| now_inst.duration_since(t).as_millis() > 260));
                        if idle {
                            let s = POP_SEED.load(Ordering::Relaxed).wrapping_mul(1664525).wrapping_add(1013904223);
                            POP_SEED.store(s, Ordering::Relaxed);
                            let amp = 0.22 + ((s >> 24) as f32 / 255.0) * 0.10;
                            if let Ok(mut g) = POP_START.lock() {
                                *g = Some((now_inst, amp));
                            }
                        }
                    }
                    if let Ok(mut g) = POP_START.lock()
                        && let Some((t0, amp)) = *g
                    {
                        let ms = now_inst.duration_since(t0).as_millis();
                        if ms < 45 || (100..145).contains(&ms) {
                            pop_high = amp;
                        } else if ms >= 160 {
                            *g = None;
                        }
                    }
                }

                // Water puddle splash tug + hydroplane lightness + dedicated road-texture channel.
                if !telem.is_boat && speed > 1.0 {
                    let wl = telem.water[0] || telem.water[2];
                    let wr = telem.water[1] || telem.water[3];
                    if (wl || wr) && cfg.road_gain > 0.02 {
                        let spd_f = (speed / 18.0).clamp(0.15, 1.0);
                        // Hydroplane slightly lightens steering on deep water.
                        sat *= 1.0 - 0.18 * spd_f;
                        // Asymmetric puddle tug if one side hits water first.
                        let asym = (if wl { -1.0 } else { 0.0 }) + (if wr { 1.0 } else { 0.0 });
                        sat += asym * 0.11 * spd_f * cfg.road_gain.clamp(0.0, 1.5);
                        road_tex = road_tex.max((0.20 * spd_f * cfg.road_gain).clamp(0.0, 0.40));
                        road_period_us = 26_000;
                    } else if cfg.road_gain > 0.02 && offroad_low > 0.01 {
                        // Route offroad/surface texture onto its own dedicated periodic sine channel
                        // so ABS/engine/shift vibrations never mask road feel.
                        road_tex = road_tex.max(offroad_low.clamp(0.0, 0.55));
                        road_period_us = (42_000.0 - speed.clamp(0.0, 35.0) * 520.0).clamp(20_000.0, 42_000.0) as u32;
                        offroad_low = 0.0;
                    }
                }

                // Flat-tire / burst / missing wheel pull & rhythmic rim thump.
                let mut flat_low = 0.0f32;
                if !telem.is_boat && speed > 1.2 {
                    let fl_flat = telem.flat[0];
                    let fr_flat = telem.flat[1];
                    let rl_flat = telem.flat[2];
                    let rr_flat = telem.flat[3];
                    if fl_flat || fr_flat || rl_flat || rr_flat {
                        let spd_f = (speed / 15.0).clamp(0.15, 1.0);
                        let pull = (if fl_flat { -0.22 } else { 0.0 })
                            + (if fr_flat { 0.22 } else { 0.0 })
                            + (if rl_flat { -0.09 } else { 0.0 })
                            + (if rr_flat { 0.09 } else { 0.0 });
                        sat += pull * spd_f;
                        // Rhythmic rim thump synced to wheel speed
                        let phase = ((ffb_hist_tick as f32) * (0.08 + speed * 0.025)).sin();
                        if phase > 0.45 {
                            flat_low = (0.34 * spd_f).clamp(0.10, 0.36);
                        }
                    }
                }

                (
                    (sat + wall).clamp(-1.0, 1.0),
                    susp_bump_low.max(offroad_low).max(mech_low).max(flat_low).clamp(0.0, 1.0),
                    skid_high.max(shift_high).max(pop_high).clamp(0.0, 1.0),
                    road_tex.clamp(0.0, 1.0),
                    road_period_us,
                )
            } else {
                crash_kick = 0.0;
                prev_susp = [0.0; 2];
                (wall.clamp(-1.0, 1.0), 0.0, 0.0, 0.0, 30_000)
            };

            if let Some(ref leds) = wheel_leds {
                let rpm = f32::from_bits(gearbox::SHOWN_RPM.load(Ordering::Relaxed)).max(0.0);
                let top_rpm = f32::from_bits(gearbox::SHOWN_TOP_RPM.load(Ordering::Relaxed)).max(6500.0);
                leds.update(telem.valid && !gearbox::is_stalled(), (rpm / top_rpm).clamp(0.0, 1.0));
            }

            let veh_ffb_mul = if telem.valid && telem.model_hash != 0 {
                cfg.veh_ffb.get(&telem.model_hash).copied().unwrap_or(1.0)
            } else {
                1.0
            };
            let mass_kg = gearbox::player_mass_kg();
            let (veh_class_id, class_gain, class_damp) = if !telem.valid {
                (0u32, 1.0f32, 1.0f32)
            } else if telem.is_boat {
                (6, 0.90, 0.85)
            } else if mass_kg > 3600.0 {
                (5, 1.18, 1.45) // Truck / Bus
            } else if mass_kg > 2150.0 {
                (4, 1.08, 1.20) // SUV / Heavy
            } else if mass_kg > 1650.0 {
                (3, 1.02, 1.05) // Sedan / Muscle
            } else if mass_kg > 1250.0 {
                (2, 1.00, 0.95) // Sports / Coupe
            } else if mass_kg > 150.0 {
                (1, 0.96, 0.82) // Supercar / Light
            } else {
                (0, 1.0, 1.0)
            };
            menu::LIVE_VEH_CLASS.store(veh_class_id, Ordering::Relaxed);
            let cls_g = if cfg.auto_class_ffb { class_gain } else { 1.0 };
            let cls_d = if cfg.auto_class_ffb { class_damp } else { 1.0 };
            let mass_mul = if cfg.mass_weight && mass_kg > 150.0 {
                (mass_kg / 1450.0).sqrt().clamp(0.75, 1.45)
            } else {
                1.0
            };
            let gain = cfg.ffb_gain * veh_ffb_mul * mass_mul * cls_g;
            // While actively drifting on throttle in Drift Mode, soften centering spring slightly
            // so the wheel stays light and controllable instead of snapping straight violently.
            let drift_sat_scale = if telem.valid
                && !telem.is_boat
                && cfg.drift_mode > 0
                && speed > 5.0
                && telem.v_lat.abs() > 2.0
            {
                match cfg.drift_mode {
                    1 => 0.85,
                    2 => 0.72,
                    _ => 0.62,
                }
            } else {
                1.0
            };
            let target_cf = target_cf * drift_sat_scale;
            let pre_clip = if cfg.ffb_soft_clip && target_cf.abs() > 0.80 {
                let excess = ((target_cf.abs() - 0.80) / 0.20).tanh() * 0.20;
                target_cf.signum() * (0.80 + excess)
            } else {
                target_cf
            };
            let shaped_cf_raw = if cfg.min_force > 0.0 && pre_clip.abs() > 0.002 {
                let mf = cfg.min_force.clamp(0.0, 0.25);
                let ramp = (pre_clip.abs() / 0.16).clamp(0.0, 1.0).powf(1.5);
                pre_clip.signum() * (mf * ramp + pre_clip.abs() * (1.0 - mf))
            } else {
                pre_clip
            };
            let shaped_cf = safety_filter.apply(
                cfg.ffb_safety,
                telem.valid && cfg.enabled && !menu::MENU_OPEN.load(Ordering::Relaxed),
                raw_steer,
                shaped_cf_raw,
            );
            let now_ts = std::time::Instant::now();
            let dt_ffb = now_ts.duration_since(last_ffb_ts).as_secs_f32().clamp(0.0005, 0.05);
            last_ffb_ts = now_ts;
            let smoothed_cf = if cfg.ffb_smoothing > 0.001 && telem.valid {
                let tau = (cfg.ffb_smoothing.clamp(0.0, 0.95) * 0.09).max(0.001);
                let alpha = (1.0 - (-dt_ffb / tau).exp()).clamp(0.02, 1.0);
                cf_out_smooth += (shaped_cf - cf_out_smooth) * alpha;
                cf_out_smooth
            } else {
                cf_out_smooth = shaped_cf;
                shaped_cf
            };
            let final_cf_norm = (smoothed_cf * gain).clamp(-1.0, 1.0);
            menu::LIVE_FFB_BITS.store(final_cf_norm.to_bits(), Ordering::Relaxed);
            if telem.valid {
                total_ffb_ticks = total_ffb_ticks.saturating_add(1);
                if (shaped_cf * gain).abs() >= 0.98 {
                    clip_ticks = clip_ticks.saturating_add(1);
                }
                if total_ffb_ticks % 25 == 0 {
                    let pct = (clip_ticks as f32 / total_ffb_ticks.max(1) as f32) * 100.0;
                    menu::LIVE_CLIP_PCT_BITS.store(pct.to_bits(), Ordering::Relaxed);
                }
            }
            ffb_hist_tick = ffb_hist_tick.wrapping_add(1);
            if ffb_hist_tick % 8 == 0 {
                menu::push_ffb_sample(final_cf_norm);
            }

            // Physically grounded Tire Temperature, Heat-Fade & 4-corner Grip states.
            // (Avoids raw wheel+0xBB4 enum and prevents phantom heat buildup when parked.)
            static TIRE_TEMPS: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([28.0; 4]);
            let mut temps_now = [28.0f32; 4];
            if telem.valid {
                let slip_ratio_t = if speed > 1.5 { (telem.v_lat.abs() / speed).clamp(0.0, 1.0) } else { 0.0 };
                let lat_load = (f32::from_bits(menu::LIVE_G_LAT_BITS.load(Ordering::Relaxed)).abs() * 0.55).clamp(0.0, 1.0);
                let hb_pull = hb_analog_raw > 0.20;
                if let Ok(mut tt) = TIRE_TEMPS.lock() {
                    for i in 0..4 {
                        let is_front = i < 2;
                        let heat_work = if speed > 1.0 && telem.grounded[i] && !telem.is_boat {
                            let corner_load = if is_front {
                                brake * 0.42 + lat_load * 0.35 + (raw_steer.abs() * 0.20 * (speed / 25.0).clamp(0.0, 1.0))
                            } else {
                                gas_eff * (1.0 - (speed / 55.0).clamp(0.0, 0.55)) * 0.32
                                    + slip_ratio_t * 0.95
                                    + if hb_pull { 0.55 } else { 0.0 }
                            };
                            let water_cool = if telem.water[i] { -0.45 } else { 0.0 };
                            (corner_load + slip_ratio_t * 0.45 + water_cool) * (speed / 20.0).clamp(0.15, 1.8)
                        } else {
                            0.0
                        };
                        let ambient_cool = (tt[i] - 26.0) * (0.0018 + (speed / 45.0) * 0.0042);
                        tt[i] = (tt[i] + heat_work * 0.048 - ambient_cool).clamp(24.0, 125.0);
                        temps_now[i] = tt[i];
                    }
                }
                for i in 0..4 {
                    let is_front = i < 2;
                    let corner_sliding = if speed > 3.5 && !telem.is_boat {
                        if is_front {
                            (brake > 0.58 && speed > 7.0) || slip_ratio_t > 0.42
                        } else {
                            slip_ratio_t > 0.26 || (hb_pull && speed > 2.5)
                        }
                    } else {
                        false
                    };
                    let corner_working = if speed > 2.5 && !telem.is_boat {
                        if is_front {
                            (brake > 0.30 && speed > 4.0) || lat_load > 0.42 || slip_ratio_t > 0.18
                        } else {
                            slip_ratio_t > 0.13 || (gas_eff > 0.72 && speed < 20.0) || lat_load > 0.48
                        }
                    } else {
                        false
                    };
                    let wet_slip = telem.water[i] && speed > 3.0;
                    let st = if telem.flat[i] {
                        4 // flashing hollow red rim (burst / missing)
                    } else if !telem.grounded[i] {
                        0 // airborne
                    } else if telem.offroad[i] || wet_slip || corner_sliding || temps_now[i] > 102.0 {
                        3 // red (sliding / offroad / wet hydroplane / overheated)
                    } else if corner_working || temps_now[i] > 84.0 {
                        2 // amber (working hard / hot)
                    } else if telem.water[i] || (temps_now[i] < 40.0 && speed < 2.0) {
                        5 // blue (wet parked / cold at rest)
                    } else {
                        1 // green (optimal grip)
                    };
                    menu::LIVE_TIRE_STATES[i].store(st, Ordering::Relaxed);
                }
                if ffb_hist_tick % 500 == 0 {
                    log_msg(&format!(
                        "tire diag: spd={speed:.1} slip_r={slip_ratio_t:.2} g={:?} off={:?} wat={:?} flat={:?} skid=[{:.2},{:.2},{:.2},{:.2}] temp=[{:.0},{:.0},{:.0},{:.0}] st=[{},{},{},{}]",
                        telem.grounded, telem.offroad, telem.water, telem.flat,
                        telem.skid[0], telem.skid[1], telem.skid[2], telem.skid[3],
                        temps_now[0], temps_now[1], temps_now[2], temps_now[3],
                        menu::LIVE_TIRE_STATES[0].load(Ordering::Relaxed),
                        menu::LIVE_TIRE_STATES[1].load(Ordering::Relaxed),
                        menu::LIVE_TIRE_STATES[2].load(Ordering::Relaxed),
                        menu::LIVE_TIRE_STATES[3].load(Ordering::Relaxed),
                    ));
                }
            }

            // Optional SimHub UDP Telemetry (Forza Horizon 5 Data Out 324-byte packet, ~62.5 Hz).
            // Uses real computed lateral slip ratio & slip angle (no raw wheel+0xBB4 enum or stuck skid=1.0).
            if cfg.simhub_enabled {
                simhub_bridge.set_port(cfg.simhub_port);
                let paused = gearbox::is_sim_paused() || menu::MENU_OPEN.load(Ordering::Relaxed);
                let mut sflags = 0u16;
                if telem.valid && !paused {
                    sflags |= simhub::FLAG_VALID;
                }
                if paused {
                    sflags |= simhub::FLAG_PAUSED;
                }
                if gearbox::is_engine_off() {
                    sflags |= simhub::FLAG_STALLED;
                }
                if telem.offroad.iter().any(|&x| x) {
                    sflags |= simhub::FLAG_OFFROAD;
                }
                if telem.water.iter().any(|&x| x) {
                    sflags |= simhub::FLAG_WATER;
                }
                let slip_lat = if speed > 1.5 { (telem.v_lat / speed).clamp(-1.5, 1.5) } else { 0.0 };
                let slip_ang = if speed > 1.5 {
                    telem.v_lat.atan2(telem.v_fwd.abs().max(1.0)).clamp(-1.5, 1.5)
                } else {
                    0.0
                };
                let hb_sr = if hb_analog_raw > 0.20 && speed > 1.5 { 1.0 } else { 0.0 };
                let pkt = simhub::TelemetryPacket {
                    flags: sflags,
                    speed_ms: speed,
                    v_fwd: telem.v_fwd,
                    v_lat: telem.v_lat,
                    yaw_rate: telem.yaw_rate,
                    g_lon: f32::from_bits(menu::LIVE_G_LON_BITS.load(Ordering::Relaxed)),
                    g_lat: f32::from_bits(menu::LIVE_G_LAT_BITS.load(Ordering::Relaxed)),
                    steer: drift_steer,
                    gas,
                    brake,
                    clutch,
                    rpm: f32::from_bits(gearbox::SHOWN_RPM.load(Ordering::Relaxed)),
                    max_rpm: f32::from_bits(gearbox::SHOWN_TOP_RPM.load(Ordering::Relaxed)),
                    gear: gearbox::SHOWN_GEAR.load(Ordering::Relaxed),
                    susp_comp: telem.susp_comp,
                    slip_ratio: [
                        (brake * 0.65).max(slip_lat.abs() * 0.55),
                        (brake * 0.65).max(slip_lat.abs() * 0.55),
                        slip_lat.abs().max(hb_sr),
                        slip_lat.abs().max(hb_sr),
                    ],
                    slip_angle: [slip_ang * 0.6, slip_ang * 0.6, slip_ang, slip_ang],
                    grounded: telem.grounded,
                    model_hash: telem.model_hash,
                };
                simhub_bridge.maybe_send(&pkt);
            }

            // Optional 25 Hz CSV Telemetry Logger (`WheelFFB_telemetry.csv`)
            if cfg.csv_log && telem.valid && ffb_hist_tick % 10 == 0 {
                static CSV_START: std::sync::LazyLock<std::time::Instant> =
                    std::sync::LazyLock::new(std::time::Instant::now);
                static CSV_HDR: AtomicBool = AtomicBool::new(false);
                if let Some(dir) = config::INI_DIR.get() {
                    let path = dir.join("WheelFFB_telemetry.csv");
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                        use std::io::Write;
                        if !CSV_HDR.swap(true, Ordering::Relaxed) {
                            let _ = writeln!(f, "time_s,speed_kmh,rpm,gear,steer,gas,brake,clutch,g_lat,g_lon,drift_deg,ffb,temp_fl,temp_fr,temp_rl,temp_rr");
                        }
                        let _ = writeln!(
                            f,
                            "{:.2},{:.1},{:.0},{},{:.3},{:.3},{:.3},{:.3},{:.2},{:.2},{:.1},{:.3},{:.1},{:.1},{:.1},{:.1}",
                            CSV_START.elapsed().as_secs_f32(),
                            speed * 3.6,
                            f32::from_bits(gearbox::SHOWN_RPM.load(Ordering::Relaxed)),
                            gearbox::SHOWN_GEAR.load(Ordering::Relaxed),
                            drift_steer,
                            gas,
                            brake,
                            clutch,
                            f32::from_bits(menu::LIVE_G_LAT_BITS.load(Ordering::Relaxed)),
                            f32::from_bits(menu::LIVE_G_LON_BITS.load(Ordering::Relaxed)),
                            f32::from_bits(menu::LIVE_DRIFT_DEG_BITS.load(Ordering::Relaxed)),
                            final_cf_norm,
                            temps_now[0], temps_now[1], temps_now[2], temps_now[3],
                        );
                    }
                }
            }

            // Auto-FFB Clipping Tuner: samples peak FFB over ~3s windows and trims ffb_gain automatically.
            if cfg.auto_ffb && telem.valid && speed > 4.0 {
                static AUTO_PEAK_BITS: AtomicU32 = AtomicU32::new(0);
                static AUTO_TICKS: AtomicU32 = AtomicU32::new(0);
                let cur_out = (shaped_cf * gain).abs();
                let prev_peak = f32::from_bits(AUTO_PEAK_BITS.load(Ordering::Relaxed));
                if cur_out > prev_peak {
                    AUTO_PEAK_BITS.store(cur_out.to_bits(), Ordering::Relaxed);
                }
                let ticks = AUTO_TICKS.fetch_add(1, Ordering::Relaxed) + 1;
                if ticks >= 750 {
                    AUTO_TICKS.store(0, Ordering::Relaxed);
                    let peak = f32::from_bits(AUTO_PEAK_BITS.swap(0, Ordering::Relaxed));
                    if peak > 0.98 {
                        config::update_config(|c| c.ffb_gain = (c.ffb_gain - 0.02).clamp(0.40, 1.40));
                    } else if peak > 0.25 && peak < 0.78 && raw_steer.abs() > 0.18 {
                        config::update_config(|c| c.ffb_gain = (c.ffb_gain + 0.02).clamp(0.40, 1.40));
                    }
                }
            }
            // Real tire scrub damping: heavy dry-steering resistance at standstill (0-3 m/s),
            // freeing up as tires roll (4-15 m/s), then rising gently with aero/gyro at highway speeds.
            let speed_damper = if telem.valid {
                if cfg.dry_steer_scrub && speed < 3.5 {
                    1.15 - (speed / 3.5) * 0.65
                } else {
                    0.50 + ((speed - 3.5).max(0.0) / 40.0).clamp(0.0, 0.45)
                }
            } else {
                0.25
            };
            let cur_damper = (cfg.damper * speed_damper * cls_d * gain * DI_FFNOMINALMAX as f32) as i32;
            let polarity = if cfg.ffb_invert { -1 } else { 1 };
            // Directional Crash / Curb-Slam Kick (decays over ~75ms; separate from smooth steering rack).
            static IMPACT_KICK: AtomicU32 = AtomicU32::new(0);
            static PREV_GLAT_I: AtomicU32 = AtomicU32::new(0);
            let cur_glat_i = f32::from_bits(menu::LIVE_G_LAT_BITS.load(Ordering::Relaxed));
            let prev_glat_i = f32::from_bits(PREV_GLAT_I.swap(cur_glat_i.to_bits(), Ordering::Relaxed));
            let mut kick_now = f32::from_bits(IMPACT_KICK.load(Ordering::Relaxed)) * 0.88;
            let d_glat = cur_glat_i - prev_glat_i;
            if telem.valid && !telem.is_boat && d_glat.abs() > 0.36 && speed > 2.5 {
                kick_now = (-d_glat * 0.65).clamp(-0.65, 0.65);
            }
            IMPACT_KICK.store(kick_now.to_bits(), Ordering::Relaxed);
            // Subtle heat-fade on steering torque if front tires overheat (>100 C).
            let front_temp_max = temps_now[0].max(temps_now[1]);
            let heat_fade = if !telem.is_boat && front_temp_max > 100.0 {
                (1.0 - ((front_temp_max - 100.0) / 28.0) * 0.14).clamp(0.86, 1.0)
            } else {
                1.0
            };
            let cf_total = (smoothed_cf * heat_fade + kick_now).clamp(-1.0, 1.0);
            let cf_i = polarity * (cf_total * gain * DI_FFNOMINALMAX as f32) as i32;
            let low_u = (extra_low * gain * DI_FFNOMINALMAX as f32).max(0.0) as u32;
            let high_u = (extra_high * gain * 0.85 * DI_FFNOMINALMAX as f32).max(0.0) as u32;
            let road_u = (extra_road * gain * DI_FFNOMINALMAX as f32).max(0.0) as u32;
            if telem.valid {
                static FFB_LOG_TICK: AtomicU32 = AtomicU32::new(0);
                if FFB_LOG_TICK.fetch_add(1, Ordering::Relaxed) % 250 == 0 {
                    log_msg(&format!(
                        "ffb tick: speed={speed:.1} v_fwd={:.1} steer={raw_steer:.2} cf={cf_i} low={low_u} high={high_u} road={road_u} tc={}/{} abs={}",
                        telem.v_fwd,
                        cfg.tc_level,
                        u8::from(menu::LIVE_TC_ACTIVE.load(Ordering::Relaxed)),
                        u8::from(menu::LIVE_ABS_ACTIVE.load(Ordering::Relaxed)),
                    ));
                }
            }
            ffb.update(&devs[0].dev, cf_i, low_u, high_u, road_u, road_period, cur_damper);
        }

        std::thread::sleep(Duration::from_millis(4));
    }

    drop(ffb);
    dinput::shutdown(&mut devs);
    CONNECTED.store(false, Ordering::Release);
}

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(hinst: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    const DLL_PROCESS_ATTACH: u32 = 1;
    const DLL_PROCESS_DETACH: u32 = 0;

    if reason == DLL_PROCESS_ATTACH {
        unsafe {
            let _ = DisableThreadLibraryCalls(hinst.into());
        }
        let dir = module_dir(hinst.into());
        let _ = INI_DIR.set(dir.clone());
        let cfg = config::load_from_dir(dir);
        if cfg.enabled {
            std::thread::Builder::new()
                .name("wheel-ffb".into())
                .spawn(worker)
                .ok();
            std::thread::Builder::new()
                .name("wheel-menu".into())
                .spawn(|| menu::run_menu_thread(&STOP_REQUESTED))
                .ok();
            std::thread::Builder::new()
                .name("wheel-hud".into())
                .spawn(|| hud::run_hud_thread(&STOP_REQUESTED))
                .ok();
        }
    } else if reason == DLL_PROCESS_DETACH {
        STOP_REQUESTED.store(true, Ordering::Release);
    }
    BOOL(1)
}
