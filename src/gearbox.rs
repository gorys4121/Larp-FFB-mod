//! Gearbox & Realistic Clutch hook for GTA VI (`1.0.2.1`, RVA `0x0519_9c60`).
//! Derived from `jackonick/Manual-6` (GPL-3.0-or-later).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use crate::config::{TransmissionMode, get_config};

const UPDATE_RVA: usize = 0x0519_9c60;
const UPDATE_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];

const DRIVE_STATE: u64 = 0x50;
const CLUTCH_MUL: u64 = 0x58;
const RATIOS: u64 = 0x28;
const ENGAGED: u64 = 0xC4;
const WANTED: u64 = 0xCC;
const GEARS: u64 = 0xD4;
const HIGHEST: u64 = 0xD8;
const LOWEST: u64 = 0xDC;
const REVERSE: u64 = 0xE4;
const FIRST: u64 = 0xE8;
const DRIVE_NONE: i32 = 3;
const DRIVE_CLUTCH: i32 = 4;
const OVER_REV: f32 = 1.15;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Regs {
    r11: u64,
    r10: u64,
    r9: u64,
    r8: u64,
    rdx: u64,
    rcx: u64,
    rax: u64,
    flags: u64,
    ret: u64,
}

unsafe fn saved_xmm_f32(regs: *const Regs, n: usize) -> f32 {
    unsafe { ((regs as *const u8).sub(0x68).add(0x10 * n) as *const f32).read_unaligned() }
}

static HOOKED: AtomicBool = AtomicBool::new(false);
static AFTER_STUB: AtomicUsize = AtomicUsize::new(0);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

static IN_VEHICLE: AtomicBool = AtomicBool::new(false);
static VEH_SPEED: AtomicU32 = AtomicU32::new(0);
static GAS_BITS: AtomicU32 = AtomicU32::new(0);
static CLUTCH_BITS: AtomicU32 = AtomicU32::new(0);
static H_GEAR_HELD: AtomicI32 = AtomicI32::new(-1); // -1 = neutral, 0 = R, 1..6 = 1..6
static PENDING_SHIFT: AtomicI32 = AtomicI32::new(0);
static SHIFT_THIS_TICK: AtomicBool = AtomicBool::new(false);

static PLAYER: AtomicU64 = AtomicU64::new(0);
static PLAYER_SEEN: AtomicU64 = AtomicU64::new(0);
static LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static HELD_GEAR: AtomicI32 = AtomicI32::new(-1);
static STALLED: AtomicBool = AtomicBool::new(false);
static ENGINE_MANUALLY_OFF: AtomicBool = AtomicBool::new(false);
static GRINDING: AtomicBool = AtomicBool::new(false);
static CLUTCH_SEEN: AtomicBool = AtomicBool::new(false);
static PREV_H_GEAR: AtomicI32 = AtomicI32::new(-1);
static BOG_SINCE_MS: AtomicU64 = AtomicU64::new(0);
static CRANK_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static BLIP_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static IGN_CUT_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static STARTER_HELD: AtomicBool = AtomicBool::new(false);

pub fn is_blipping() -> bool {
    BLIP_UNTIL_MS.load(Relaxed) > ms()
}

pub fn is_ign_cutting() -> bool {
    IGN_CUT_UNTIL_MS.load(Relaxed) > ms()
}
static IDLE_RPM_BITS: AtomicU32 = AtomicU32::new(0);
static CREEP_ACTIVE: AtomicBool = AtomicBool::new(false);
static ENGINE_CMD: AtomicI32 = AtomicI32::new(0); // 0=none, 1=off (stall), 2=on (restart)

pub fn should_creep() -> bool {
    CREEP_ACTIVE.load(Relaxed)
}

pub fn is_lugging() -> bool {
    BOG_SINCE_MS.load(Relaxed) != 0 && !STALLED.load(Relaxed)
}

pub fn is_cranking() -> bool {
    CRANK_UNTIL_MS.load(Relaxed) > ms()
}

pub fn set_starter_held(held: bool) {
    STARTER_HELD.store(held, Relaxed);
}

pub fn take_engine_cmd() -> i32 {
    ENGINE_CMD.swap(0, Relaxed)
}

