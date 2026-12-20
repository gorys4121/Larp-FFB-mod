//! FFB safety guard: smooth 1 s fade-in on vehicle entry / unpause and runaway-torque cutout.
//! Concept credited to `maruyamajin/wheel-bridge` and `kipavy/gta6-wheel` (GPL-3.0-or-later);
//! implemented natively for WheelFFB's normalized torque pipeline.

use std::time::{Duration, Instant};

const FADE_IN_S: f32 = 1.0;
const AWAY_RESET_MS: u64 = 500;
const GUARD_CF_MIN: f32 = 0.85;
const GUARD_RUNAWAY_MS: u64 = 850;
const GUARD_CUT_S: f32 = 1.5;
const GUARD_RETURN_S: f32 = 0.5;
const RUNAWAY_MOVE_NORM: f32 = 0.28;

pub struct FfbSafety {
    active_since: Option<Instant>,
    last_active: Option<Instant>,
    runaway_since: Option<Instant>,
    runaway_sign: f32,
    runaway_start_steer: f32,
    last_steer: f32,
    cut_until: Option<Instant>,
    return_until: Option<Instant>,
}

impl FfbSafety {
    pub fn new() -> Self {
        Self {
            active_since: None,
            last_active: None,
            runaway_since: None,
            runaway_sign: 0.0,
            runaway_start_steer: 0.0,
            last_steer: 0.0,
            cut_until: None,
            return_until: None,
        }
    }

    /// Filter normalized constant force `cf` (`-1.0..1.0`). Returns safe output `cf`.
    pub fn apply(&mut self, enabled: bool, active: bool, steer_norm: f32, cf: f32) -> f32 {
        if !enabled {
            self.active_since = None;
            self.last_active = None;
            self.runaway_since = None;
            self.cut_until = None;
            self.return_until = None;
            self.last_steer = steer_norm;
            return cf;
        }
        let now = Instant::now();
        if !active {
            if let Some(last) = self.last_active
                && now.duration_since(last) > Duration::from_millis(AWAY_RESET_MS)
            {
                self.active_since = None;
                self.runaway_since = None;
            }
            self.last_steer = steer_norm;
            return cf;
        }
        let start = *self.active_since.get_or_insert(now);
        self.last_active = Some(now);

        // 1) Smooth 1s fade-in when entering vehicle or resuming from pause.
        let fade = (now.duration_since(start).as_secs_f32() / FADE_IN_S).clamp(0.0, 1.0);

        // 2) Runaway cutout recovery ramp.
        let mut guard_scale = 1.0f32;
        if let Some(cut_end) = self.cut_until {
            if now < cut_end {
                guard_scale = 0.0;
            } else {
                self.cut_until = None;
                self.return_until = Some(now + Duration::from_secs_f32(GUARD_RETURN_S));
                guard_scale = 0.0;
            }
        } else if let Some(ret_end) = self.return_until {
            if now < ret_end {
                let rem = (ret_end - now).as_secs_f32();
                guard_scale = (1.0 - rem / GUARD_RETURN_S).clamp(0.0, 1.0);
            } else {
                self.return_until = None;
            }
        } else if cf.abs() >= GUARD_CF_MIN && steer_norm.abs() > 0.15 {
            // Only trip on true sustained runaway (high torque + rapid uncontrolled acceleration
            // away from center), never during normal player turn-in or drifting.
            let away_dir = steer_norm.signum();
            let d_away = (steer_norm - self.last_steer) * away_dir;
            if d_away > 0.008 && (self.runaway_sign == 0.0 || self.runaway_sign == cf.signum()) {
                if self.runaway_since.is_none() {
                    self.runaway_since = Some(now);
                    self.runaway_sign = cf.signum();
                    self.runaway_start_steer = steer_norm;
                } else if let Some(rs) = self.runaway_since
                    && now.duration_since(rs).as_millis() as u64 >= GUARD_RUNAWAY_MS
                    && (steer_norm - self.runaway_start_steer).abs() >= RUNAWAY_MOVE_NORM
                {
                    crate::log_msg(&format!(
                        "safety: FFB runaway guard tripped (cf={cf:.2}, steer={steer_norm:.2}) -> 1.5s cutout"
                    ));
                    self.cut_until = Some(now + Duration::from_secs_f32(GUARD_CUT_S));
                    self.runaway_since = None;
                    self.runaway_sign = 0.0;
                    guard_scale = 0.0;
                }
            } else if d_away < -0.005 {
                // Wheel moving back toward center: reset runaway timer.
                self.runaway_since = None;
                self.runaway_sign = 0.0;
            }
        } else {
            self.runaway_since = None;
            self.runaway_sign = 0.0;
        }

        self.last_steer = steer_norm;
        cf * fade * guard_scale
    }
}
