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
mod hud;
mod leds;
mod menu;
mod simhub;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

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
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE, SendInput,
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
static ANALOG_HANDBRAKE: AtomicBool = AtomicBool::new(false);
static PAD_HORN: AtomicBool = AtomicBool::new(false);
static PAD_LIGHTS: AtomicBool = AtomicBool::new(false);
static CUR_VEH_PTR: AtomicUsize = AtomicUsize::new(0);
static SET_ENGINE_ON_FN: AtomicUsize = AtomicUsize::new(0);
static EXIT_VEH_PTR: AtomicUsize = AtomicUsize::new(0);
static KEEP_ENGINE_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static LAST_ENGINE_HOLD_MS: AtomicU64 = AtomicU64::new(0);
static MOD_START: LazyLock<Instant> = LazyLock::new(Instant::now);

#[inline]
fn now_ms() -> u64 {
    MOD_START.elapsed().as_millis() as u64
}
static ADDRS: OnceLock<Addrs> = OnceLock::new();
static LATEST_TELEM: Mutex<WheelTelemetry> = Mutex::new(WheelTelemetry::ZERO);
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

fn is_game_foreground() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

fn is_pedal_device(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("pedal")
        || l.contains("heusinkveld")
        || l.contains("mt-12")
        || l.contains("mt12")
        || l.contains("t-lcm")
        || l.contains("tlcm")
        || l.contains("sr-p")
        || l.contains("srp")
        || l.contains("simjack")
        || l.contains("csl")
        || l.contains("clubsport")
}

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::PoisonError;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Call once in DllMain right after resolving the DLL directory.
fn init_log_path(dll_dir: &std::path::Path) {
    let primary = dll_dir.join("WheelFFB.log");
    let chosen = if OpenOptions::new().create(true).append(true).open(&primary).is_ok() {
        primary
    } else {
        std::env::temp_dir().join("WheelFFB.log")
    };
    let _ = LOG_PATH.set(chosen);
}

fn write_log_line(msg: &str) {
    let path = LOG_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::temp_dir().join("WheelFFB.log"));

    let _guard = LOG_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{msg}");
    }
}

/// Always writes to WheelFFB.log (use for startup, errors, rescans, and panics).
pub fn log_always(msg: &str) {
    write_log_line(msg);
}

/// Respects `log=1` in WheelFFB.ini (use for verbose/periodic telemetry logs).
pub fn log_msg(msg: &str) {
    if !config::get_config().log {
        return;
    }
    write_log_line(msg);
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            *s
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.as_str()
        } else {
            "non-string panic payload"
        };
        log_always(&format!("[PANIC] at {loc}: {payload}"));
    }));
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
    frame_id: u64,
    v_fwd: f32,
    v_lat: f32,
    raw_dv_fwd: f32,
    raw_dv_lat: f32,
    g_lon: f32,
    g_lat: f32,
    yaw_rate: f32,
    fwd_x: f32,
    fwd_y: f32,
    vel_x: f32,
    vel_y: f32,
    num_wheels: u32,
    susp_comp: [f32; 4],
    slip_lat: [f32; 4],
    skid: [f32; 4],
    grounded: [bool; 4],
    offroad: [bool; 4],
    water: [bool; 4],
    model_hash: u64,
}

impl WheelTelemetry {
    const ZERO: Self = Self {
        valid: false,
        frame_id: 0,
        v_fwd: 0.0,
        v_lat: 0.0,
        raw_dv_fwd: 0.0,
        raw_dv_lat: 0.0,
        g_lon: 0.0,
        g_lat: 0.0,
        yaw_rate: 0.0,
        fwd_x: 0.0,
        fwd_y: 0.0,
        vel_x: 0.0,
        vel_y: 0.0,
        num_wheels: 0,
        susp_comp: [0.0; 4],
        slip_lat: [0.0; 4],
        skid: [0.0; 4],
        grounded: [false; 4],
        offroad: [false; 4],
        water: [false; 4],
        model_hash: 0,
    };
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
    camera::tick_view_mode(); // Item 7: camera view mode cycling.
    let cfg = config::get_config();
    let prev_veh = CUR_VEH_PTR.load(Ordering::Relaxed);
    let now = now_ms();

    if let Some(a) = ADDRS.get() {
        let telem = unsafe { read_telemetry(a) };
        DRIVING_ACTIVE.store(telem.valid, Ordering::Relaxed);
        if let Ok(mut slot) = LATEST_TELEM.lock() {
            *slot = telem;
        }
        if telem.valid {
            KEEP_ENGINE_UNTIL_MS.store(0, Ordering::Relaxed);
            EXIT_VEH_PTR.store(0, Ordering::Relaxed);
        } else if prev_veh != 0 && cfg.keep_engine_on_exit && !gearbox::is_engine_off() {
            // Player exited vehicle without manually turning engine off: keep engine alive through exit.
            EXIT_VEH_PTR.store(prev_veh, Ordering::Relaxed);
            KEEP_ENGINE_UNTIL_MS.store(now + 2500, Ordering::Relaxed);
            LAST_ENGINE_HOLD_MS.store(0, Ordering::Relaxed);
        }
    }