fn set_stalled(stalled: bool) {
    let was = STALLED.swap(stalled, Relaxed);
    if was != stalled {
        ENGINE_CMD.store(if stalled { 1 } else { 2 }, Relaxed);
        crate::log_msg(if stalled {
            "gearbox: ENGINE STALLED -> engine off"
        } else {
            "gearbox: ENGINE RESTARTED -> engine on"
        });
    }
}

pub static SHOWN_GEAR: AtomicI32 = AtomicI32::new(-2); // -2=none, -1=N, 0=R, 1..=1..6
pub static SHOWN_RPM: AtomicU32 = AtomicU32::new(0);
pub static SHOWN_TOP_RPM: AtomicU32 = AtomicU32::new(0);

fn ms() -> u64 {
    START.elapsed().as_millis() as u64
}

pub fn set_inputs(in_veh: bool, speed_ms: f32, gas: f32, clutch: f32, h_gear: i32) {
    let was_in_veh = IN_VEHICLE.swap(in_veh, Relaxed);
    VEH_SPEED.store(speed_ms.to_bits(), Relaxed);
    GAS_BITS.store(gas.to_bits(), Relaxed);
    CLUTCH_BITS.store(clutch.to_bits(), Relaxed);
    H_GEAR_HELD.store(h_gear, Relaxed);
    if !in_veh {
        HELD_GEAR.store(-1, Relaxed);
        STALLED.store(false, Relaxed);
        ENGINE_MANUALLY_OFF.store(false, Relaxed);
        CRANK_UNTIL_MS.store(0, Relaxed);
        ENGINE_CMD.store(0, Relaxed);
        GRINDING.store(false, Relaxed);
        BOG_SINCE_MS.store(0, Relaxed);
        CREEP_ACTIVE.store(false, Relaxed);
        if was_in_veh {
            PLAYER.store(0, Relaxed);
            if let Ok(mut f) = FINDER.lock() {
                f.player = 0;
                f.candidates.clear();
            }
        }
    }
}

pub fn request_shift(delta: i32) {
    if delta != 0 {
        PENDING_SHIFT.fetch_add(delta, Relaxed);
    }
}

pub fn is_hooked() -> bool {
    HOOKED.load(Relaxed)
}

pub fn is_stalled() -> bool {
    STALLED.load(Relaxed)
}

pub fn is_manually_off() -> bool {
    ENGINE_MANUALLY_OFF.load(Relaxed)
}

pub fn is_engine_off() -> bool {
    STALLED.load(Relaxed) || ENGINE_MANUALLY_OFF.load(Relaxed)
}

pub fn toggle_manual_engine() {
    if STALLED.load(Relaxed) || ENGINE_MANUALLY_OFF.load(Relaxed) {
        let cfg = get_config();
        let clutch = f32::from_bits(CLUTCH_BITS.load(Relaxed));
        let h_neutral = cfg.transmission == TransmissionMode::HShifter
            && (H_GEAR_HELD.load(Relaxed) < 0 || GRINDING.load(Relaxed));
        let has_clutch = cfg.bind_clutch.is_some()
            || cfg.bind_clutch_btn.is_some()
            || CLUTCH_SEEN.load(Relaxed);
        if cfg.transmission == TransmissionMode::Automatic
            || !cfg.realistic_clutch
            || !has_clutch
            || clutch >= 0.45
            || h_neutral
        {
            ENGINE_MANUALLY_OFF.store(false, Relaxed);
            CRANK_UNTIL_MS.store(0, Relaxed);
            set_stalled(false);
        }
        return;
    }

    let now_off = !ENGINE_MANUALLY_OFF.load(Relaxed);
    ENGINE_MANUALLY_OFF.store(now_off, Relaxed);
    if now_off {
        CREEP_ACTIVE.store(false, Relaxed);
        BOG_SINCE_MS.store(0, Relaxed);
        SHOWN_RPM.store(0.0f32.to_bits(), Relaxed);
        ENGINE_CMD.store(1, Relaxed);
        crate::log_msg("gearbox: MANUAL ENGINE OFF");
    } else {
        ENGINE_CMD.store(2, Relaxed);
        crate::log_msg("gearbox: MANUAL ENGINE ON");
    }
}

