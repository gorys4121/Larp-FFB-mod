//! Localhost UDP telemetry exporter for SimHub (ShakeIt Wind, Bass Shakers, Dashes).
//!
//! Emits the Forza Horizon "Data Out" packet (324 bytes). In SimHub, set the active
//! game to Forza Horizon 5 and use the UDP port shown in its Game config (default 9999).

use std::net::UdpSocket;

/// Default target. Must match the "Game telemetry UDP port" in SimHub's Forza Horizon 5 Game config.
pub const FORZA_DEFAULT_PORT: u16 = 9999;
pub const FORZA_ADDR: &str = "127.0.0.1:9999";
pub const OUTGAUGE_ADDR: &str = FORZA_ADDR;
pub const PACKET_VERSION: u16 = 1;

pub const FLAG_VALID: u16 = 1 << 0;
pub const FLAG_PAUSED: u16 = 1 << 1;
pub const FLAG_STALLED: u16 = 1 << 2;
pub const FLAG_OFFROAD: u16 = 1 << 3;
pub const FLAG_WATER: u16 = 1 << 4;
pub const FLAG_CRUISE: u16 = 1 << 5;

pub const FORZA_PACKET_LEN: usize = 324;
const G: f32 = 9.81;

#[repr(C, packed)]
#[derive(Copy, Clone, Default)]
pub struct TelemetryPacket {
    pub magic: [u8; 4],
    pub version: u16,
    pub flags: u16,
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
    pub rpm: f32,
    pub max_rpm: f32,
    pub gear: i32,
    pub susp_comp: [f32; 4],
    pub slip_lat: [f32; 4],
    pub skid: [f32; 4],
    pub grounded: [u8; 4],
    pub model_hash: u64,
}

const _: () = assert!(std::mem::size_of::<TelemetryPacket>() == 120);