    let engine_fn = SET_ENGINE_ON_FN.load(Ordering::Relaxed);
    let cmd = gearbox::take_engine_cmd();
    let driving = DRIVING_ACTIVE.load(Ordering::Relaxed);
    if cmd != 0 && driving {
        let veh = CUR_VEH_PTR.load(Ordering::Relaxed);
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

    // Keep engine running after exiting vehicle (Item 6).
    if !driving && engine_fn != 0 && now < KEEP_ENGINE_UNTIL_MS.load(Ordering::Relaxed) {
        let exit_veh = EXIT_VEH_PTR.load(Ordering::Relaxed);
        let last = LAST_ENGINE_HOLD_MS.load(Ordering::Relaxed);
        if ptr_ok(exit_veh) && now.saturating_sub(last) >= 80 {
            LAST_ENGINE_HOLD_MS.store(now, Ordering::Relaxed);
            let ecs_id = unsafe { *((exit_veh as *const u8).add(0x9C) as *const u32) };
            if (ecs_id & 0x3E_0000) == 0x4_0000 {
                let f: unsafe extern "C" fn(*const u8, bool, bool, f32, bool) =
                    unsafe { std::mem::transmute(engine_fn) };
                unsafe { f(exit_veh as *const u8, true, true, -1.0, false) };
            } else {
                KEEP_ENGINE_UNTIL_MS.store(0, Ordering::Relaxed);
            }
        }
    }

    // Manual Ignition Only (Item 5): block pedal/trigger auto-start while engine is off.
    let manual_ign_block = driving
        && cfg.manual_ignition_only
        && cfg.bind_starter.is_some()
        && gearbox::is_engine_off();
    if manual_ign_block {
        let veh = CUR_VEH_PTR.load(Ordering::Relaxed);
        let last = LAST_ENGINE_HOLD_MS.load(Ordering::Relaxed);
        if ptr_ok(veh) && engine_fn != 0 && now.saturating_sub(last) >= 100 {
            LAST_ENGINE_HOLD_MS.store(now, Ordering::Relaxed);
            let f: unsafe extern "C" fn(*const u8, bool, bool, f32, bool) =
                unsafe { std::mem::transmute(engine_fn) };
            unsafe { f(veh as *const u8, false, true, -1.0, true) };
        }
        if !io_pad.is_null() && !gearbox::is_sim_paused() {
            unsafe {
                *(io_pad.add(0x48) as *mut f32) = 0.0; // LT
                *(io_pad.add(0x4C) as *mut f32) = 0.0; // RT
                let btns = io_pad.add(0x30) as *mut u32;
                *btns &= !((1 << 0) | (1 << 1));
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
            let pad_lx = unsafe { *(io_pad.add(0x38) as *const f32) };

            // Let both wheel and controller work together: whichever input is stronger wins.
            if !pad_lx.is_finite() || out_steer.abs() >= pad_lx.abs() {
                unsafe { *(io_pad.add(0x38) as *mut f32) = out_steer };
                static LOG_STICK: AtomicBool = AtomicBool::new(false);
                if !LOG_STICK.swap(true, Ordering::Relaxed) {
                    log_msg(&format!("hook_set_left_stick active linear={out_steer:.3}"));
                }
            }
        }
        if ANALOG_MODE_ACTIVE.load(Ordering::Relaxed) {
            let gas = f32::from_bits(ANALOG_GAS_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            let brk = f32::from_bits(ANALOG_BRAKE_BITS.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            unsafe {
                let lt_ptr = io_pad.add(0x48) as *mut f32;
                let rt_ptr = io_pad.add(0x4C) as *mut f32;
                let lt_val = (*lt_ptr).max(brk);
                let rt_val = (*rt_ptr).max(gas);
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
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if CONNECTED.load(Ordering::Relaxed)
            && DRIVING_ACTIVE.load(Ordering::Relaxed)
            && WHEEL_ENABLED.load(Ordering::Relaxed)
        {
            let raw = f32::from_bits(RAW_STEER_BITS.load(Ordering::Relaxed));
            if raw.abs() > 0.01 && x0.abs() > 0.01 && x0.signum() == raw.signum() {
                return x0;
            }
        }
        out
    }))
    .unwrap_or(out)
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

        // Compute per-frame G-forces (from real frame dt) and pre-filter crash deltas on the game thread.
        static FRAME_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static PREV_FRAME_VEH: AtomicUsize = AtomicUsize::new(0);
        static PREV_FRAME_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static PREV_FRAME_VELS: Mutex<[f32; 4]> = Mutex::new([0.0; 4]); // raw_fwd, raw_lat, sm_fwd, sm_lat
        static PREV_G: Mutex<[f32; 2]> = Mutex::new([0.0; 2]); // g_lon, g_lat

        let frame_id = FRAME_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let (mut raw_dv_fwd, mut raw_dv_lat, mut g_lon, mut g_lat) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        if let (Ok(mut pv), Ok(mut pg)) = (PREV_FRAME_VELS.lock(), PREV_G.lock()) {
            let prev_v = PREV_FRAME_VEH.swap(veh as usize, Ordering::Relaxed);
            if prev_v != veh as usize {
                *pv = [v_fwd_raw, v_lat_raw, v_fwd, v_lat];
                *pg = [0.0, 0.0];
                PREV_FRAME_MS.store(now_ms, Ordering::Relaxed);
            } else {
                let last_ms = PREV_FRAME_MS.load(Ordering::Relaxed);
                let dt_s = (now_ms.saturating_sub(last_ms) as f32) / 1000.0;
                if dt_s >= 0.004 {
                    raw_dv_fwd = v_fwd_raw - pv[0];
                    raw_dv_lat = v_lat_raw - pv[1];
                    let dt_clamped = dt_s.clamp(0.004, 0.10);
                    let cur_glon = ((v_fwd - pv[2]) / (dt_clamped * 9.81)).clamp(-1.5, 1.5);
                    let cur_glat = ((v_lat - pv[3]) / (dt_clamped * 9.81) + (v_fwd * yaw_rate) / 9.81)
                        .clamp(-1.5, 1.5);
                    pg[0] = pg[0] * 0.70 + cur_glon * 0.30;
                    pg[1] = pg[1] * 0.70 + cur_glat * 0.30;
                    *pv = [v_fwd_raw, v_lat_raw, v_fwd, v_lat];
                    PREV_FRAME_MS.store(now_ms, Ordering::Relaxed);
                }
                g_lon = pg[0];
                g_lat = pg[1];
            }
        }

        let num_wheels = *(veh_comp.add(0x94) as *const u32);
        let wheels_ptr = *(veh_comp.add(0x98) as *const *const *const u8);
        let mut out = WheelTelemetry {
            valid: true,
            frame_id,
            v_fwd,
            v_lat,
            raw_dv_fwd,
            raw_dv_lat,
            g_lon,
            g_lat,
            yaw_rate,
            fwd_x: forward.x,
            fwd_y: forward.y,
            vel_x: vel_x_clean,
            vel_y: vel_y_clean,
            num_wheels,
            model_hash,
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
                out.water[i] = (flags & 0x1_0000) != 0;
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
        LearnTarget::CenterView => if let Some(b) = btn { cfg.bind_center_view = Some(b); },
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

    let mut ready = false;
    while !STOP_REQUESTED.load(Ordering::Acquire) {
        if let Some((base, size)) = find_title_module() {
            gearbox::install(base, size);
            camera::install(base, size);
            if let Some(a) = resolve_addrs(base, size) {
                let set_left_stick = a.set_left_stick;
                let speed_steer_curve = a.speed_steer_curve;
                let _ = ADDRS.set(a);
                install_left_stick_hook(set_left_stick);
                if let Some(ss) = speed_steer_curve {
                    install_speed_steer_hook(ss);
                }
                ready = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if !ready {
        return;
    }

    let mut devs = dinput::init_devices();
    let init_cfg = config::get_config();
    let damper_coeff = (init_cfg.damper * init_cfg.ffb_gain * DI_FFNOMINALMAX as f32) as i32;
    let mut ffb = if !devs.is_empty() {
        Some(FfbRig::new(&devs[0].dev, devs[0].has_ffb, damper_coeff))
    } else {
        log_msg("WheelFFB: no wheel detected (running in controller/camera/telemetry mode)");
        None
    };
    let wheel_leds = leds::WheelLeds::open(); // Attempt to open wheel LED interface (Fanatec, Logitech, etc.)
    let mut simhub = simhub::SimHubBridge::new(init_cfg.simhub_port); // Attempt to connect to SimHub immediately on startup (will retry every 5s if not connected)

    for (i, d) in devs.iter().enumerate() {
        log_msg(&format!(
            "WheelFFB dev[{i}]: '{}' ffb={} x_range=({},{})",
            d.name, d.has_ffb, d.x_range.0, d.x_range.1
        ));
    }
    CONNECTED.store(!devs.is_empty(), Ordering::Release);

    let mut pedal_mode = PedalCalib::Uncalibrated; // Primary pedal calibration mode (DirectInput device #0)
    let mut sec_pedal_mode = PedalCalib::Uncalibrated; // Secondary pedal calibration mode (DirectInput device #1)
    let mut prev_susp = [0.0f32; 2]; // Previous suspension compression for smoothing FFB bump forces (front/rear)
    let mut prev_frame_id = 0u64; // Previous telemetry frame ID for detecting new frames
    let mut crash_kick = 0.0f32; // Crash kick force accumulator (for FFB)
    let mut ffb_smooth = 0.0f32; // Smoothed FFB force accumulator (for FFB)
    let mut last_tick = std::time::Instant::now(); // Last tick timestamp for computing delta time between frames
    let mut prev_up = false; // Previous state of the "shift up" button (for detecting rising edges)
    let mut prev_down = false; // Previous state of the "shift down" button (for detecting rising edges)
    let mut gas_held = false; // Previous state of the gas pedal (for detecting rising edges)
    let mut brake_held = false; // Previous state of the brake pedal (for detecting rising edges)
    let mut hb_held = false; // Previous state of the handbrake (for detecting rising edges)
    let mut horn_held = false;
    let mut prev_lights = false;
    let mut prev_starter = false;
    let mut auto_rev = false;
    let mut prev_auto_rev = false;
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
    while !STOP_REQUESTED.load(Ordering::Acquire) {
        if menu::take_rescan_req() {
            ffb = None;
            dinput::shutdown(&mut devs);
            devs = dinput::init_devices();
            pedal_mode = PedalCalib::Uncalibrated;
            sec_pedal_mode = PedalCalib::Uncalibrated;
            if !devs.is_empty() {
                let c = config::get_config();
                let dc = (c.damper * c.ffb_gain * DI_FFNOMINALMAX as f32) as i32;
                ffb = Some(FfbRig::new(&devs[0].dev, devs[0].has_ffb, dc));
                CONNECTED.store(true, Ordering::Release);
                log_msg(&format!("WheelFFB: rescanned {} device(s)", devs.len()));
            } else {
                CONNECTED.store(false, Ordering::Release);
                log_msg("WheelFFB: rescan found 0 wheel/pedal devices");
            }
        }

        if !devs.is_empty() {
            let (damper_ref, cf_ref) = match ffb.as_ref() {
                Some(f) => (f.damper_fx.as_ref(), f.cf_fx.as_ref()),
                None => (None, None),
            };
            dinput::poll_all(&mut devs, damper_ref, cf_ref);

            if let Some(target) = menu::take_pending_learn() {
                dinput::start_learn(target, &devs);
            }
            if let Some((target, ax, btn)) = dinput::check_learn_mode(&devs) {
                config::update_config(|c| apply_learn_result(c, target, ax, btn));
                menu::on_learn_completed(target);
            }
        }

        let dt = last_tick.elapsed().as_secs_f32().clamp(0.001, 0.05);
        last_tick = std::time::Instant::now();

        let cfg = config::get_config();
        WHEEL_ENABLED.store(cfg.enabled, Ordering::Relaxed);
        let telem = LATEST_TELEM.lock().map(|g| *g).unwrap_or_default();
        let game_fg = is_game_foreground();
        let new_frame = telem.valid && telem.frame_id != prev_frame_id;
        if telem.valid && !prev_valid {
            log_msg(&format!(
                "WheelFFB: entered vehicle (v_fwd={:.2}, wheels={})",
                telem.v_fwd, telem.num_wheels
            ));
        }
        prev_valid = telem.valid;

        // Steering (DirectInput primary; only fall back to winmm if no DirectInput device is bound/present)
        let di_steer = if devs.is_empty() {
            0.0
        } else if let Some(bind) = cfg.bind_steer {
            dinput::read_bound_steer(&devs, bind)
        } else if devs[0].poll_ok {
            let dev0 = &devs[0];
            let mid = (dev0.x_range.0 as f32 + dev0.x_range.1 as f32) * 0.5;
            let half = ((dev0.x_range.1 as f32 - dev0.x_range.0 as f32) * 0.5).max(1.0);
            ((dev0.state.lX as f32 - mid) / half).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let steer_norm = di_steer; 

        let hw_angle = cfg.hw_angle.clamp(180.0, 1440.0);
        let lock_angle = cfg.lock_angle.clamp(180.0, 1080.0);
        let unclamped_steer = steer_norm * (hw_angle / lock_angle);
        let raw_steer = unclamped_steer.clamp(-1.0, 1.0);
        RAW_STEER_BITS.store(raw_steer.to_bits(), Ordering::Relaxed);

        const STEER_CENTER_DZ: f32 = 0.012; // ~5 deg on 900-deg wheel: absorbs gear backlash so anti_deadzone doesn't drift
        let dz_steer = if raw_steer.abs() <= STEER_CENTER_DZ {
            0.0
        } else {
            raw_steer.signum() * ((raw_steer.abs() - STEER_CENTER_DZ) / (1.0 - STEER_CENTER_DZ))
        };
        let shaped_steer = if dz_steer == 0.0 {
            0.0
        } else {
            // Slight progressive curve gives better turn-in authority at 100+ km/h on 900-deg wheels.
            dz_steer.signum() * dz_steer.abs().powf(0.78)
        };
        let linear = if shaped_steer == 0.0 {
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

        // Pedals & Handbrake (+ user-configurable deadzone)
        let apply_dz = |v: f32| -> f32 {
            let dz = cfg.pedal_deadzone.clamp(0.0, 0.15);
            if v <= dz { 0.0 } else { ((v - dz) / (1.0 - dz)).clamp(0.0, 1.0) }
        };
        let (raw_gas_p, raw_brk_p) = if devs.is_empty() {
            (0.0, 0.0)
        } else if let (Some(gb), Some(bb)) = (cfg.bind_gas, cfg.bind_brake) {
            (
                dinput::read_bound_pedal(&devs, gb),
                dinput::read_bound_pedal(&devs, bb),
            )
        } else if devs.len() > 1 && devs[1].poll_ok && is_pedal_device(&devs[1].name) {
            let (sg, sb) = dinput::map_pedals_auto(&mut sec_pedal_mode, devs[1].state.lY, devs[1].state.lRz);
            if !matches!(sec_pedal_mode, PedalCalib::Uncalibrated) {
                (sg, sb)
            } else if devs[0].poll_ok {
                dinput::map_pedals_auto(&mut pedal_mode, devs[0].state.lY, devs[0].state.lRz)
            } else {
                (0.0, 0.0)
            }
        } else if devs[0].poll_ok {
            dinput::map_pedals_auto(&mut pedal_mode, devs[0].state.lY, devs[0].state.lRz)
        } else {
            (0.0, 0.0)
        };
        let gas = apply_dz(raw_gas_p);
        let brake = apply_dz(raw_brk_p);

        let mut clutch = if let Some(cb) = cfg.bind_clutch {
            apply_dz(dinput::read_bound_pedal(&devs, cb))
        } else if devs.len() > 1 && devs[1].poll_ok && is_pedal_device(&devs[1].name) {
            // Auto-calibrate clutch on Slider0 only for actual pedal sets (ignoring 0/32768 uninitialized)
            let raw = dinput::axis_raw(&devs[1].state, AxisId::Slider0);
            if raw == 0 || raw == 32768 {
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
        gearbox::set_starter_held(starter_now);
        if telem.valid && starter_now && !prev_starter {
            gearbox::toggle_manual_engine();
        }
        prev_starter = starter_now;
        let auto_rev_enabled =
            cfg.transmission == TransmissionMode::Automatic && cfg.bind_auto_reverse.is_some();
        if !telem.valid || !auto_rev_enabled {
            auto_rev = false;
            prev_auto_rev = false;
        } else {
            let auto_rev_now = cfg
                .bind_auto_reverse
                .is_some_and(|b| dinput::read_bound_button(&devs, b));
            if auto_rev_now && !prev_auto_rev && telem.v_fwd.abs() < 2.0 {
                auto_rev = !auto_rev;
                log_msg(&format!(
                    "auto_rev: switched to {}",
                    if auto_rev { "REVERSE" } else { "DRIVE" }
                ));
            }
            prev_auto_rev = auto_rev_now;
        }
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
            let center_btn = cfg.bind_center_view.is_some_and(|b| dinput::read_bound_button(&devs, b));
            if center_btn && !prev_center_view {
                camera::request_recenter();
            }
            prev_center_view = center_btn;
            if brake > 0.08 || clutch > 0.45 || gearbox::is_stalled() {
                menu::CRUISE_ACTIVE.store(false, Ordering::Relaxed);
            }
        } else {
            menu::CRUISE_ACTIVE.store(false, Ordering::Relaxed);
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

        let hb = if devs.is_empty() {
            false
        } else if let Some(hb_ax) = cfg.bind_handbrake_axis {
            dinput::read_bound_pedal(&devs, hb_ax) > 0.25
        } else if let Some(hb_bind) = cfg.bind_handbrake {
            dinput::read_bound_button(&devs, hb_bind)
        } else {
            false
        };

        // Gearbox + Shift handling
        let (shift_up_now, shift_down_now) = if devs.is_empty() {
            (false, false)
        } else if let (Some(ub), Some(db)) = (cfg.bind_shift_up, cfg.bind_shift_down) {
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
        if game_fg && telem.valid && !menu::MENU_OPEN.load(Ordering::Relaxed) {
            let fov_dec = unsafe { GetAsyncKeyState(0x6D) } < 0; // Numpad -
            let fov_inc = unsafe { GetAsyncKeyState(0x6B) } < 0; // Numpad +
            let fov_rst = unsafe { GetAsyncKeyState(0x6A) } < 0; // Numpad *
            if fov_dec && !prev_fov_dec { camera::adjust_current_fov(-0.02); }
            if fov_inc && !prev_fov_inc { camera::adjust_current_fov(0.02); }
            if fov_rst && !prev_fov_rst { camera::reset_current_fov(); }
            prev_fov_dec = fov_dec;
            prev_fov_inc = fov_inc;
            prev_fov_rst = fov_rst;

            let seat_up = unsafe { GetAsyncKeyState(0x68) } < 0; // Numpad 8
            let seat_dn = unsafe { GetAsyncKeyState(0x62) } < 0; // Numpad 2
            let seat_fw = unsafe { GetAsyncKeyState(0x66) } < 0; // Numpad 6
            let seat_bk = unsafe { GetAsyncKeyState(0x64) } < 0; // Numpad 4
            if seat_up && !prev_seat_up { camera::adjust_current_seat_z(0.02); }
            if seat_dn && !prev_seat_dn { camera::adjust_current_seat_z(-0.02); }
            if seat_fw && !prev_seat_fw { camera::adjust_current_seat_y(0.02); }
            if seat_bk && !prev_seat_bk { camera::adjust_current_seat_y(-0.02); }
            prev_seat_up = seat_up;
            prev_seat_dn = seat_dn;
            prev_seat_fw = seat_fw;
            prev_seat_bk = seat_bk;

        } else {
            prev_fov_dec = false;
            prev_fov_inc = false;
            prev_fov_rst = false;
            prev_seat_up = false;
            prev_seat_dn = false;
            prev_seat_fw = false;
            prev_seat_bk = false;
        }

        // Numpad 5: Toggle First Person / Third Person both in-car and on foot
        if game_fg && !menu::MENU_OPEN.load(Ordering::Relaxed) {
            static PREV_CAM_TOGGLE: AtomicBool = AtomicBool::new(false);
            let cam_toggle = unsafe { GetAsyncKeyState(0x65) } < 0; // Numpad 5
            if cam_toggle && !PREV_CAM_TOGGLE.swap(true, Ordering::Relaxed) {
                camera::toggle_fp();
            } else if !cam_toggle {
                PREV_CAM_TOGGLE.store(false, Ordering::Relaxed);
            }
        }
        camera::set_fp_dynamics(telem.v_fwd, telem.v_lat, telem.yaw_rate, gas, brake);
        let kb_gas = if game_fg
            && !gas_held
            && !menu::MENU_OPEN.load(Ordering::Relaxed)
            && unsafe { GetAsyncKeyState(0x57) } < 0
        {
            1.0f32
        } else {
            0.0f32
        };
        gearbox::set_inputs(telem.valid, speed, gas.max(kb_gas), clutch, h_gear);

        // Continuous throttle/brake output: either 250 Hz delta-sigma key PWM OR direct analog ioPad triggers.
        if game_fg && telem.valid && cfg.enabled && !menu::MENU_OPEN.load(Ordering::Relaxed) {
            let stalled = gearbox::is_engine_off();
            let manual_ign_lock = stalled && cfg.manual_ignition_only && cfg.bind_starter.is_some();
            let creep = gearbox::should_creep();
            let in_rev = if auto_rev_enabled {
                auto_rev
                } else {
                    cfg.transmission != TransmissionMode::Automatic
                    && gearbox::SHOWN_GEAR.load(Ordering::Relaxed) == 0
                    };

            let duty_of = |v: f32, p: f32| -> f32 {
                if v <= 0.04 {
                    0.0
                } else if v >= 0.90 {
                    1.0
                } else {
                    v.powf(p).clamp(0.05, 1.0)
                }
            };

            let clutch_disengaged = cfg.realistic_clutch
                && cfg.transmission != TransmissionMode::Automatic
                && clutch >= cfg.clutch_bite.clamp(0.40, 0.92);

            let (w_target, s_target, hb_hold) = if in_rev {
                let rev_gas = if stalled || clutch_disengaged {
                    0.0
                } else if gas <= 0.04 && creep {
                    0.28
                } else {
                    duty_of(gas, if cfg.pedals_as_keys { 1.15 } else { 1.0 })
                };
                let (rev_brk_w, rev_brk_hb) = if brake > 0.08 {
                    if !manual_ign_lock && telem.v_fwd < -0.4 {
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
                    if !manual_ign_lock
                     && (telem.v_fwd > 0.35
                         || (cfg.transmission == TransmissionMode::Automatic && !auto_rev_enabled))
                 {
                        (duty_of(brake, if cfg.pedals_as_keys { 1.10 } else { 1.0 }), false)
                    } else {
                        (0.0, true)
                    }
                } else {
                    (0.0, false)
                };
                (fwd_gas, fwd_brk_s, hb || fwd_brk_hb)
            };

            if cfg.pedals_as_keys {
                ANALOG_MODE_ACTIVE.store(false, Ordering::Relaxed);
                ANALOG_HANDBRAKE.store(false, Ordering::Relaxed);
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
                if g_now != gas_held {
                    gas_held = g_now;
                    send_key(0x11, g_now); // W
                }
                if b_now != brake_held {
                    brake_held = b_now;
                    send_key(0x1F, b_now); // S
                }
                if hb_hold != hb_held {
                    hb_held = hb_hold;
                    send_key(0x39, hb_hold); // Space
                }
            } else {
                if gas_held { gas_held = false; send_key(0x11, false); }
                if brake_held { brake_held = false; send_key(0x1F, false); }
                if hb_hold != hb_held {
                    hb_held = hb_hold;
                    send_key(0x39, hb_hold); // Space
                }
                ANALOG_GAS_BITS.store(w_target.to_bits(), Ordering::Relaxed);
                ANALOG_BRAKE_BITS.store(s_target.to_bits(), Ordering::Relaxed);
                ANALOG_HANDBRAKE.store(hb_hold, Ordering::Relaxed);
                ANALOG_MODE_ACTIVE.store(true, Ordering::Relaxed);
            }
        } else {
            ANALOG_MODE_ACTIVE.store(false, Ordering::Relaxed);
            ANALOG_HANDBRAKE.store(false, Ordering::Relaxed);
            if gas_held { gas_held = false; send_key(0x11, false); }
            if brake_held { brake_held = false; send_key(0x1F, false); }
            if hb_held { hb_held = false; send_key(0x39, false); }
        }

        // Update G-forces, 4-corner tire states, and shift LEDs even when no FFB wheel is connected.
        let paused = gearbox::is_sim_paused();
        if telem.valid && !paused {
            menu::LIVE_G_LON_BITS.store(telem.g_lon.to_bits(), Ordering::Relaxed);
            menu::LIVE_G_LAT_BITS.store(telem.g_lat.to_bits(), Ordering::Relaxed);
            for i in 0..4 {
                let st = if !telem.grounded[i] {
                    0
                } else if telem.offroad[i] || telem.water[i] || telem.skid[i] > 1.75 {
                    3
                } else if telem.skid[i] > 1.25 || telem.slip_lat[i].abs() > 2.2 {
                    2
                } else {
                    1
                };
                menu::LIVE_TIRE_STATES[i].store(st, Ordering::Relaxed);
            }
        }
        if let Some(ref leds) = wheel_leds {
            let rpm = f32::from_bits(gearbox::SHOWN_RPM.load(Ordering::Relaxed)).max(0.0);
            let top_rpm = f32::from_bits(gearbox::SHOWN_TOP_RPM.load(Ordering::Relaxed)).max(6500.0);
            leds.update(telem.valid && !paused && !gearbox::is_stalled(), (rpm / top_rpm).clamp(0.0, 1.0));
        }

        // Physics FFB + Engine RPM texture
        if let Some(ref mut ffb) = ffb && !devs.is_empty() && devs[0].has_ffb {
            if !cfg.enabled {
                ffb.update(&devs[0].dev, 0, 0, 0, 0);
            } else if gearbox::is_sim_paused() {
                // Hold wheel in place with steady damping and zero centering force;
                // do not decay ffb_smooth so tension resumes cleanly on unpause.
                let hold_damper = (0.45 * DI_FFNOMINALMAX as f32) as i32;
                ffb.update(&devs[0].dev, 0, 0, 0, hold_damper);
            } else {
                let (target_cf, extra_low, extra_high) = if telem.valid {
                let front_count = if telem.num_wheels >= 2 { 2 } else { 1 };
                let fl_g = telem.grounded[0];
                let fr_g = if front_count == 2 { telem.grounded[1] } else { fl_g };
                let any_g = telem.num_wheels == 0 || telem.grounded.iter().any(|&g| g);

                let sat: f32;
                let mut susp_bump_low = 0.0f32;
                let mut offroad_low = 0.0f32;
                let mut skid_high = 0.0f32;

                static SLIDE_EMA_BITS: AtomicU32 = AtomicU32::new(0);
                if any_g && speed > 0.6 {
                    // Clean progressive steering-rack feel + real drift counter-steer.
                    // Uses hardware GUID_Damper (no quantized 250Hz software vel_damp chatter).
                    let a = raw_steer.abs();
                    let steer_scaled = (a * 1.45).clamp(0.0, 1.0);
                    let steer_eq = raw_steer.signum() * steer_scaled.powf(0.85) * 0.90 * cfg.rack_weight;

                    // Drift counter-steer from lateral slip angle, smoothed with ~100ms EMA.
                    // Gated above 9.0 m/s (32 km/h) and >16 deg slip so start-off / slow turns never jerk.
                    let lat_slip = telem.v_lat.abs();
                    let slip_ratio = if speed > 1.0 { lat_slip / speed } else { 0.0 };
                    let raw_slide = if speed > 9.0 && telem.v_fwd > 4.5 && slip_ratio > 0.28 {
                        ((lat_slip - 2.8) / 3.2).clamp(0.0, 1.0)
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
                    let cs_gain = 1.05 + cfg.drift_assist * 0.65;
                    let drift_cs = (drift_angle * cs_gain * slide_soft).clamp(-0.65, 0.65);
                    let sat_drive = steer_eq + drift_cs;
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

                    // Tire pneumatic trail peak: builds to peak front grip (~2.0), then drops smoothly
                    // when pushing into understeer so you feel the front tires lose bite.
                    let avg_slip = if front_count == 2 {
                        (telem.slip_lat[0].abs() + telem.slip_lat[1].abs()) * 0.5
                    } else {
                        telem.slip_lat[0].abs()
                    };
                    let grip_scale = if fl_g || fr_g {
                        if avg_slip <= 2.0 {
                            0.88 + (avg_slip / 2.0) * 0.14
                        } else {
                            let scrub = ((avg_slip - 2.0) * 0.18).clamp(0.0, 0.54);
                            (1.02 - scrub).clamp(0.48, 1.02)
                        }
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
                        let bump_asym = ((d_fl - d_fr).abs() - 0.07).max(0.0) * (d_fl - d_fr).signum();
                        (bump_asym * 0.9 * speed_weight * cfg.road_gain).clamp(-0.08, 0.08)
                    } else {
                        0.0
                    };
                    if cfg.road_gain > 0.02 {
                        let bump_sum = (d_fl.abs() - 0.06).max(0.0) + (d_fr.abs() - 0.06).max(0.0);
                        susp_bump_low =
                            (bump_sum * 0.6 * speed_weight * cfg.road_gain).clamp(0.0, 0.25);
                    }

                    if new_frame {
                        let dv_fwd = telem.raw_dv_fwd;
                        let dv_lat = telem.raw_dv_lat;
                        let impact = (dv_fwd * dv_fwd + dv_lat * dv_lat).sqrt();
                        if cfg.road_gain > 0.02 && impact > 9.0 && speed > 5.0 {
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
                    } else {
                        crash_kick *= 0.94;
                    }

                    let target_sat = (raw_sat * cfg.sat_gain + asym_kick + crash_kick).clamp(-1.0, 1.0);

                    // Single-stage dt-aware low-pass filter: smooths 60Hz-to-250Hz steps without sluggish lag.
                    // Time constant tau ranges from 0 ms (0%) to ~34 ms (default 75%) to ~54 ms (95%).
                    let keep = cfg.ffb_smoothing.clamp(0.0, 0.95);
                    let tau = keep * keep * 0.060;
                    let alpha = if tau <= 1e-4 { 1.0 } else { 1.0 - (-dt / tau).exp() };
                    ffb_smooth = (ffb_smooth + (target_sat - ffb_smooth) * alpha).clamp(-1.0, 1.0);
                    sat = ffb_smooth;

                    let max_skid =
                        telem.skid[0].max(if front_count == 2 { telem.skid[1] } else { 0.0 });

                    // Offroad / gravel / water surface texture (smooth asphalt stays 100% calm).
                    if (telem.offroad[0] || telem.offroad[1] || telem.water[0] || telem.water[1])
                        && speed > 2.5
                    {
                        let surf_scale = (0.55 + cfg.road_gain).clamp(0.55, 2.0);
                        offroad_low = (speed / 35.0).clamp(0.08, 0.24) * surf_scale;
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
                    let decay = (dt * 5.0).clamp(0.0, 1.0);
                    ffb_smooth += (0.0 - ffb_smooth) * decay;
                    sat = ffb_smooth;
                    if speed <= 0.6 {
                        SLIDE_EMA_BITS.store(0, Ordering::Relaxed);
                    }
                }

                // Mechanical drivetrain feedback: gear grind clunk, starter cranking & pre-stall engine lugging.
                let mech_low = if gearbox::is_grinding() {
                    0.42
                } else if gearbox::is_cranking() {
                    0.18
                } else if gearbox::is_lugging() {
                    0.24
                } else {
                    0.0
                };

                (
                    (sat + wall).clamp(-1.0, 1.0),
                    susp_bump_low.max(offroad_low).max(mech_low).clamp(0.0, 1.0),
                    skid_high.clamp(0.0, 1.0),
                )
            } else {
                crash_kick = 0.0;
                ffb_smooth = 0.0;
                prev_susp = [0.0; 2];
                (wall.clamp(-1.0, 1.0), 0.0, 0.0)
            };

            let gain = cfg.ffb_gain;
            let pre_clip = if cfg.ffb_soft_clip && target_cf.abs() > 0.80 {
                let excess = ((target_cf.abs() - 0.80) / 0.20).tanh() * 0.20;
                target_cf.signum() * (0.80 + excess)
            } else {
                target_cf
            };
            let shaped_cf = if cfg.min_force > 0.0 && pre_clip.abs() > 0.002 {
                let mf = cfg.min_force.clamp(0.0, 0.25);
                let ramp = (pre_clip.abs() / 0.16).clamp(0.0, 1.0).powf(1.5);
                pre_clip.signum() * (mf * ramp + pre_clip.abs() * (1.0 - mf))
            } else {
                pre_clip
            };
            menu::LIVE_FFB_BITS.store((shaped_cf * gain).clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);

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
            let cur_damper = (cfg.damper * speed_damper * gain * DI_FFNOMINALMAX as f32) as i32;
            let polarity = if cfg.ffb_invert { -1 } else { 1 };
            let cf_i = polarity * (shaped_cf.clamp(-1.0, 1.0) * gain * DI_FFNOMINALMAX as f32) as i32;
            let low_u = (extra_low * gain * DI_FFNOMINALMAX as f32).max(0.0) as u32;
            let high_u = (extra_high * gain * 0.85 * DI_FFNOMINALMAX as f32).max(0.0) as u32;
            if telem.valid {
                static FFB_LOG_TICK: AtomicU32 = AtomicU32::new(0);
                if FFB_LOG_TICK.fetch_add(1, Ordering::Relaxed) % 250 == 0 {
                    log_msg(&format!(
                        "ffb tick: speed={speed:.1} v_fwd={:.1} steer={raw_steer:.2} cf={cf_i} low={low_u} high={high_u}",
                        telem.v_fwd
                    ));
                }
            }
            ffb.update(&devs[0].dev, cf_i, low_u, high_u, cur_damper);
        }
    }
        
        if new_frame {
            let front_count = if telem.num_wheels >= 2 { 2 } else { 1 };
            prev_susp[0] = telem.susp_comp[0];
            prev_susp[1] = if front_count == 2 { telem.susp_comp[1] } else { telem.susp_comp[0] };
            prev_frame_id = telem.frame_id;
        } else if !telem.valid {
            prev_susp = [0.0; 2];
            prev_frame_id = 0;
        }

        // Export telemetry to SimHub regardless of FFB / pause state so FLAG_PAUSED & zeroed values always send.
        let mut flags = 0u16;
        if telem.valid { flags |= simhub::FLAG_VALID; }
        if paused { flags |= simhub::FLAG_PAUSED; }
        if gearbox::is_stalled() { flags |= simhub::FLAG_STALLED; }
        if telem.offroad.iter().any(|&x| x) { flags |= simhub::FLAG_OFFROAD; }
        if telem.water.iter().any(|&x| x) { flags |= simhub::FLAG_WATER; }
        if menu::CRUISE_ACTIVE.load(Ordering::Relaxed) { flags |= simhub::FLAG_CRUISE; }

        let active = telem.valid && !paused;
        let pkt = simhub::TelemetryPacket {
            magic: *b"WFFB",
            version: simhub::PACKET_VERSION,
            flags,
            speed_ms: if active { speed } else { 0.0 },
            v_fwd: if active { telem.v_fwd } else { 0.0 },
            v_lat: if active { telem.v_lat } else { 0.0 },
            yaw_rate: if active { telem.yaw_rate } else { 0.0 },
            g_lon: if active { f32::from_bits(menu::LIVE_G_LON_BITS.load(Ordering::Relaxed)) } else { 0.0 },
            g_lat: if active { f32::from_bits(menu::LIVE_G_LAT_BITS.load(Ordering::Relaxed)) } else { 0.0 },
            steer: if active { raw_steer } else { 0.0 },
            gas: if active { gas } else { 0.0 },
            brake: if active { brake } else { 0.0 },
            clutch: if active { clutch } else { 0.0 },
            rpm: if active { f32::from_bits(gearbox::SHOWN_RPM.load(Ordering::Relaxed)).max(0.0) } else { 0.0 },
            max_rpm: f32::from_bits(gearbox::SHOWN_TOP_RPM.load(Ordering::Relaxed)).max(6500.0),
            gear: if active { gearbox::SHOWN_GEAR.load(Ordering::Relaxed) } else { -1 },
            susp_comp: if active { telem.susp_comp } else { [0.0; 4] },
            slip_lat: if active { telem.slip_lat } else { [0.0; 4] },
            skid: if active { telem.skid } else { [0.0; 4] },
            grounded: if active { telem.grounded.map(|g| g as u8) } else { [0; 4] },
            model_hash: if active { telem.model_hash } else { 0 },
        };
        if cfg.simhub_enabled {
            simhub.set_port(cfg.simhub_port);
            simhub.maybe_send(&pkt);
        }

        std::thread::sleep(Duration::from_millis(4));
    }
    if gas_held { send_key(0x11, false); }
    if brake_held { send_key(0x1F, false); }
    if hb_held { send_key(0x39, false); }
    if horn_held { send_key(0x12, false); }
    if lights_release_at.take().is_some() { send_key(0x23, false); }
    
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
        init_log_path(&dir);
        install_panic_hook();
        log_always(&format!(
            "=== WheelFFB attached (log path: {}) ===",
            LOG_PATH
                .get()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "temp".to_string())
        ));
        let cfg = config::load_from_dir(dir);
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
    } else if reason == DLL_PROCESS_DETACH {
        STOP_REQUESTED.store(true, Ordering::Release);
    }
    BOOL(1)
}