pub fn is_grinding() -> bool {
    GRINDING.load(Relaxed)
} // clutch too low for H-shifter gear change

pub fn is_sim_paused() -> bool {
    let last = LAST_TICK_MS.load(Relaxed);
    if !HOOKED.load(Relaxed) || last == 0 {
        return false;
    }
    ms().saturating_sub(last) > 250
} // 4 frames at 60fps

struct Finder {
    candidates: Vec<(u64, u32, u64)>,
    player: u64,
}

static FINDER: Mutex<Finder> = Mutex::new(Finder {
    candidates: Vec::new(),
    player: 0,
});

impl Finder {
    fn see(&mut self, gearbox: u64, throttle: f32, rt: f32, cut: bool, driver_active: bool, now: u64) -> bool {
        const NEEDED: u32 = 16;
        self.candidates.retain(|c| now.saturating_sub(c.2) < 2000);
        if !self.candidates.iter().any(|c| c.0 == self.player) {
            self.player = 0;
        }
        let gain = if rt > 0.10 {
            if throttle > 0.15 { 3 } else { -1 }
        } else {
            if throttle < 0.05 { 1 } else if throttle > 0.3 { -1 } else { 0 }
        };
        let at = match self.candidates.iter().position(|c| c.0 == gearbox) {
            Some(at) => at,
            None => {
                self.candidates.push((gearbox, 0, now));
                self.candidates.len() - 1
            }
        };
        let gain = if gain < 0 && cut && throttle < 0.05 { 0 } else { gain };
        let cost = if self.player == gearbox { 1 } else { NEEDED };
        let c = &mut self.candidates[at];
        c.2 = now;
        let cap = if rt > 0.10 { NEEDED * 8 } else { NEEDED.saturating_sub(2) };
        c.1 = match gain {
            g if g > 0 => (c.1 + g as u32).min(cap),
            g if g < 0 => c.1.saturating_sub(cost),
            _ => c.1,
        };
        let score = c.1;
        // Once locked onto the player's gearbox, never drop it while still in the vehicle
        // (prevents PWM throttle or coasting from switching to nearby NPC gearboxes).
        if self.player == gearbox {
            return true;
        }
        if self.player == 0 && gain > 0 && score >= NEEDED && (rt > 0.08 || driver_active) {
            let best = self.candidates.iter().map(|c| c.1).max().unwrap_or(0);
            if score >= best {
                self.player = gearbox;
            }
        }
        self.player == gearbox
    }
}

#[derive(Clone, Copy)]
struct BoxSnapshot {
    engaged: i32,
    wanted: i32,
    gears: i32,
    highest: i32,
    lowest: i32,
    reverse: i32,
    first: i32,
    rpm: f32,
    idle_rpm: f32,
    top_rpm: f32,
}

unsafe fn read_box(gb: u64, idle_rad: f32, top_rad: f32, revs_rad: f32) -> BoxSnapshot {
    unsafe {
        let p = gb as *const u8;
        let to_rpm = 60.0 / (2.0 * std::f32::consts::PI);
        BoxSnapshot {
            engaged: *(p.add(ENGAGED as usize) as *const i32),
            wanted: *(p.add(WANTED as usize) as *const i32),
            gears: *(p.add(GEARS as usize) as *const i32),
            highest: *(p.add(HIGHEST as usize) as *const i32),
            lowest: *(p.add(LOWEST as usize) as *const i32),
            reverse: *(p.add(REVERSE as usize) as *const i32),
            first: *(p.add(FIRST as usize) as *const i32),
            rpm: revs_rad * to_rpm,
            idle_rpm: idle_rad * to_rpm,
            top_rpm: top_rad * to_rpm,
        }
    }
}

unsafe fn ratio_of(gb: u64, gear: i32) -> f32 {
    unsafe {
        let base = *((gb as *const u8).add(RATIOS as usize) as *const *const f32);
        if !pointer_ok(base as u64) || gear < 0 {
            return 1.0;
        }
        *((base as *const u8).add((gear as usize) * 4) as *const f32)
    }
}

struct ActiveRun {
    gb: u64,
    saved_limits: Option<(i32, i32)>,
    saved_drive: Option<i32>,
    ret: u64,
}

