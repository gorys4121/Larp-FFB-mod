//! Direct 1:1 steering hook for GTA VI (`1.0.2.1`, RVA `0x0513_5CA0`).
//! Bypasses pad curve, speed reduction, smoothing, and assist offset on the player's
//! vehicle (`comp 0x32`). Function signature & convention credited to `kipavy/gta6-wheel`
//! (GPL-3.0-or-later, `crates/game-gta6-xbox-1021/src/steering.rs`).

use std::ffi::c_void;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;

const STEER_SET_RVA: usize = 0x0513_5CA0;
const STEER_SET_PROLOGUE: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
const FRESH_MS: u64 = 100;
/// `Regs` ends with `ret` at +0x40 (entry rsp), 5th arg (`mode`) at entry rsp + 0x28.
const MODE_FROM_REGS: usize = 0x40 + 0x28;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static HOOKED: AtomicBool = AtomicBool::new(false);
static PLAYER_COMP: AtomicU64 = AtomicU64::new(0);
static TARGET_BITS: AtomicU32 = AtomicU32::new(0);
static TARGET_AT_MS: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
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

fn now_ms() -> u64 {
    START.elapsed().as_millis() as u64
}

pub fn is_hooked() -> bool {
    HOOKED.load(Relaxed)
}

/// Update active drivetrain component (`0` disables override) and wheel steering (-1..1, right positive).
pub fn set_target(comp: u64, steer_right_pos: f32) {
    if comp == 0 || !steer_right_pos.is_finite() {
        TARGET_AT_MS.store(0, Relaxed);
        PLAYER_COMP.store(0, Relaxed);
        return;
    }
    // Game steering convention at SetSteerAngles is positive-left, so negate wheel right-positive.
    let game_steer = (-steer_right_pos).clamp(-1.0, 1.0);
    TARGET_BITS.store(game_steer.to_bits(), Relaxed);
    TARGET_AT_MS.store(now_ms().max(1), Relaxed);
    PLAYER_COMP.store(comp, Relaxed);
}

unsafe extern "C" fn on_steer_entry(regs: *mut Regs) {
    let pc = PLAYER_COMP.load(Relaxed);
    if pc == 0 {
        return;
    }
    let r = unsafe { &*regs };
    if r.rcx != pc {
        return;
    }
    let mode = unsafe { *((regs as *const u8).add(MODE_FROM_REGS) as *const u32) };
    static SEEN_MODES: AtomicU32 = AtomicU32::new(0);
    if mode < 8 {
        let bit = 1u32 << mode;
        if (SEEN_MODES.fetch_or(bit, Relaxed) & bit) == 0 {
            crate::log_msg(&format!("steering: SetSteerAngles saw mode={mode}"));
        }
    }
    // Override only driven modes 1 & 2; leave mode 0 (caster) and 3 (game direct) untouched.
    if mode != 1 && mode != 2 {
        return;
    }
    let at = TARGET_AT_MS.load(Relaxed);
    if at == 0 || now_ms().saturating_sub(at) >= FRESH_MS {
        return;
    }
    let val = f32::from_bits(TARGET_BITS.load(Relaxed));
    if !val.is_finite() {
        return;
    }
    // xmm1 is saved at [rsp + 0x30] where regs = rsp + 0x88 -> offset -0x58.
    // xmm3 (assist offset) is saved at [rsp + 0x50] -> offset -0x38.
    unsafe {
        *((regs as *mut u8).sub(0x58) as *mut f32) = val;
        *((regs as *mut u8).sub(0x38) as *mut f32) = 0.0;
    }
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

fn build_before_thunk(handler: usize, replaced: &[u8], resume: usize) -> Vec<u8> {
    let mut c = vec![0x9C, 0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53];
    c.extend([0x48, 0x81, 0xEC, 0x88, 0x00, 0x00, 0x00]); // sub rsp, 0x88
    for x in 0..6u8 {
        c.extend([0xF3, 0x0F, 0x7F, 0x44 | (x << 3), 0x24, 0x20 + 0x10 * x]);
    }
    c.extend([0x48, 0x8D, 0x8C, 0x24, 0x88, 0x00, 0x00, 0x00]); // lea rcx, [rsp + 0x88]
    c.extend([0x48, 0xB8]);
    c.extend((handler as u64).to_le_bytes());
    c.extend([0xFF, 0xD0]); // call rax
    for x in 0..6u8 {
        c.extend([0xF3, 0x0F, 0x6F, 0x44 | (x << 3), 0x24, 0x20 + 0x10 * x]);
    }
    c.extend([0x48, 0x81, 0xC4, 0x88, 0x00, 0x00, 0x00]); // add rsp, 0x88
    c.extend([0x41, 0x5B, 0x41, 0x5A, 0x41, 0x59, 0x41, 0x58, 0x5A, 0x59, 0x58, 0x9D]);
    c.extend(replaced);
    c.extend([0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]); // jmp [rip+0] -> resume
    c.extend((resume as u64).to_le_bytes());
    c
}

pub fn install(base: usize, size: usize) {
    if HOOKED.load(Relaxed) || STEER_SET_RVA + STEER_SET_PROLOGUE.len() > size {
        return;
    }
    let at = base + STEER_SET_RVA;
    let found = unsafe { std::slice::from_raw_parts(at as *const u8, STEER_SET_PROLOGUE.len()) };
    if found != STEER_SET_PROLOGUE {
        crate::log_msg("steering: prologue mismatch at 0x0513_5CA0, direct steering disabled");
        return;
    }
    let Some(page) = near_alloc(at) else { return };
    let thunk = build_before_thunk(
        on_steer_entry as *const () as usize,
        &STEER_SET_PROLOGUE,
        at + STEER_SET_PROLOGUE.len(),
    );
    if thunk.len() > 4096 {
        return;
    }
    let rel = (page as isize) - ((at + 5) as isize);
    let Ok(rel32) = i32::try_from(rel) else { return };

    unsafe {
        std::ptr::copy_nonoverlapping(thunk.as_ptr(), page, thunk.len());
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtect(page.cast(), 4096, PAGE_EXECUTE_READ, &mut old);

        let mut patch = [0x90u8; STEER_SET_PROLOGUE.len()];
        patch[0] = 0xE9;
        patch[1..5].copy_from_slice(&rel32.to_le_bytes());
        if VirtualProtect(at as *const c_void, patch.len(), PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), at as *mut u8, patch.len());
            let _ = VirtualProtect(at as *const c_void, patch.len(), old, &mut old);
            let _ = FlushInstructionCache(GetCurrentProcess(), Some(at as *const c_void), patch.len());
            HOOKED.store(true, Relaxed);
            crate::log_msg(&format!("steering: direct 1:1 steering hooked at {at:#x}"));
        }
    }
}
