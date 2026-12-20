//! Wheel-friendly vehicle camera follow mode (`camFollowAutoCenter::Update` + `camFinalize` hooks).
//! Supports Chase Follow, Drift + Look-to-Apex, and First Person dynamic cockpit drivecam.
//! First-person hook RVAs and camera frame offsets adapted from `reqlay/fp-drivecam` (MIT).

use std::ffi::c_void;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_FREE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect, VirtualQuery,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use crate::config::{CameraFollowMode, get_config};

// `camFollowAutoCenter::Update` (`0x00b6_9900` on build 1.0.2.1):
// 56 57 53 48 83 EC 20 48 8B 81 D8 00 00 00  (14 bytes, no RIP-relative ops)
const CAM_AOB: [u8; 28] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x81, 0xD8, 0x00, 0x00, 0x00,
    0x48, 0x89, 0xCE, 0x48, 0x8B, 0x89, 0xE0, 0x00, 0x00, 0x00, 0xC5, 0xFA, 0x10, 0x00,
];
const PROLOGUE_LEN: usize = 14;

// Build 1.0.2.1 First-Person camera finalize call site & view state offsets (from `fp-drivecam`)
const CAM_FINALIZE_CALL_SITE: usize = 0x0420_c5a1;
const CAM_FINALIZE_CALL_TARGET: usize = 0x00fb_cf70;
const CAM_FINALIZE_CALL_BYTES: [u8; 5] = [0xe8, 0xca, 0x09, 0xdb, 0xfc];
const GET_VIEW_STATE_FN: usize = 0x0507_3c20;
const VIEW_STATE_MODE_AT: usize = 0x98;
const FIRST_PERSON_MODE: u32 = 2;

const CAM_RIGHT_AT: usize = 0x20;
const CAM_FWD_AT: usize = 0x30;
const CAM_UP_AT: usize = 0x40;
const CAM_POS_AT: usize = 0x50;
const CAM_ZOOM_X_AT: usize = 0x1b20;

static HOOKED: AtomicBool = AtomicBool::new(false);
static FP_HOOKED: AtomicBool = AtomicBool::new(false);
static CUR_VEH_MODEL: AtomicU64 = AtomicU64::new(0);
static FP_BASE_FOV_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
static FP_SEAT_Y_BITS: AtomicU32 = AtomicU32::new(0);
static FP_SEAT_Z_BITS: AtomicU32 = AtomicU32::new(0);
static FP_SEAT_Y_SMOOTH_BITS: AtomicU32 = AtomicU32::new(0);
static FP_SEAT_Z_SMOOTH_BITS: AtomicU32 = AtomicU32::new(0);
static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static mut ORIG_CAM_UPDATE: usize = 0;

static VEH_VALID: AtomicBool = AtomicBool::new(false);
static FWD_X_BITS: AtomicU32 = AtomicU32::new(0);
static FWD_Y_BITS: AtomicU32 = AtomicU32::new(0);
static VEL_X_BITS: AtomicU32 = AtomicU32::new(0);
static VEL_Y_BITS: AtomicU32 = AtomicU32::new(0);
static SPEED_BITS: AtomicU32 = AtomicU32::new(0);
static STEER_BITS: AtomicU32 = AtomicU32::new(0);

static FP_VFWD_BITS: AtomicU32 = AtomicU32::new(0);
static FP_VLAT_BITS: AtomicU32 = AtomicU32::new(0);
static FP_YAW_BITS: AtomicU32 = AtomicU32::new(0);
static FP_GAS_BITS: AtomicU32 = AtomicU32::new(0);
static FP_BRAKE_BITS: AtomicU32 = AtomicU32::new(0);

static FP_YAW_OFF_BITS: AtomicU32 = AtomicU32::new(0);
static FP_ROLL_OFF_BITS: AtomicU32 = AtomicU32::new(0);
static FP_SURGE_OFF_BITS: AtomicU32 = AtomicU32::new(0);
static FP_SWAY_OFF_BITS: AtomicU32 = AtomicU32::new(0);
static FP_FOV_BITS: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0
static FP_SAVED_MODE: AtomicU32 = AtomicU32::new(1);
static TOGGLE_FP_REQ: AtomicBool = AtomicBool::new(false);
static LAST_CFG_MODE: AtomicU32 = AtomicU32::new(u32::MAX);
static LAST_VEH_FOR_MODE: AtomicBool = AtomicBool::new(false);
static FP_CENTER_LOCK: AtomicBool = AtomicBool::new(false);
static RECENTER_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static GLANCE_DIR: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0); // -1=left, 0=fwd, 1=right, 2=back
static REV_ACTIVE: AtomicBool = AtomicBool::new(false);
static GLANCE_SMOOTH_BITS: AtomicU32 = AtomicU32::new(0);