static ACTIVE: Mutex<Option<ActiveRun>> = Mutex::new(None);
static SAVED_DRIVE: Mutex<Option<(u64, i32)>> = Mutex::new(None);

fn pointer_ok(p: u64) -> bool {
    p >= 0x1_0000 && p < 0x7FFF_FFFF_FFFF && (p & 3) == 0
}

unsafe extern "C" fn on_entry(regs: *mut Regs) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    LAST_TICK_MS.store(ms(), Relaxed);
    let r = unsafe { &mut *regs };
    let gb = r.rcx;
    if !pointer_ok(gb) {
        return;
    }

    // Restore drive state we overrode on the previous frame so title logic sees its own state.
    if let Ok(mut sd) = SAVED_DRIVE.lock() {
        if let Some((saved_gb, state)) = *sd {
            if saved_gb == gb {
                unsafe { *((gb as *const u8).add(DRIVE_STATE as usize) as *mut i32) = state };
                *sd = None;
            }
        }
    }

    if !IN_VEHICLE.load(Relaxed) {
        return;
    }
    static LOGGED_ENTRY: AtomicBool = AtomicBool::new(false);
    if !LOGGED_ENTRY.swap(true, Relaxed) {
        crate::log_msg(&format!("gearbox::on_entry first in-vehicle hit gb={gb:#x}"));
    }

    let mut throttle = unsafe { saved_xmm_f32(regs, 1) };
    let mut idle_rad = unsafe { saved_xmm_f32(regs, 2) };
    let top_rad = unsafe { saved_xmm_f32(regs, 3) };
    let mut stack_revs = unsafe { *((regs as *const u8).add(size_of::<Regs>() + 0x20) as *const f32) };

    if STALLED.load(Relaxed) {
        throttle = 0.0;
        idle_rad = 0.0;
        stack_revs = 0.0;
        unsafe {
            *((regs as *mut u8).sub(0x68).add(0x10 * 1) as *mut f32) = 0.0;
            *((regs as *mut u8).sub(0x68).add(0x10 * 2) as *mut f32) = 0.0;
            *((regs as *mut u8).add(size_of::<Regs>() + 0x20) as *mut f32) = 0.0;
        }
        SHOWN_RPM.store(0.0f32.to_bits(), Relaxed);
    }

    let b = unsafe { read_box(gb, idle_rad, top_rad, stack_revs) };
    if b.gears < 2 || b.gears > 16 || b.first < 0 || b.first >= b.gears {
        return;
    }
    let cfg = get_config();
    let raw_gas = f32::from_bits(GAS_BITS.load(Relaxed));
    let gas = if cfg.pedals_as_keys {
        if raw_gas > 0.10 { 1.0 } else { 0.0 }
    } else {
        raw_gas
    };
    let cut = b.engaged != b.wanted || b.rpm >= b.top_rpm * 0.95;
    let now = ms();
    let clutch_raw = f32::from_bits(CLUTCH_BITS.load(Relaxed));
    let h_raw = H_GEAR_HELD.load(Relaxed);
    let driver_active = clutch_raw > 0.15 || h_raw >= 0 || PENDING_SHIFT.load(Relaxed) != 0;

    let is_player = FINDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .see(gb, throttle, gas, cut, driver_active, now);
    if !is_player {
        return;
    }

    // 2-Step Launch Control or Sequential Ignition-Cut Upshift
    let speed = f32::from_bits(VEH_SPEED.load(Relaxed));
    let in_neutral_or_clutch = clutch_raw >= 0.60
        || (cfg.transmission == TransmissionMode::HShifter && h_raw < 0);
    let launch_cut = !STALLED.load(Relaxed)
        && cfg.transmission != TransmissionMode::Automatic
        && cfg.launch_rpm >= 2500.0
        && speed < 2.5
        && in_neutral_or_clutch
        && raw_gas > 0.65
        && b.rpm >= cfg.launch_rpm;
    if launch_cut || is_ign_cutting() {
        throttle = 0.0;
        unsafe { *((regs as *mut u8).sub(0x68).add(0x10 * 1) as *mut f32) = 0.0 };
    }

    if PLAYER.swap(gb, Relaxed) != gb {
        crate::log_msg(&format!(
            "gearbox: player found gb={gb:#x} gears={} first={} rev={} engaged={} lo={} hi={}",
            b.gears, b.first, b.reverse, b.engaged, b.lowest, b.highest
        ));
    }
    PLAYER_SEEN.store(now, Relaxed);
    SHOWN_RPM.store(b.rpm.to_bits(), Relaxed);
    IDLE_RPM_BITS.store(b.idle_rpm.to_bits(), Relaxed);
    SHOWN_TOP_RPM.store(b.top_rpm.to_bits(), Relaxed);

    if cfg.transmission == TransmissionMode::Automatic {
        let first_fwd = b.first.max(1);
        let rev_idx = b.reverse.max(0);
        let auto_shown = if b.engaged == rev_idx {
            0
        } else if b.engaged < first_fwd {
            -1
        } else {
            (b.engaged - first_fwd + 1).max(1)
        };
        SHOWN_GEAR.store(auto_shown, Relaxed);
        HELD_GEAR.store(-1, Relaxed);
        set_stalled(false);
        GRINDING.store(false, Relaxed);
        CREEP_ACTIVE.store(false, Relaxed);
        return;
    }

    let first_fwd = b.first.max(1);
    let rev_idx = b.reverse.max(0);
    let top_gear = (b.gears - 1).max(first_fwd);
    let mut held = HELD_GEAR.load(Relaxed);
    if held < 0 {
        held = b.engaged.clamp(rev_idx, top_gear);
    }

    let clutch = f32::from_bits(CLUTCH_BITS.load(Relaxed));
    if clutch > 0.15 {
        CLUTCH_SEEN.store(true, Relaxed);
    }
    let has_clutch = cfg.bind_clutch.is_some() || cfg.bind_clutch_btn.is_some() || CLUTCH_SEEN.load(Relaxed);
    let h_gear = H_GEAR_HELD.load(Relaxed);
    let prev_h = PREV_H_GEAR.swap(h_gear, Relaxed);

    if cfg.transmission == TransmissionMode::HShifter {
        if h_gear < 0 {
            GRINDING.store(false, Relaxed);
            SHOWN_GEAR.store(-1, Relaxed); // Neutral
        } else {
            let target = if h_gear == 0 {
                rev_idx
            } else {
                (first_fwd + h_gear - 1).clamp(first_fwd, top_gear)
            };
            let grind_thresh = 0.25 + cfg.clutch_realism.clamp(0.0, 1.0) * 0.30;
            if cfg.realistic_clutch && cfg.clutch_realism >= 0.05 && has_clutch && prev_h != h_gear && clutch < grind_thresh {
                GRINDING.store(true, Relaxed);
            } else if !cfg.realistic_clutch || cfg.clutch_realism < 0.05 || !has_clutch || clutch >= grind_thresh || !GRINDING.load(Relaxed) {
                GRINDING.store(false, Relaxed);
                if cfg.auto_blip && target < held && target >= first_fwd && held >= first_fwd {
                    BLIP_UNTIL_MS.store(now + 130, Relaxed);
                } else if cfg.ign_cut_shift && target > held && target >= first_fwd && held >= first_fwd {
                    IGN_CUT_UNTIL_MS.store(now + 75, Relaxed);
                }
                held = target;
            }
            let shown = if GRINDING.load(Relaxed) {
                -1
            } else if held == rev_idx {
                0
            } else {
                (held - first_fwd + 1).max(1)
            };
            SHOWN_GEAR.store(shown, Relaxed);
        }
    } else {
        // Sequential mode
        GRINDING.store(false, Relaxed);
        let shift = PENDING_SHIFT.swap(0, Relaxed);
        SHIFT_THIS_TICK.store(shift != 0, Relaxed);
        if shift != 0 {
            let next = if shift > 0 {
                if held < first_fwd { first_fwd } else { (held + shift).min(top_gear) }
            } else if held > first_fwd {
                (held + shift).max(first_fwd)
            } else if speed < 2.0 {
                rev_idx
            } else {
                held
            };
            if next != held {
                // Over-rev protection on downshift.
                let allow = if shift < 0 && next >= first_fwd && held >= first_fwd {
                    let r_now = unsafe { ratio_of(gb, held) };
                    let r_next = unsafe { ratio_of(gb, next) };
                    if r_now.abs() > 0.01 && (b.rpm * (r_next / r_now).abs()) > b.top_rpm * OVER_REV {
                        false
                    } else {
                        true
                    }
                } else {
                    true
                };
                if allow {
                    if cfg.auto_blip && shift < 0 && next >= first_fwd && held >= first_fwd {
                        BLIP_UNTIL_MS.store(now + 130, Relaxed);
                    } else if cfg.ign_cut_shift && shift > 0 && next >= first_fwd && held >= first_fwd {
                        IGN_CUT_UNTIL_MS.store(now + 75, Relaxed);
                    }
                    held = next;
                }
            }
        }
        let shown = if held == rev_idx { 0 } else { (held - first_fwd + 1).max(1) };
        SHOWN_GEAR.store(shown, Relaxed);
    }
    HELD_GEAR.store(held, Relaxed);

    // Hold [LOWEST, HIGHEST] at `held` for the duration of this update.
    let saved_limits = Some((b.lowest, b.highest));
    unsafe {
        let p = gb as *mut u8;
        *(p.add(LOWEST as usize) as *mut i32) = held;
        *(p.add(HIGHEST as usize) as *mut i32) = held;
    }

    let real_ret = r.ret;
    {
        let mut act = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        *act = Some(ActiveRun {
            gb,
            saved_limits,
            saved_drive: None,
            ret: real_ret,
        });
    }
    r.ret = AFTER_STUB.load(Relaxed) as u64;
    }));
}

