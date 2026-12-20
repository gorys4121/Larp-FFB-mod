//! Custom point-to-point Drift & Sprint Zone timing gates.
//! Drop Gate A (Start) and Gate B (Finish) anywhere on the map to time runs
//! and track drift score between the two gates with saved personal bests.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Instant;

use crate::config::{get_config, save_config, update_config};
use crate::sfx::{self, Sfx};

pub static ZONE_REQ: AtomicU32 = AtomicU32::new(0); // 1=set A, 2=set B, 3=clear
pub static ZONE_STATE: AtomicU32 = AtomicU32::new(0); // 0=none, 1=armed, 2=running, 3=finished
pub static ZONE_TIME_BITS: AtomicU32 = AtomicU32::new(0);
pub static ZONE_DRIFT_SCORE: AtomicU32 = AtomicU32::new(0);

#[derive(Default)]
struct ZoneData {
    gate_a: Option<(f32, f32)>,
    gate_b: Option<(f32, f32)>,
    running_since: Option<Instant>,
    drift_pts: f32,
    last_pos: Option<(f32, f32)>,
}

static STATE: Mutex<ZoneData> = Mutex::new(ZoneData {
    gate_a: None,
    gate_b: None,
    running_since: None,
    drift_pts: 0.0,
    last_pos: None,
});

#[inline]
fn dist_sq(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    dx * dx + dy * dy
}

pub fn request_set_a() {
    ZONE_REQ.store(1, Relaxed);
}

pub fn request_set_b() {
    ZONE_REQ.store(2, Relaxed);
}

pub fn request_clear() {
    ZONE_REQ.store(3, Relaxed);
}

pub fn update(valid: bool, x: f32, y: f32, speed: f32, drift_deg: f32, dt: f32) {
    let req = ZONE_REQ.swap(0, Relaxed);
    let Ok(mut z) = STATE.lock() else { return };

    if req == 3 {
        *z = ZoneData::default();
        ZONE_STATE.store(0, Relaxed);
        ZONE_TIME_BITS.store(0, Relaxed);
        ZONE_DRIFT_SCORE.store(0, Relaxed);
        return;
    }
    if valid {
        if req == 1 {
            z.gate_a = Some((x, y));
            z.running_since = None;
            z.drift_pts = 0.0;
            ZONE_STATE.store(1, Relaxed);
            sfx::play(Sfx::GateCue, 0.55);
            crate::log_msg(&format!("zone: Gate A set at ({x:.1}, {y:.1})"));
        } else if req == 2 {
            z.gate_b = Some((x, y));
            z.running_since = None;
            z.drift_pts = 0.0;
            if z.gate_a.is_some() {
                ZONE_STATE.store(1, Relaxed);
            }
            sfx::play(Sfx::GateCue, 0.65);
            crate::log_msg(&format!("zone: Gate B set at ({x:.1}, {y:.1})"));
        }
    }

    if !valid {
        return;
    }
    let cur = (x, y);
    let (Some(ga), Some(gb)) = (z.gate_a, z.gate_b) else {
        z.last_pos = Some(cur);
        return;
    };

    const GATE_R_SQ: f32 = 14.0 * 14.0;
    let in_a = dist_sq(cur, ga) <= GATE_R_SQ;
    let in_b = dist_sq(cur, gb) <= GATE_R_SQ;
    let was_in_a = z.last_pos.is_some_and(|p| dist_sq(p, ga) <= GATE_R_SQ);
    let was_in_b = z.last_pos.is_some_and(|p| dist_sq(p, gb) <= GATE_R_SQ);
    z.last_pos = Some(cur);

    if in_a && !was_in_a && speed > 1.5 {
        z.running_since = Some(Instant::now());
        z.drift_pts = 0.0;
        ZONE_STATE.store(2, Relaxed);
        ZONE_TIME_BITS.store(0, Relaxed);
        ZONE_DRIFT_SCORE.store(0, Relaxed);
        sfx::play(Sfx::GateCue, 0.55);
    } else if let Some(t0) = z.running_since {
        let el = t0.elapsed().as_secs_f32();
        ZONE_TIME_BITS.store(el.to_bits(), Relaxed);
        if speed > 6.0 && drift_deg >= 12.0 {
            z.drift_pts += speed * drift_deg * dt * 0.30;
            ZONE_DRIFT_SCORE.store(z.drift_pts as u32, Relaxed);
        }
        if in_b && !was_in_b && el > 1.0 {
            let final_drift = z.drift_pts as u32;
            z.running_since = None;
            ZONE_STATE.store(3, Relaxed);
            sfx::play(Sfx::GateCue, 0.80);
            let cfg = get_config();
            let mut save = false;
            if cfg.best_zone_s <= 0.0 || el < cfg.best_zone_s {
                update_config(|c| c.best_zone_s = el);
                save = true;
            }
            if final_drift > cfg.best_zone_drift {
                update_config(|c| c.best_zone_drift = final_drift);
                save = true;
            }
            if save {
                save_config(&get_config());
            }
            crate::log_msg(&format!("zone: finished {el:.2}s drift={final_drift}"));
        } else if el > 300.0 {
            z.running_since = None;
            ZONE_STATE.store(1, Relaxed);
        }
    }
}
