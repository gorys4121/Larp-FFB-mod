//! Localhost UDP telemetry exporter for SimHub (ShakeIt Wind, Bass Shakers, Dashes).

use std::net::UdpSocket;

pub const SIMHUB_ADDR: &str = "127.0.0.1:20777";
pub const PACKET_VERSION: u16 = 1;

pub const FLAG_VALID: u16 = 1 << 0;
pub const FLAG_PAUSED: u16 = 1 << 1;
pub const FLAG_STALLED: u16 = 1 << 2;
pub const FLAG_OFFROAD: u16 = 1 << 3;
pub const FLAG_WATER: u16 = 1 << 4;
pub const FLAG_CRUISE: u16 = 1 << 5;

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

pub struct SimHubBridge {
    socket: Option<UdpSocket>,
    target: String,
    tick: u32,
}

impl SimHubBridge {
    pub fn new(port: u16) -> Self {
        if port == 0 {
            return Self { socket: None, target: String::new(), tick: 0 };
        }
        let sock = UdpSocket::bind("0.0.0.0:0").ok();
        if let Some(ref s) = sock {
            let _ = s.set_nonblocking(true);
        }
        Self {
            socket: sock,
            target: format!("127.0.0.1:{port}"),
            tick: 0,
        }
    }

    /// Call once per 4 ms worker tick. Sends at ~62.5 Hz (every 4th tick).
    pub fn maybe_send(&mut self, pkt: &TelemetryPacket) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 4 != 0 {
            return;
        }
        let Some(ref sock) = self.socket else { return };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                pkt as *const TelemetryPacket as *const u8,
                std::mem::size_of::<TelemetryPacket>(),
            )
        };
        let _ = sock.send_to(bytes, &self.target);
    }
}