#[inline]
fn fin(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn put_f32(buf: &mut [u8], off: usize, v: f32) {
    buf[off..off + 4].copy_from_slice(&fin(v).to_le_bytes());
}

#[inline]
fn put_i32(buf: &mut [u8], off: usize, v: i32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

#[inline]
fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// Build a Forza Horizon (FH4/FH5 layout) 324-byte Data Out packet.
pub fn build_forza_packet(pkt: &TelemetryPacket, timestamp_ms: u32) -> [u8; FORZA_PACKET_LEN] {
    let mut b = [0u8; FORZA_PACKET_LEN];

    // Copy fields out of the packed struct (avoids unaligned references).
    let flags = pkt.flags;
    let active = (flags & FLAG_VALID) != 0 && (flags & FLAG_PAUSED) == 0;

    put_u32(&mut b, 4, timestamp_ms);
    if !active {
        // IsRaceOn = 0 and everything else zero: effects go quiet instead of freezing.
        return b;
    }
    put_i32(&mut b, 0, 1); // IsRaceOn

    let stalled = (flags & FLAG_STALLED) != 0;
    let in_water = (flags & FLAG_WATER) != 0;
    let on_offroad = (flags & FLAG_OFFROAD) != 0;

    let speed = fin(pkt.speed_ms).max(0.0);
    let rpm = if stalled { 0.0 } else { fin(pkt.rpm).max(0.0) };
    let max_rpm = fin(pkt.max_rpm).max(rpm).max(1.0);
    let idle_rpm = if stalled { 0.0 } else { (max_rpm * 0.12).min(1000.0) };
    let (v_fwd, v_lat) = (fin(pkt.v_fwd), fin(pkt.v_lat));
    let (g_lon, g_lat) = (fin(pkt.g_lon), fin(pkt.g_lat));
    let susp = pkt.susp_comp;
    let slip = pkt.slip_lat;
    let skid = pkt.skid;
    let grounded = pkt.grounded;
    let gear = pkt.gear;
    let model_hash = pkt.model_hash;

    put_f32(&mut b, 8, max_rpm); // EngineMaxRpm
    put_f32(&mut b, 12, idle_rpm); // EngineIdleRpm
    put_f32(&mut b, 16, rpm); // CurrentEngineRpm

    // Acceleration (m/s^2): X right, Y up, Z forward
    put_f32(&mut b, 20, g_lat * G);
    put_f32(&mut b, 24, 0.0);
    put_f32(&mut b, 28, g_lon * G);

    // Velocity (m/s)
    put_f32(&mut b, 32, v_lat);
    put_f32(&mut b, 36, 0.0);
    put_f32(&mut b, 40, if v_fwd != 0.0 { v_fwd } else { speed });

    // Angular velocity: Y = yaw
    put_f32(&mut b, 44, 0.0);
    put_f32(&mut b, 48, fin(pkt.yaw_rate));

    for i in 0..4 {
        let is_g = grounded[i] != 0;
        let s = fin(susp[i]).clamp(0.0, 1.0);
        let wheel_skid = if is_g { fin(skid[i]) } else { 0.0 };
        let wheel_slip = if is_g { fin(slip[i]) } else { 0.0 };
        let puddle = if is_g && in_water { 1.0 } else { 0.0 };
        let rumble = if is_g && on_offroad { (speed / 25.0).clamp(0.15, 1.0) } else { 0.0 };

        put_f32(&mut b, 68 + i * 4, s); // NormalizedSuspensionTravel
        put_f32(&mut b, 84 + i * 4, wheel_skid); // TireSlipRatio
        put_f32(&mut b, 100 + i * 4, if is_g { speed / 0.33 } else { 0.0 }); // WheelRotationSpeed
        put_f32(&mut b, 132 + i * 4, puddle); // WheelInPuddleDepth
        put_f32(&mut b, 148 + i * 4, rumble); // SurfaceRumble
        put_f32(&mut b, 164 + i * 4, wheel_slip); // TireSlipAngle
        put_f32(&mut b, 180 + i * 4, wheel_skid.abs().max(wheel_slip.abs())); // TireCombinedSlip
        put_f32(&mut b, 196 + i * 4, s * 0.2); // SuspensionTravelMeters
    }

    put_i32(&mut b, 212, model_hash as i32 & 0x7fff_ffff); // CarOrdinal
    put_i32(&mut b, 216, 3); // CarClass
    put_i32(&mut b, 220, 500); // CarPerformanceIndex
    put_i32(&mut b, 224, 2); // DrivetrainType (RWD)
    put_i32(&mut b, 228, 8); // NumCylinders

    // Dash block (FH4/FH5 start at 244; 232..244 is the Horizon padding)
    put_f32(&mut b, 256, speed); // Speed m/s  <- ShakeIt Wind uses this
    put_f32(&mut b, 260, rpm * 10.0); // Power (W), cosmetic
    put_f32(&mut b, 288, 1.0); // Fuel

    let u8c = |v: f32| (fin(v).clamp(0.0, 1.0) * 255.0) as u8;
    b[315] = u8c(pkt.gas);
    b[316] = u8c(pkt.brake);
    b[317] = u8c(pkt.clutch);
    // Forza gear convention: 0 = Reverse, 1..10 = Forward gears, 11 = Neutral
    b[319] = match gear {
        0 => 0,
        g if g > 0 => g.min(10) as u8,
        _ => 11,
    };
    b[320] = (fin(pkt.steer).clamp(-1.0, 1.0) * 127.0) as i8 as u8;
    b
}

pub struct SimHubBridge {
    socket: Option<UdpSocket>,
    port: u16,
    target: String,
    tick: u32,
    started: std::time::Instant,
    logged_first: bool,
}

impl SimHubBridge {
    /// `port == 0` uses `FORZA_DEFAULT_PORT` (9999); otherwise sends to `127.0.0.1:<port>`.
    pub fn new(port: u16) -> Self {
        let actual_port = if port == 0 { FORZA_DEFAULT_PORT } else { port };
        let sock = match UdpSocket::bind("127.0.0.1:0") {
            Ok(s) => {
                let _ = s.set_nonblocking(true);
                Some(s)
            }
            Err(_) => None,
        };
        Self {
            socket: sock,
            port: actual_port,
            target: format!("127.0.0.1:{actual_port}"),
            tick: 0,
            started: std::time::Instant::now(),
            logged_first: false,
        }
    }

    pub fn set_port(&mut self, port: u16) {
        let actual_port = if port == 0 { FORZA_DEFAULT_PORT } else { port };
        if actual_port != self.port {
            self.port = actual_port;
            self.target = format!("127.0.0.1:{actual_port}");
            self.logged_first = false;
        }
    }

    /// Call once per 4 ms worker tick. Sends at ~62.5 Hz (every 4th tick).
    pub fn maybe_send(&mut self, pkt: &TelemetryPacket) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 4 != 0 {
            return;
        }
        let Some(ref sock) = self.socket else { return };
        let buf = build_forza_packet(pkt, self.started.elapsed().as_millis() as u32);
        if sock.send_to(&buf, &self.target).is_ok() && !self.logged_first {
            self.logged_first = true;
        }
    }
}