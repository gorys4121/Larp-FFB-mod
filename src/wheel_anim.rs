//! Cabin steering wheel animation hook for GTA VI (`1.0.2.1`).
//! Hooks the verified `steeringwheel` mailbox call site (`base + 0x03D0_0CA0` -> `0x0528_A820`)
//! so the in-game cockpit rim rotates 1:1 with the player's real wheel angle.
//! Call site and bone research credited to `kipavy/gta6-wheel` (GPL-3.0-or-later,
//! `docs/research/research-wheel-anim.md`).

use std::ffi::c_void;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;

const CONTEXT_RVA: usize = 0x03D0_0C6B;
const CALL_RVA: usize = 0x03D0_0CA0;
const TARGET_RVA: usize = 0x0528_A820;

const MAILBOX_CONTEXT: [u8; 0x3A] = [
    0xC5, 0xFA, 0x10, 0x9E, 0x6C, 0x04, 0x00, 0x00, // vmovss xmm3, [rsi+0x46c]
    0xC5, 0xF8, 0x2E, 0x1D, 0xD5, 0x62, 0x2C, 0x02, // vucomiss xmm3, [FLT_MAX]
    0x75, 0x02, // jnz
    0x7B, 0x30, // jnp (empty: skip)
    0x48, 0x89, 0xF9, // mov rcx, rdi
    0xBA, 0x80, 0x00, 0x00, 0x00, // mov edx, 0x80 (bone "steeringwheel")
    0x41, 0xB8, 0x04, 0x00, 0x00, 0x00, // mov r8d, 4 (axis)
    0xC6, 0x44, 0x24, 0x30, 0x00, // mov byte [rsp+0x30], 0
    0x48, 0xC7, 0x44, 0x24, 0x28, 0x00, 0x00, 0x00, 0x00, // mov qword [rsp+0x28], 0
    0xC6, 0x44, 0x24, 0x20, 0x01, // mov byte [rsp+0x20], 1
    0xE8, 0x7B, 0x9B, 0x58, 0x01, // call 0x14528a820
];

const FRESH_MS: u64 = 120;
const ANGLE_MAX_RAD: f32 = 6.0 * std::f32::consts::PI;

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
static HOOKED: AtomicBool = AtomicBool::new(false);
static PLAYER_VEH: AtomicUsize = AtomicUsize::new(0);
static ANGLE_RAD_BITS: AtomicU32 = AtomicU32::new(0);
static ANGLE_AT_MS: AtomicU64 = AtomicU64::new(0);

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

/// Update active vehicle (`0` disables override) and real wheel angle in degrees (right positive).
pub fn set_state(veh: usize, wheel_deg: f32) {
    if veh == 0 || !wheel_deg.is_finite() {
        ANGLE_AT_MS.store(0, Relaxed);
        PLAYER_VEH.store(0, Relaxed);
        return;
    }
    let rad = wheel_deg.to_radians().clamp(-ANGLE_MAX_RAD, ANGLE_MAX_RAD);
    ANGLE_RAD_BITS.store(rad.to_bits(), Relaxed);
    ANGLE_AT_MS.store(now_ms().max(1), Relaxed);
    PLAYER_VEH.store(veh, Relaxed);
}

unsafe extern "C" fn on_mailbox_call(regs: *mut Regs) {
    let pv = PLAYER_VEH.load(Relaxed);
    if pv == 0 {
        return;
    }
    let r = unsafe { &*regs };
    if r.rcx as usize != pv {
        return;
    }
    let at = ANGLE_AT_MS.load(Relaxed);
    if at == 0 || now_ms().saturating_sub(at) >= FRESH_MS {
        return;
    }
    let rad = f32::from_bits(ANGLE_RAD_BITS.load(Relaxed));
    if !rad.is_finite() {
        return;
    }
    // At the mailbox site (`0x03D0_0CA0`), game angle is right-positive radians.
    // `xmm3` is saved at [rsp + 0x50] where regs = rsp + 0x88 -> offset -0x38.
    unsafe {
        *((regs as *mut u8).sub(0x38) as *mut f32) = rad;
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

fn build_thunk(handler: usize, target: usize) -> Vec<u8> {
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
    c.extend([0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]); // jmp [rip+0] -> original SetComponentRotation
    c.extend((target as u64).to_le_bytes());
    c
}

pub fn install(base: usize, size: usize) {
    if HOOKED.load(Relaxed) || CONTEXT_RVA + MAILBOX_CONTEXT.len() > size || TARGET_RVA >= size {
        return;
    }
    let found = unsafe { std::slice::from_raw_parts((base + CONTEXT_RVA) as *const u8, MAILBOX_CONTEXT.len()) };
    if found != MAILBOX_CONTEXT {
        crate::log_msg("wheel_anim: signature mismatch at 0x03D0_0C6B, cabin wheel hook disabled");
        return;
    }
    let call_at = base + CALL_RVA;
    let target = base + TARGET_RVA;
    let Some(page) = near_alloc(call_at) else { return };
    let thunk = build_thunk(on_mailbox_call as *const () as usize, target);
    if thunk.len() > 4096 {
        return;
    }
    let rel = (page as isize) - ((call_at + 5) as isize);
    let Ok(rel32) = i32::try_from(rel) else { return };

    unsafe {
        std::ptr::copy_nonoverlapping(thunk.as_ptr(), page, thunk.len());
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtect(page.cast(), 4096, PAGE_EXECUTE_READ, &mut old);

        let mut patch = [0u8; 5];
        patch[0] = 0xE8;
        patch[1..5].copy_from_slice(&rel32.to_le_bytes());
        if VirtualProtect(call_at as *const c_void, patch.len(), PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), call_at as *mut u8, patch.len());
            let _ = VirtualProtect(call_at as *const c_void, patch.len(), old, &mut old);
            let _ = FlushInstructionCache(GetCurrentProcess(), Some(call_at as *const c_void), patch.len());
            HOOKED.store(true, Relaxed);
            crate::log_msg(&format!("wheel_anim: hooked cabin wheel mailbox at {call_at:#x}"));
        }
    }
}