unsafe extern "C" fn on_after(_rax: u64, ret_slot: *mut u64) {
    let Some(act) = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner).take() else {
        return;
    };
    unsafe { *ret_slot = act.ret };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    let gb = act.gb;
    let p = gb as *mut u8;

    if let Some((lo, hi)) = act.saved_limits {
        unsafe {
            *(p.add(LOWEST as usize) as *mut i32) = lo;
            *(p.add(HIGHEST as usize) as *mut i32) = hi;
        }
    }

    let cfg = get_config();
    if cfg.transmission == TransmissionMode::Automatic {
        if STALLED.load(Relaxed) {
            set_stalled(false);
        }
        return;
    }

    let clutch = f32::from_bits(CLUTCH_BITS.load(Relaxed));
    let gas = f32::from_bits(GAS_BITS.load(Relaxed));
    let speed = f32::from_bits(VEH_SPEED.load(Relaxed));
    let h_neutral = cfg.transmission == TransmissionMode::HShifter
        && (H_GEAR_HELD.load(Relaxed) < 0 || GRINDING.load(Relaxed));

    // Configurable Assetto-style stalling + clutch bite creep.
    let rpm = f32::from_bits(SHOWN_RPM.load(Relaxed));
    let idle_rpm = f32::from_bits(IDLE_RPM_BITS.load(Relaxed)).max(650.0);
    let held = HELD_GEAR.load(Relaxed);
    let first_fwd = unsafe { *(p.add(FIRST as usize) as *const i32) }.max(1);
    let now = ms();
    let realism = cfg.clutch_realism.clamp(0.0, 1.0);

    let bite_hi = cfg.clutch_bite.clamp(0.40, 0.92);
    let bite_lo = (bite_hi - 0.30).max(0.05);
    let can_creep = cfg.realistic_clutch
        && !STALLED.load(Relaxed)
        && !h_neutral
        && held <= first_fwd + 1
        && speed < 2.2
        && clutch > bite_lo
        && clutch < bite_hi;
    CREEP_ACTIVE.store(can_creep, Relaxed);

    let has_clutch = cfg.bind_clutch.is_some()
        || cfg.bind_clutch_btn.is_some()
        || CLUTCH_SEEN.load(Relaxed);

    if cfg.realistic_clutch && has_clutch && realism >= 0.05 && !h_neutral && clutch < 0.28 {
        let req_gas = 0.05 + realism * 0.13;
        let high_gear_bog = held >= first_fwd + 1 && speed < 2.5 && rpm < idle_rpm * (1.15 + realism * 0.35);
        let idle_dump_bog = speed < 1.5 && gas < req_gas && rpm < idle_rpm * (0.85 + realism * 0.25);
        if high_gear_bog || idle_dump_bog {
            let since = BOG_SINCE_MS.load(Relaxed);
            let delay_1st = (550.0 - realism * 390.0) as u64;
            let delay_hi = (380.0 - realism * 260.0) as u64;
            if since == 0 {
                BOG_SINCE_MS.store(now, Relaxed);
            } else if now.saturating_sub(since) >= if high_gear_bog { delay_hi } else { delay_1st } {
                set_stalled(true);
                CRANK_UNTIL_MS.store(0, Relaxed);
                CREEP_ACTIVE.store(false, Relaxed);
                SHOWN_RPM.store(0.0f32.to_bits(), Relaxed);
            }
        } else {
            BOG_SINCE_MS.store(0, Relaxed);
            if gas > 0.20 && speed > 3.0 {
                set_stalled(false);
            }
        }
    } else {
        BOG_SINCE_MS.store(0, Relaxed);
        let can_crank = if cfg.bind_starter.is_some() {
            STARTER_HELD.load(Relaxed) && (clutch >= 0.45 || h_neutral)
        } else {
            clutch >= 0.45 || h_neutral
        };
        if realism < 0.05 || !cfg.realistic_clutch {
            CRANK_UNTIL_MS.store(0, Relaxed);
            set_stalled(false);
        } else if STALLED.load(Relaxed) && can_crank {
            let crank_end = CRANK_UNTIL_MS.load(Relaxed);
            if crank_end == 0 {
                CRANK_UNTIL_MS.store(now + 320, Relaxed);
            } else if now >= crank_end {
                CRANK_UNTIL_MS.store(0, Relaxed);
                set_stalled(false);
            }
        } else if !can_crank {
            CRANK_UNTIL_MS.store(0, Relaxed);
        }
    }
    if STALLED.load(Relaxed) {
        if !has_clutch && SHIFT_THIS_TICK.swap(false, Relaxed) {
            set_stalled(false);
        } else {
            SHOWN_RPM.store(0.0f32.to_bits(), Relaxed);
        }
    } else {
        SHIFT_THIS_TICK.store(false, Relaxed);
    }

    let orig_drive = unsafe { *(p.add(DRIVE_STATE as usize) as *const i32) };
    let mut new_drive = None;
    let mut new_clutch_mul = None;

    if STALLED.load(Relaxed) || ENGINE_MANUALLY_OFF.load(Relaxed) {
        new_drive = Some(DRIVE_NONE);
        new_clutch_mul = Some(0.0);
    } else if h_neutral || (cfg.realistic_clutch && clutch >= bite_hi) {
        // Full disengagement: use native clutch drive state with 0.0 transfer so no torque leaks to wheels.
        new_drive = Some(DRIVE_CLUTCH);
        new_clutch_mul = Some(0.0);
    } else if cfg.realistic_clutch && clutch > bite_lo {
        // Progressive bite-point engagement across the 30% window [bite_lo .. bite_hi].
        let engage = ((bite_hi - clutch) / (bite_hi - bite_lo).max(0.08))
            .clamp(0.0, 1.0)
            .powf(1.25);
        new_drive = Some(DRIVE_CLUTCH);
        new_clutch_mul = Some(engage);
    }

    if let Some(d) = new_drive {
        if let Ok(mut sd) = SAVED_DRIVE.lock() {
            *sd = Some((gb, orig_drive));
        }
        unsafe {
            *(p.add(DRIVE_STATE as usize) as *mut i32) = d;
            if let Some(m) = new_clutch_mul {
                *(p.add(CLUTCH_MUL as usize) as *mut f32) = m;
            }
        }
    }
    }));
}