static STEER_SMOOTH_BITS: AtomicU32 = AtomicU32::new(0);
static HAS_SMOOTH_H: AtomicBool = AtomicBool::new(false);
static SMOOTH_H_BITS: AtomicU32 = AtomicU32::new(0);
static LAST_FRAME_MS: AtomicU64 = AtomicU64::new(0);
static USER_ORBIT_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn now_ms() -> u64 {
    START.elapsed().as_millis() as u64
}

#[inline]
fn ptr_ok(p: usize) -> bool {
    p >= 0x1_0000 && p < 0x7FFF_FFFF_FFFF && (p & 3) == 0
}

#[inline]
fn wrap_angle(mut a: f32) -> f32 {
    while a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    while a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

pub fn set_vehicle_state(
    valid: bool,
    fwd_x: f32,
    fwd_y: f32,
    vel_x: f32,
    vel_y: f32,
    speed: f32,
    steer_norm: f32,
) {
    let was_valid = VEH_VALID.swap(valid, Relaxed);
    if valid && !was_valid {
        request_recenter();
    }
    FWD_X_BITS.store(fwd_x.to_bits(), Relaxed);
    FWD_Y_BITS.store(fwd_y.to_bits(), Relaxed);
    VEL_X_BITS.store(vel_x.to_bits(), Relaxed);
    VEL_Y_BITS.store(vel_y.to_bits(), Relaxed);
    SPEED_BITS.store(speed.to_bits(), Relaxed);
    STEER_BITS.store(steer_norm.to_bits(), Relaxed);
    if !valid {
        STEER_SMOOTH_BITS.store(0, Relaxed);
        HAS_SMOOTH_H.store(false, Relaxed);
        FP_YAW_OFF_BITS.store(0, Relaxed);
        FP_ROLL_OFF_BITS.store(0, Relaxed);
        FP_SURGE_OFF_BITS.store(0, Relaxed);
        FP_SWAY_OFF_BITS.store(0, Relaxed);
        FP_FOV_BITS.store(1.0f32.to_bits(), Relaxed);
        FP_CENTER_LOCK.store(false, Relaxed);
        CUR_VEH_MODEL.store(0, Relaxed);
        FP_BASE_FOV_BITS.store(1.0f32.to_bits(), Relaxed);
        FP_SEAT_Y_BITS.store(0, Relaxed);
        FP_SEAT_Z_BITS.store(0, Relaxed);
        FP_SEAT_Y_SMOOTH_BITS.store(0, Relaxed);
        FP_SEAT_Z_SMOOTH_BITS.store(0, Relaxed);
    }
}

pub fn set_fp_dynamics(v_fwd: f32, v_lat: f32, yaw_rate: f32, gas: f32, brake: f32) {
    FP_VFWD_BITS.store(v_fwd.to_bits(), Relaxed);
    FP_VLAT_BITS.store(v_lat.to_bits(), Relaxed);
    FP_YAW_BITS.store(yaw_rate.to_bits(), Relaxed);
    FP_GAS_BITS.store(gas.to_bits(), Relaxed);
    FP_BRAKE_BITS.store(brake.to_bits(), Relaxed);
}

pub fn set_glance_and_reverse(glance_dir: i32, reverse_cam: bool) {
    GLANCE_DIR.store(glance_dir, Relaxed);
    REV_ACTIVE.store(reverse_cam, Relaxed);
}

pub fn is_hooked() -> bool {
    HOOKED.load(Relaxed) || FP_HOOKED.load(Relaxed)
}

pub fn notify_user_orbit() {
    USER_ORBIT_UNTIL_MS.store(now_ms() + 800, Relaxed);
    HAS_SMOOTH_H.store(false, Relaxed);
    FP_CENTER_LOCK.store(false, Relaxed);
}

pub fn request_recenter() {
    RECENTER_UNTIL_MS.store(now_ms() + 600, Relaxed);
    USER_ORBIT_UNTIL_MS.store(0, Relaxed);
    HAS_SMOOTH_H.store(false, Relaxed);
    FP_CENTER_LOCK.store(true, Relaxed);
    FP_YAW_OFF_BITS.store(0, Relaxed);
}

pub fn toggle_fp() {
    TOGGLE_FP_REQ.store(true, Relaxed);
}

pub fn set_vehicle_model(model: u64) {
    let prev = CUR_VEH_MODEL.swap(model, Relaxed);
    if prev != model {
        let p = crate::config::get_veh_cam(model);
        FP_BASE_FOV_BITS.store(p.fov.to_bits(), Relaxed);
        FP_SEAT_Y_BITS.store(p.seat_y.to_bits(), Relaxed);
        FP_SEAT_Z_BITS.store(p.seat_z.to_bits(), Relaxed);
    }
}

pub fn current_vehicle_model() -> u64 {
    CUR_VEH_MODEL.load(Relaxed)
}

pub fn current_base_fov() -> f32 {
    f32::from_bits(FP_BASE_FOV_BITS.load(Relaxed)).clamp(0.60, 1.60)
}

pub fn current_seat_y() -> f32 {
    f32::from_bits(FP_SEAT_Y_BITS.load(Relaxed)).clamp(-0.20, 0.20)
}

pub fn current_seat_z() -> f32 {
    f32::from_bits(FP_SEAT_Z_BITS.load(Relaxed)).clamp(-0.15, 0.15)
}

fn save_current_veh_cam(fov: f32, seat_y: f32, seat_z: f32) {
    let model = CUR_VEH_MODEL.load(Relaxed);
    if model == 0 {
        return;
    }
    let fov = fov.clamp(0.60, 1.60);
    let seat_y = seat_y.clamp(-0.20, 0.20);
    let seat_z = seat_z.clamp(-0.15, 0.15);
    FP_BASE_FOV_BITS.store(fov.to_bits(), Relaxed);
    FP_SEAT_Y_BITS.store(seat_y.to_bits(), Relaxed);
    FP_SEAT_Z_BITS.store(seat_z.to_bits(), Relaxed);
    crate::config::set_veh_cam(model, crate::config::VehCamPreset { fov, seat_y, seat_z });
}

pub fn adjust_current_fov(delta: f32) {
    save_current_veh_cam(current_base_fov() + delta, current_seat_y(), current_seat_z());
}

pub fn adjust_current_seat_y(delta: f32) {
    save_current_veh_cam(current_base_fov(), current_seat_y() + delta, current_seat_z());
}

pub fn adjust_current_seat_z(delta: f32) {
    save_current_veh_cam(current_base_fov(), current_seat_y(), current_seat_z() + delta);
}

pub fn reset_current_fov() {
    let cfg = get_config();
    save_current_veh_cam(1.0, cfg.fp_seat_y, cfg.fp_seat_z);
}

fn read_view_mode() -> Option<(*mut u32, u32)> {
    let base = TITLE_BASE.load(Relaxed);
    if base == 0 || !FP_HOOKED.load(Relaxed) {
        return None;
    }
    unsafe {
        let get_vs: extern "C" fn() -> *mut u8 = std::mem::transmute(base + GET_VIEW_STATE_FN);
        let vs = get_vs();
        if !ptr_ok(vs as usize) {
            return None;
        }
        let mode_p = vs.add(VIEW_STATE_MODE_AT).cast::<u32>();
        Some((mode_p, mode_p.read_unaligned()))
    }
}

fn set_view_mode(want_fp: bool, reason: &str) {
    let Some((mode_p, cur)) = read_view_mode() else { return };
    let target = if want_fp {
        if cur != FIRST_PERSON_MODE {
            FP_SAVED_MODE.store(cur, Relaxed);
        }
        FIRST_PERSON_MODE
    } else {
        let saved = FP_SAVED_MODE.load(Relaxed);
        if saved == FIRST_PERSON_MODE { 1 } else { saved }
    };
    if cur != target {
        unsafe { mode_p.write_unaligned(target) };
        crate::log_msg(&format!("camera: mode {cur} -> {target} ({reason})"));
    }
}

/// Single-owner view-mode state machine; call once per frame on the main game thread.
pub fn tick_view_mode() {
    let valid = VEH_VALID.load(Relaxed);
    let was_valid = LAST_VEH_FOR_MODE.swap(valid, Relaxed);
    let cfg = get_config();
    let cfg_mode = cfg.cam_mode as u32;
    let prev_cfg = LAST_CFG_MODE.swap(cfg_mode, Relaxed);

    if TOGGLE_FP_REQ.swap(false, Relaxed) {
        if let Some((_, cur)) = read_view_mode() {
            let next_fp = cur != FIRST_PERSON_MODE;
            set_view_mode(next_fp, if valid { "num5 in-car" } else { "num5 on-foot" });
            let next_mode = if next_fp { CameraFollowMode::FirstPerson } else { CameraFollowMode::Off };
            LAST_CFG_MODE.store(next_mode as u32, Relaxed);
            crate::config::update_config(|c| c.cam_mode = next_mode);
        }
        return;
    }

    if valid && !was_valid {
        if cfg.cam_mode == CameraFollowMode::FirstPerson {
            set_view_mode(true, "vehicle entry");
        } else if read_view_mode().is_some_and(|(_, cur)| cur == FIRST_PERSON_MODE) {
            LAST_CFG_MODE.store(CameraFollowMode::FirstPerson as u32, Relaxed);
            crate::config::update_config(|c| c.cam_mode = CameraFollowMode::FirstPerson);
        }
        return;
    }

    if valid && prev_cfg != u32::MAX && prev_cfg != cfg_mode {
        if cfg.cam_mode == CameraFollowMode::FirstPerson {
            set_view_mode(true, "f8 menu");
        } else if prev_cfg == CameraFollowMode::FirstPerson as u32 {
            set_view_mode(false, "f8 menu");
        }
    }
}

fn enforce_first_person(_want_fp: bool) {
    // View-mode transitions are now owned exclusively by `tick_view_mode()` on the main thread.
}

unsafe extern "C" fn hook_cam_update(ac: *mut u8, flag: u64) {
    let orig: unsafe extern "C" fn(*mut u8, u64) = unsafe { std::mem::transmute(ORIG_CAM_UPDATE) };
    unsafe { orig(ac, flag) };

    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    let cfg = get_config();
    let valid = VEH_VALID.load(Relaxed);
    if cfg.cam_mode == CameraFollowMode::FirstPerson && valid {
        enforce_first_person(true);
        HAS_SMOOTH_H.store(false, Relaxed);
        if now_ms() < RECENTER_UNTIL_MS.load(Relaxed) && ptr_ok(ac as usize) {
            unsafe {
                let h_ptr = *((ac.add(0xD8)) as *const *mut f32);
                let p_ptr = *((ac.add(0xE0)) as *const *const f32);
                if ptr_ok(h_ptr as usize) && ptr_ok(p_ptr as usize) {
                    let cur_p = p_ptr.read_unaligned();
                    let fwd_x = f32::from_bits(FWD_X_BITS.load(Relaxed));
                    let fwd_y = f32::from_bits(FWD_Y_BITS.load(Relaxed));
                    let car_h = (-fwd_x).atan2(fwd_y);
                    if car_h.is_finite() && cur_p.is_finite() {
                        h_ptr.write_unaligned(car_h);
                        let out_ptr = *((ac.add(0xE8)) as *const *mut [f32; 4]);
                        if ptr_ok(out_ptr as usize) {
                            out_ptr.write_unaligned([car_h, cur_p, 0.0, 0.0]);
                        }
                        (ac.add(0xF0) as *mut [f32; 4]).write_unaligned([car_h, cur_p, 0.0, 0.0]);
                        (ac.add(0x80) as *mut f32).write_unaligned(car_h);
                        (ac.add(0x90) as *mut f32).write_unaligned(car_h);
                    }
                }
            }
        }
        return;
    }
    enforce_first_person(false);

    if cfg.cam_mode == CameraFollowMode::Off || !valid {
        HAS_SMOOTH_H.store(false, Relaxed);
        return;
    }
    if (flag & 0xFF) != 0 {
        return;
    }
    if !ptr_ok(ac as usize) {
        return;
    }

    // Yield only when holding Look Behind ('C') or Right Mouse Button.
    let now = now_ms();
    if unsafe { GetAsyncKeyState(0x43) } < 0 || unsafe { GetAsyncKeyState(0x02) } < 0 {
        USER_ORBIT_UNTIL_MS.store(now + 500, Relaxed);
        HAS_SMOOTH_H.store(false, Relaxed);
        return;
    }
    if now < USER_ORBIT_UNTIL_MS.load(Relaxed) {
        HAS_SMOOTH_H.store(false, Relaxed);
        return;
    }

    unsafe {
        let h_ptr = *((ac.add(0xD8)) as *const *mut f32);
        let p_ptr = *((ac.add(0xE0)) as *const *const f32);
        if !ptr_ok(h_ptr as usize) || !ptr_ok(p_ptr as usize) {
            return;
        }
        let cur_h = h_ptr.read_unaligned();
        let cur_p = p_ptr.read_unaligned();
        if !cur_h.is_finite() || !cur_p.is_finite() {
            return;
        }

        let prev_ms = LAST_FRAME_MS.swap(now, Relaxed);
        let dt = if prev_ms == 0 {
            0.016
        } else {
            ((now.saturating_sub(prev_ms)) as f32 / 1000.0).clamp(0.001, 0.05)
        };

        let fwd_x = f32::from_bits(FWD_X_BITS.load(Relaxed));
        let fwd_y = f32::from_bits(FWD_Y_BITS.load(Relaxed));
        let vel_x = f32::from_bits(VEL_X_BITS.load(Relaxed));
        let vel_y = f32::from_bits(VEL_Y_BITS.load(Relaxed));
        let speed = f32::from_bits(SPEED_BITS.load(Relaxed));
        let steer = f32::from_bits(STEER_BITS.load(Relaxed));

        let car_h = (-fwd_x).atan2(fwd_y);
        let vel_h = (-vel_x).atan2(vel_y);
        let forward_dot = fwd_x * vel_x + fwd_y * vel_y;

        let mut target_h = car_h;
        let glance = GLANCE_DIR.load(Relaxed);
        let auto_rev = cfg.auto_reverse_cam && REV_ACTIVE.load(Relaxed);
        if glance == 2 || auto_rev {
            target_h = wrap_angle(car_h + std::f32::consts::PI);
        } else if glance == -1 {
            target_h = wrap_angle(car_h + 1.25);
        } else if glance == 1 {
            target_h = wrap_angle(car_h - 1.25);
        } else if speed > 8.0 && forward_dot > 4.0 {
            let fwd_ratio = (forward_dot / speed).clamp(0.0, 1.0);
            let max_blend = match cfg.cam_mode {
                CameraFollowMode::Chase => 0.12,
                CameraFollowMode::DriftApex => 0.15,
                CameraFollowMode::Off | CameraFollowMode::FirstPerson => 0.0,
            };
            let vel_blend = ((speed - 8.0) / 14.0).clamp(0.0, 1.0) * fwd_ratio * max_blend;
            let slip_h = wrap_angle(vel_h - car_h).clamp(-0.45, 0.45);
            target_h = wrap_angle(car_h + slip_h * vel_blend);
        }

        if cfg.cam_mode == CameraFollowMode::DriftApex {
            let prev_s = f32::from_bits(STEER_SMOOTH_BITS.load(Relaxed));
            let smooth_s = prev_s * 0.95 + steer * 0.05;
            STEER_SMOOTH_BITS.store(smooth_s.to_bits(), Relaxed);
            let apex_rad = cfg.cam_apex.clamp(0.0, 16.0).to_radians();
            let speed_scale = ((speed - 2.5) / 10.0).clamp(0.0, 1.0);
            target_h = wrap_angle(target_h - smooth_s * apex_rad * speed_scale);
        }

        let base_h = if HAS_SMOOTH_H.load(Relaxed) {
            f32::from_bits(SMOOTH_H_BITS.load(Relaxed))
        } else {
            cur_h
        };
        let alpha = (dt * 2.8 * cfg.cam_follow).clamp(0.01, 0.12);
        let max_step = dt * 2.4;
        let step = (wrap_angle(target_h - base_h) * alpha).clamp(-max_step, max_step);
        let new_h = wrap_angle(base_h + step);

        SMOOTH_H_BITS.store(new_h.to_bits(), Relaxed);
        HAS_SMOOTH_H.store(true, Relaxed);

        h_ptr.write_unaligned(new_h);
        let out_ptr = *((ac.add(0xE8)) as *const *mut [f32; 4]);
        if ptr_ok(out_ptr as usize) {
            out_ptr.write_unaligned([new_h, cur_p, 0.0, 0.0]);
        }
        (ac.add(0xF0) as *mut [f32; 4]).write_unaligned([new_h, cur_p, 0.0, 0.0]);
        (ac.add(0x80) as *mut f32).write_unaligned(new_h);
        (ac.add(0x90) as *mut f32).write_unaligned(new_h);
    }
    }));
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = dot3(v, v).sqrt();
    if l > 1e-5 { [v[0] / l, v[1] / l, v[2] / l] } else { v }
}

