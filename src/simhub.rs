//! Localhost UDP telemetry exporter using the 311-byte Forza Data Out ("Car Dash") format.
//! Works natively in SimHub (select "Forza Motorsport 7", UDP port 20777) for
//! ShakeIt Wind, Bass Shakers, and Dashes with no custom plugin required.

use std::net::UdpSocket;
use std::time::Instant;

pub struct TelemetryData {
    pub active: bool,
    pub speed_ms: f32,
    pub v_fwd: f32,
    pub v_lat: f32,
    pub yaw_rate: f32,
    pub g_lon: f32,
    pub g_lat: f32,
    pub steer: f32,
    pub gas: f32,
    pub brake: f32,
    pub clutch: f32,
    pub handbrake: bool,
    pub rpm: f32,
    pub max_rpm: f32,
    pub gear: i32, // -1 = N, 0 = R, 1..=10 = 1st..10th
    pub susp_comp: [f32; 4],
    pub slip_lat: [f32; 4],
    pub skid: [f32; 4],
    pub offroad: [bool; 4],
    pub water: [bool; 4],
    pub model_hash: u64,
}

pub struct SimHubBridge {
    socket: Option<UdpSocket>,
    target: String,
    start: Instant,
    tick: u32,
}

impl SimHubBridge {
    pub fn new(port: u16) -> Self {
        if port == 0 {
            return Self {
                socket: None,
                target: String::new(),
                start: Instant::now(),
                tick: 0,
            };
        }
        let sock = UdpSocket::bind("0.0.0.0:0").ok();
        if let Some(ref s) = sock {
            let _ = s.set_nonblocking(true);
        }
        Self {
            socket: sock,
            target: format!("127.0.0.1:{port}"),
            start: Instant::now(),
            tick: 0,
        }
    }

    /// Call once per 4 ms worker tick. Sends at ~62.5 Hz (every 4th tick).
    pub fn maybe_send(&mut self, d: &TelemetryData) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 4 != 0 {
            return;
        }
        let Some(ref sock) = self.socket else { return };

        let mut buf = [0u8; 311];
        let put_i32 = |b: &mut [u8; 311], off: usize, v: i32| {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        let put_u32 = |b: &mut [u8; 311], off: usize, v: u32| {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        let put_f32 = |b: &mut [u8; 311], off: usize, v: f32| {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };

        // Sled block (0..232)
        put_i32(&mut buf, 0, if d.active { 1 } else { 0 }); // IsRaceOn
        put_u32(&mut buf, 4, self.start.elapsed().as_millis() as u32); // TimestampMS
        put_f32(&mut buf, 8, d.max_rpm.max(1000.0)); // EngineMaxRpm
        put_f32(&mut buf, 12, 800.0); // EngineIdleRpm
        put_f32(&mut buf, 16, if d.active { d.rpm } else { 0.0 }); // CurrentEngineRpm

        // Accelerations in m/s^2 (X = lateral, Y = vertical, Z = longitudinal)
        put_f32(&mut buf, 20, if d.active { d.g_lat * 9.81 } else { 0.0 });
        put_f32(&mut buf, 28, if d.active { d.g_lon * 9.81 } else { 0.0 });

        // Local velocities in m/s (X = lateral, Z = forward)
        put_f32(&mut buf, 32, if d.active { d.v_lat } else { 0.0 });
        put_f32(&mut buf, 40, if d.active { d.v_fwd } else { 0.0 });

        // Angular velocity Y (yaw rate)
        put_f32(&mut buf, 48, if d.active { d.yaw_rate } else { 0.0 });

        for i in 0..4 {
            let o = i * 4;
            if d.active {
                put_f32(&mut buf, 68 + o, d.susp_comp[i].clamp(0.0, 1.0)); // NormalizedSuspensionTravel
                put_f32(&mut buf, 84 + o, d.skid[i]); // TireSlipRatio
                put_i32(&mut buf, 116 + o, if d.offroad[i] { 1 } else { 0 }); // WheelOnRumbleStrip
                put_f32(&mut buf, 132 + o, if d.water[i] { 1.0 } else { 0.0 }); // WheelInPuddleDepth
                put_f32(&mut buf, 148 + o, if d.offroad[i] { 0.7 } else { 0.0 }); // SurfaceRumble
                put_f32(&mut buf, 164 + o, d.slip_lat[i]); // TireSlipAngle
                put_f32(&mut buf, 180 + o, d.skid[i].max(d.slip_lat[i].abs())); // TireCombinedSlip
                put_f32(&mut buf, 196 + o, d.susp_comp[i] * 0.25); // SuspensionTravelMeters
            }
        }

        put_i32(&mut buf, 212, (d.model_hash & 0x7FFF_FFFF) as i32); // CarOrdinal

        // Dash block (232..311)
        put_f32(&mut buf, 244, if d.active { d.speed_ms } else { 0.0 }); // Speed (m/s)
        put_f32(&mut buf, 276, 1.0); // Fuel (100%)

        if d.active {
            buf[303] = (d.gas.clamp(0.0, 1.0) * 255.0).round() as u8; // Accel
            buf[304] = (d.brake.clamp(0.0, 1.0) * 255.0).round() as u8; // Brake
            buf[305] = (d.clutch.clamp(0.0, 1.0) * 255.0).round() as u8; // Clutch
            buf[306] = if d.handbrake { 255 } else { 0 }; // HandBrake
            buf[307] = match d.gear {
                0 => 0,             // Reverse
                g if g > 0 => g.min(10) as u8,
                _ => 11,            // Neutral
            };
            buf[308] = (d.steer.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8; // Steer
        }

        let _ = sock.send_to(&buf, &self.target);
    }
}