fn near_alloc(base: usize) -> Option<*mut u8> {
    const GRANULE: usize = 0x1_0000;
    let above = base.next_multiple_of(GRANULE);
    for k in 0..(1usize << 14) {
        for hint in [base.checked_sub((k + 1) * GRANULE), Some(above + k * GRANULE)] {
            let Some(hint) = hint else { continue };
            let p = unsafe {
                VirtualAlloc(Some(hint as *const c_void), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
            };
            if !p.is_null() {
                return Some(p.cast());
            }
        }
    }
    None
}

fn build_before_thunk(before: usize, replaced: &[u8], resume: usize) -> Vec<u8> {
    let mut c = vec![0x9C, 0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53];
    c.extend([0x48, 0x81, 0xEC, 0x88, 0, 0, 0]);
    for x in 0..6u8 {
        c.extend([0xF3, 0x0F, 0x7F, 0x44 | (x << 3), 0x24, 0x20 + 0x10 * x]);
    }
    c.extend([0x48, 0x8D, 0x8C, 0x24, 0x88, 0, 0, 0]);
    c.extend([0x48, 0xB8]);
    c.extend((before as u64).to_le_bytes());
    c.extend([0xFF, 0xD0]);
    for x in 0..6u8 {
        c.extend([0xF3, 0x0F, 0x6F, 0x44 | (x << 3), 0x24, 0x20 + 0x10 * x]);
    }
    c.extend([0x48, 0x81, 0xC4, 0x88, 0, 0, 0]);
    c.extend([0x41, 0x5B, 0x41, 0x5A, 0x41, 0x59, 0x41, 0x58, 0x5A, 0x59, 0x58, 0x9D]);
    c.extend(replaced);
    c.extend([0xFF, 0x25, 0, 0, 0, 0]);
    c.extend((resume as u64).to_le_bytes());
    c
}

fn build_after_code(after: usize) -> Vec<u8> {
    let mut c = vec![0x48, 0x83, 0xEC, 0x08, 0x50, 0x48, 0x83, 0xEC, 0x30];
    c.extend([0xF3, 0x0F, 0x7F, 0x44, 0x24, 0x20]);
    c.extend([0x48, 0x89, 0xC1, 0x48, 0x8D, 0x54, 0x24, 0x38]);
    c.extend([0x48, 0xB8]);
    c.extend((after as u64).to_le_bytes());
    c.extend([0xFF, 0xD0]);
    c.extend([0xF3, 0x0F, 0x6F, 0x44, 0x24, 0x20]);
    c.extend([0x48, 0x83, 0xC4, 0x30, 0x58, 0xC3]);
    c
}

pub fn install(base: usize, size: usize) {
    if HOOKED.load(Relaxed) || UPDATE_RVA + UPDATE_PROLOGUE.len() > size {
        return;
    }
    let at = base + UPDATE_RVA;
    let found = unsafe { std::slice::from_raw_parts(at as *const u8, UPDATE_PROLOGUE.len()) };
    if found != UPDATE_PROLOGUE {
        return;
    }
    let Some(page) = near_alloc(at) else { return };
    let after_bytes = build_after_code(on_after as *const () as usize);
    let thunk_bytes = build_before_thunk(on_entry as *const () as usize, &UPDATE_PROLOGUE, at + UPDATE_PROLOGUE.len());
    if after_bytes.len() + thunk_bytes.len() > 4096 {
        return;
    }
    let after_addr = page as usize;
    let thunk_addr = page as usize + after_bytes.len();
    let rel = (thunk_addr as i64) - ((at + 5) as i64);
    let Ok(rel32) = i32::try_from(rel) else { return };

    unsafe {
        std::ptr::copy_nonoverlapping(after_bytes.as_ptr(), page, after_bytes.len());
        std::ptr::copy_nonoverlapping(thunk_bytes.as_ptr(), page.add(after_bytes.len()), thunk_bytes.len());
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtect(page.cast(), 4096, PAGE_EXECUTE_READ, &mut old);
        AFTER_STUB.store(after_addr, Relaxed);

        let mut patch = [0x90u8; UPDATE_PROLOGUE.len()];
        patch[0] = 0xE9;
        patch[1..5].copy_from_slice(&rel32.to_le_bytes());
        if VirtualProtect(at as *const c_void, patch.len(), PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), at as *mut u8, patch.len());
            let _ = VirtualProtect(at as *const c_void, patch.len(), old, &mut old);
            let _ = FlushInstructionCache(GetCurrentProcess(), Some(at as *const c_void), patch.len());
            HOOKED.store(true, Relaxed);
        }
    }
}