#[inline]
fn rot_axis(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    let d = dot3(axis, v);
    let cr = [
        axis[1] * v[2] - axis[2] * v[1],
        axis[2] * v[0] - axis[0] * v[2],
        axis[0] * v[1] - axis[1] * v[0],
    ];
    [
        v[0] * c + cr[0] * s + axis[0] * d * (1.0 - c),
        v[1] * c + cr[1] * s + axis[1] * d * (1.0 - c),
        v[2] * c + cr[2] * s + axis[2] * d * (1.0 - c),
    ]
}

unsafe extern "C" fn on_cam_finalize(cam: *mut u8, focal: *mut f32) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    let cfg = get_config();
    if cfg.cam_mode != CameraFollowMode::FirstPerson || !VEH_VALID.load(Relaxed) {
        enforce_first_person(false);
        return;
    }
    if !ptr_ok(cam as usize) {
        return;
    }

    // Pause dynamic head motion when holding Look Behind ('C'), Right Mouse, or ADS zoom.
    let zoom_x = unsafe { cam.add(CAM_ZOOM_X_AT).cast::<f32>().read_unaligned() };
    let aiming = (0.05..0.95).contains(&zoom_x)
        || unsafe { GetAsyncKeyState(0x43) } < 0
        || unsafe { GetAsyncKeyState(0x02) } < 0;
    if aiming {
        return;
    }

    enforce_first_person(true);

    unsafe {
        let read_v3 = |off: usize| -> [f32; 3] {
            let p = cam.add(off).cast::<f32>();
            [p.read_unaligned(), p.add(1).read_unaligned(), p.add(2).read_unaligned()]
        };
        let write_v3 = |off: usize, v: [f32; 3]| {
            let p = cam.add(off).cast::<f32>();
            p.write_unaligned(v[0]);
            p.add(1).write_unaligned(v[1]);
            p.add(2).write_unaligned(v[2]);
        };

        let right = read_v3(CAM_RIGHT_AT);
        let fwd = read_v3(CAM_FWD_AT);
        let up = read_v3(CAM_UP_AT);
        let pos = read_v3(CAM_POS_AT);
        if !right.iter().all(|x| x.is_finite())
            || !fwd.iter().all(|x| x.is_finite())
            || !up.iter().all(|x| x.is_finite())
            || !pos.iter().all(|x| x.is_finite())
        {
            return;
        }

        let speed = f32::from_bits(SPEED_BITS.load(Relaxed));
        let steer = f32::from_bits(STEER_BITS.load(Relaxed));
        let v_fwd = f32::from_bits(FP_VFWD_BITS.load(Relaxed));
        let v_lat = f32::from_bits(FP_VLAT_BITS.load(Relaxed));
        let yaw_rate = f32::from_bits(FP_YAW_BITS.load(Relaxed));
        let gas = f32::from_bits(FP_GAS_BITS.load(Relaxed));
        let brake = f32::from_bits(FP_BRAKE_BITS.load(Relaxed));

        let scale = cfg.cam_follow.clamp(0.2, 2.0);
        let spd_t = ((speed - 2.0) / 14.0).clamp(0.0, 1.0);
        let drift_slip = if speed > 4.0 && v_fwd > 2.0 {
            (-v_lat).atan2(v_fwd.abs().max(5.0)).clamp(-0.55, 0.55)
        } else {
            0.0
        };

        // 1. Smooth look-ahead into turns & drift slip (or bindable cockpit glance / reverse cam)
        let glance = GLANCE_DIR.load(Relaxed);
        let auto_rev = cfg.auto_reverse_cam && REV_ACTIVE.load(Relaxed);
        let glance_target = if glance == 2 || auto_rev {
            std::f32::consts::PI
        } else if glance == -1 {
            1.26
        } else if glance == 1 {
            -1.26
        } else {
            0.0
        };
        let prev_g = f32::from_bits(GLANCE_SMOOTH_BITS.load(Relaxed));
        let glance_yaw = prev_g * 0.72 + glance_target * 0.28;
        GLANCE_SMOOTH_BITS.store(glance_yaw.to_bits(), Relaxed);

        let target_yaw = if glance_target.abs() > 0.1 {
            0.0
        } else {
            ((-steer * 0.22) + drift_slip * 0.36) * spd_t * scale
        };
        let prev_yaw = f32::from_bits(FP_YAW_OFF_BITS.load(Relaxed));
        let yaw_off = (prev_yaw * 0.88 + target_yaw * 0.12).clamp(-0.42, 0.42);
        FP_YAW_OFF_BITS.store(yaw_off.to_bits(), Relaxed);
        let total_yaw = yaw_off + glance_yaw;

        // 2. Cornering G-force head roll
        let target_roll = (-yaw_rate * 0.045 * spd_t * scale).clamp(-0.075, 0.075);
        let prev_roll = f32::from_bits(FP_ROLL_OFF_BITS.load(Relaxed));
        let roll_off = prev_roll * 0.90 + target_roll * 0.10;
        FP_ROLL_OFF_BITS.store(roll_off.to_bits(), Relaxed);

        // 3. Longitudinal head surge (accel pushes head back, braking shifts forward) & lateral sway
        let target_surge = ((brake * 0.032 - gas * 0.024) * spd_t * scale).clamp(-0.04, 0.04);
        let prev_surge = f32::from_bits(FP_SURGE_OFF_BITS.load(Relaxed));
        let surge = prev_surge * 0.90 + target_surge * 0.10;
        FP_SURGE_OFF_BITS.store(surge.to_bits(), Relaxed);

        let target_sway = (yaw_rate * 0.018 * spd_t * scale).clamp(-0.03, 0.03);
        let prev_sway = f32::from_bits(FP_SWAY_OFF_BITS.load(Relaxed));
        let sway = prev_sway * 0.90 + target_sway * 0.10;
        FP_SWAY_OFF_BITS.store(sway.to_bits(), Relaxed);

        let new_fwd = norm3(rot_axis(fwd, up, total_yaw));
        let right_yawed = norm3(rot_axis(right, up, total_yaw));
        let new_right = norm3(rot_axis(right_yawed, new_fwd, roll_off));
        let new_up = norm3(rot_axis(up, new_fwd, roll_off));
        let target_sy = current_seat_y();
        let prev_sy = f32::from_bits(FP_SEAT_Y_SMOOTH_BITS.load(Relaxed));
        let seat_y = prev_sy * 0.92 + target_sy * 0.08;
        FP_SEAT_Y_SMOOTH_BITS.store(seat_y.to_bits(), Relaxed);

        let target_sz = current_seat_z();
        let prev_sz = f32::from_bits(FP_SEAT_Z_SMOOTH_BITS.load(Relaxed));
        let seat_z = prev_sz * 0.92 + target_sz * 0.08;
        FP_SEAT_Z_SMOOTH_BITS.store(seat_z.to_bits(), Relaxed);

        let new_pos = [
            pos[0] + fwd[0] * (surge + seat_y) + right[0] * sway + up[0] * seat_z,
            pos[1] + fwd[1] * (surge + seat_y) + right[1] * sway + up[1] * seat_z,
            pos[2] + fwd[2] * (surge + seat_y) + right[2] * sway + up[2] * seat_z,
        ];

        write_v3(CAM_RIGHT_AT, new_right);
        write_v3(CAM_FWD_AT, new_fwd);
        write_v3(CAM_UP_AT, new_up);
        write_v3(CAM_POS_AT, new_pos);

        // 4. Dynamic speed FOV + per-vehicle base FOV
        let base_fov = f32::from_bits(FP_BASE_FOV_BITS.load(Relaxed)).clamp(0.60, 1.60);
        let target_fov =
            base_fov * (1.0 + (speed / 45.0).clamp(0.0, 1.0) * cfg.fp_fov_boost.clamp(0.0, 0.30));
        let prev_fov = f32::from_bits(FP_FOV_BITS.load(Relaxed));
        let fov_scale = prev_fov * 0.92 + target_fov * 0.08;
        FP_FOV_BITS.store(fov_scale.to_bits(), Relaxed);
        if !focal.is_null() {
            let lens = focal.read_unaligned();
            if lens.is_finite() && lens.abs() > 1e-3 && fov_scale > 0.5 {
                focal.write_unaligned(lens / fov_scale);
            }
        }
    }
    }));
}

fn alloc_near(near: usize) -> Option<*mut u8> {
    let lo = near.saturating_sub(0x7000_0000);
    let hi = near.saturating_add(0x7000_0000).min(0x0000_7fff_f000_0000);
    let mut addr = lo.max(0x1000_0000);
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    while addr < hi {
        let queried = unsafe {
            VirtualQuery(
                Some(addr as *const c_void),
                &mut mbi,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if queried == 0 {
            break;
        }
        if mbi.State == MEM_FREE && mbi.RegionSize >= 0x1000 {
            let aligned = ((mbi.BaseAddress as usize) + 0xFFFF) & !0xFFFF;
            if aligned >= lo && aligned < hi {
                let p = unsafe {
                    VirtualAlloc(
                        Some(aligned as *const c_void),
                        4096,
                        MEM_RESERVE | MEM_COMMIT,
                        PAGE_READWRITE,
                    )
                };
                if !p.is_null() {
                    return Some(p.cast::<u8>());
                }
            }
        }
        let next = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
        if next <= addr {
            break;
        }
        addr = next;
    }
    None
}

fn install_fp_hook(base: usize) {
    if FP_HOOKED.load(Relaxed) {
        return;
    }
    let site = base + CAM_FINALIZE_CALL_SITE;
    let target = base + CAM_FINALIZE_CALL_TARGET;
    let current = unsafe { std::slice::from_raw_parts(site as *const u8, 5) };
    if current != CAM_FINALIZE_CALL_BYTES {
        crate::log_msg("camera: fp cam_finalize call bytes mismatch (skipping)");
        return;
    }
    let Some(page) = alloc_near(site) else {
        crate::log_msg(&format!("camera: fp alloc_near failed for {site:#x}"));
        return;
    };
    let mut c = Vec::with_capacity(192);
    c.extend([0x9c, 0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53]);
    c.extend([0x48, 0x81, 0xec, 0x88, 0x00, 0x00, 0x00]);
    for x in 0..6u8 {
        c.extend([0xf3, 0x0f, 0x7f, 0x44 | (x << 3), 0x24, 0x20 + 0x10 * x]);
    }
    c.extend([0x48, 0x89, 0xf1, 0x48, 0x8d, 0x54, 0x24, 0x20]);
    c.extend([0x48, 0xb8]);
    c.extend((on_cam_finalize as *const () as usize as u64).to_le_bytes());
    c.extend([0xff, 0xd0]);
    for x in 0..6u8 {
        c.extend([0xf3, 0x0f, 0x6f, 0x44 | (x << 3), 0x24, 0x20 + 0x10 * x]);
    }
    c.extend([0x48, 0x81, 0xc4, 0x88, 0x00, 0x00, 0x00]);
    c.extend([0x41, 0x5b, 0x41, 0x5a, 0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, 0x58, 0x9d]);
    c.extend([0xff, 0x25, 0x00, 0x00, 0x00, 0x00]);
    c.extend((target as u64).to_le_bytes());

    let rel = (page as isize) - ((site + 5) as isize);
    let Ok(rel32) = i32::try_from(rel) else { return };
    let mut patch = [0xe8u8, 0, 0, 0, 0];
    patch[1..5].copy_from_slice(&rel32.to_le_bytes());

    unsafe {
        std::ptr::copy_nonoverlapping(c.as_ptr(), page, c.len());
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        if VirtualProtect(page as *const c_void, 4096, PAGE_EXECUTE_READ, &mut old).is_err() {
            return;
        }
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(page as *const c_void), c.len());
        if VirtualProtect(site as *const c_void, 5, PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), site as *mut u8, 5);
            let _ = VirtualProtect(site as *const c_void, 5, old, &mut old);
            let _ = FlushInstructionCache(GetCurrentProcess(), Some(site as *const c_void), 5);
            FP_HOOKED.store(true, Relaxed);
            crate::log_msg(&format!("camera: fp cam_finalize hooked at {site:#x}"));
        }
    }
}

pub fn install(base: usize, size: usize) {
    TITLE_BASE.store(base, Relaxed);
    install_fp_hook(base);

    if HOOKED.load(Relaxed) || size < CAM_AOB.len() {
        return;
    }
    let mem = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
    let Some(off) = mem.windows(CAM_AOB.len()).position(|w| w == CAM_AOB) else {
        crate::log_msg("camera: camFollowAutoCenter::Update AOB not found");
        return;
    };
    let target = base + off;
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
        std::ptr::copy_nonoverlapping(target as *const u8, tramp, PROLOGUE_LEN);
        let back = jump_abs(target + PROLOGUE_LEN);
        std::ptr::copy_nonoverlapping(back.as_ptr(), tramp.add(PROLOGUE_LEN), 14);
        ORIG_CAM_UPDATE = tramp as usize;

        let patch = jump_abs(hook_cam_update as *const () as usize);
        let mut old = windows::Win32::System::Memory::PAGE_PROTECTION_FLAGS(0);
        if VirtualProtect(target as *const c_void, PROLOGUE_LEN, PAGE_EXECUTE_READWRITE, &mut old).is_ok() {
            std::ptr::copy_nonoverlapping(patch.as_ptr(), target as *mut u8, PROLOGUE_LEN);
            let _ = VirtualProtect(target as *const c_void, PROLOGUE_LEN, old, &mut old);
            let _ = FlushInstructionCache(GetCurrentProcess(), Some(target as *const c_void), PROLOGUE_LEN);
            HOOKED.store(true, Relaxed);
            crate::log_msg(&format!("camera: camFollowAutoCenter::Update hooked at {target:#x}"));
        }
    }
}
