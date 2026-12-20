//! Configuration, bindings, and `WheelFFB.ini` persistence.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CameraFollowMode {
    Off = 0,
    Chase = 1,
    DriftApex = 2,
    FirstPerson = 3,
}

impl CameraFollowMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off (Game)",
            Self::Chase => "Chase Follow",
            Self::DriftApex => "Drift + Apex",
            Self::FirstPerson => "First Person",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "game" => Self::Off,
            "2" | "drift" | "apex" | "drift+apex" | "driftapex" => Self::DriftApex,
            "3" | "fp" | "first" | "firstperson" | "first person" => Self::FirstPerson,
            _ => Self::Chase,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransmissionMode {
    Automatic = 0,
    Sequential = 1,
    HShifter = 2,
}

impl TransmissionMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Sequential => "Sequential",
            Self::HShifter => "H-Shifter",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "sequential" | "seq" | "1" => Self::Sequential,
            "hshifter" | "h-shifter" | "h" | "2" => Self::HShifter,
            _ => Self::Automatic,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AxisId {
    X = 0,
    Y = 1,
    Z = 2,
    Rx = 3,
    Ry = 4,
    Rz = 5,
    Slider0 = 6,
    Slider1 = 7,
}

impl AxisId {
    pub fn name(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Rx => "Rx",
            Self::Ry => "Ry",
            Self::Rz => "Rz",
            Self::Slider0 => "Slider0",
            Self::Slider1 => "Slider1",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "x" => Self::X,
            "y" => Self::Y,
            "z" => Self::Z,
            "rx" => Self::Rx,
            "ry" => Self::Ry,
            "rz" => Self::Rz,
            "slider0" => Self::Slider0,
            "slider1" => Self::Slider1,
            _ => return None,
        })
    }

    pub const ALL: [Self; 8] = [
        Self::X,
        Self::Y,
        Self::Z,
        Self::Rx,
        Self::Ry,
        Self::Rz,
        Self::Slider0,
        Self::Slider1,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AxisBind {
    pub dev: usize,
    pub axis: AxisId,
    pub invert: bool,
}

impl AxisBind {
    pub fn fmt_ini(self) -> String {
        format!("{}:{}:{}", self.dev, self.axis.name(), if self.invert { 1 } else { 0 })
    }

    pub fn parse_ini(s: &str) -> Option<Self> {
        let mut parts = s.trim().split(':');
        let dev = parts.next()?.parse::<usize>().ok()?;
        let axis = AxisId::from_str(parts.next()?)?;
        let invert = parts.next().is_some_and(|v| v == "1" || v == "true");
        Some(Self { dev, axis, invert })
    }

    pub fn label(self) -> String {
        format!("Dev{} {} {}", self.dev, self.axis.name(), if self.invert { "(Inv)" } else { "" })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ButtonBind {
    pub dev: usize,
    pub btn: usize,
}

impl ButtonBind {
    pub fn fmt_ini(self) -> String {
        format!("{}:{}", self.dev, self.btn)
    }

    pub fn parse_ini(s: &str) -> Option<Self> {
        let (d, b) = s.trim().split_once(':')?;
        Some(Self {
            dev: d.parse::<usize>().ok()?,
            btn: b.parse::<usize>().ok()?,
        })
    }

    pub fn label(self) -> String {
        format!("Dev{} Btn {}", self.dev, self.btn + 1)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VehCamPreset {
    pub fov: f32,
    pub seat_y: f32,
    pub seat_z: f32,
}

#[derive(Clone)]
pub struct Config {
    pub enabled: bool,
    pub hw_angle: f32,
    pub lock_angle: f32,
    pub anti_deadzone: f32,
    pub min_force: f32,
    pub ffb_gain: f32,
    pub sat_gain: f32,
    pub road_gain: f32,
    pub vibe_gain: f32,
    pub damper: f32,
    pub ffb_smoothing: f32,
    pub ffb_invert: bool,
    pub ffb_soft_clip: bool,
    pub auto_ffb: bool,
    pub pedal_deadzone: f32,
    pub clutch_bite: f32,
    pub drift_assist: f32,
    pub launch_rpm: f32,
    pub auto_blip: bool,
    pub ign_cut_shift: bool,
    pub rack_weight: f32,
    pub dry_steer_scrub: bool,
    pub speed_limiter_kmh: f32,
    pub transmission: TransmissionMode,
    pub realistic_clutch: bool,
    pub clutch_realism: f32,
    pub manual_ignition_only: bool,
    pub keep_engine_on_exit: bool,
    pub pedals_as_keys: bool,
    pub cam_mode: CameraFollowMode,
    pub cam_follow: f32,
    pub cam_apex: f32,
    pub fp_seat_y: f32,
    pub fp_seat_z: f32,
    pub fp_fov_boost: f32,
    pub hud_enabled: bool,
    pub hud_mph: bool,
    pub hud_telemetry: bool,
    pub simhub_enabled: bool,
    pub simhub_port: u16,
    pub log: bool,
    // Axis bindings (None = auto-detect)
    pub bind_steer: Option<AxisBind>,
    pub bind_gas: Option<AxisBind>,
    pub bind_brake: Option<AxisBind>,
    pub bind_clutch: Option<AxisBind>,
    // Button bindings
    pub bind_shift_up: Option<ButtonBind>,
    pub bind_shift_down: Option<ButtonBind>,
    pub bind_handbrake: Option<ButtonBind>,
    pub bind_handbrake_axis: Option<AxisBind>,
    pub bind_clutch_btn: Option<ButtonBind>,
    pub bind_starter: Option<ButtonBind>,
    pub bind_horn: Option<ButtonBind>,
    pub bind_lights: Option<ButtonBind>,
    pub bind_cruise: Option<ButtonBind>,
    pub bind_center_view: Option<ButtonBind>,
    pub bind_auto_reverse: Option<ButtonBind>,
    // H-shifter gears 1..=6 and reverse (index 0 = R, 1..=6 = 1st..6th)
    pub bind_gears: [Option<ButtonBind>; 7],
    pub veh_cams: BTreeMap<u64, VehCamPreset>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            hw_angle: 900.0,
            lock_angle: 900.0,
            anti_deadzone: 0.15,
            min_force: 0.06,
            ffb_gain: 1.0,
            sat_gain: 1.0,
            road_gain: 0.0,
            vibe_gain: 0.0,
            damper: 0.25,
            ffb_smoothing: 0.75,
            ffb_invert: false,
            ffb_soft_clip: true,
            auto_ffb: false,
            pedal_deadzone: 0.03,
            clutch_bite: 0.78,
            drift_assist: 0.0,
            launch_rpm: 0.0,
            auto_blip: false,
            ign_cut_shift: true,
            rack_weight: 1.0,
            dry_steer_scrub: true,
            speed_limiter_kmh: 0.0,
            transmission: TransmissionMode::Automatic,
            realistic_clutch: true,
            clutch_realism: 0.70,
            manual_ignition_only: false,
            keep_engine_on_exit: false,
            pedals_as_keys: false,
            cam_mode: CameraFollowMode::Chase,
            cam_follow: 1.0,
            cam_apex: 22.0,
            fp_seat_y: 0.0,
            fp_seat_z: 0.0,
            fp_fov_boost: 0.15,
            hud_enabled: true,
            hud_mph: false,
            hud_telemetry: true,
            simhub_enabled: true,
            simhub_port: 9999,
            log: false,
            bind_steer: None,
            bind_gas: None,
            bind_brake: None,
            bind_clutch: None,
            bind_shift_up: None,
            bind_shift_down: None,
            bind_handbrake: None,
            bind_handbrake_axis: None,
            bind_clutch_btn: None,
            bind_starter: None,
            bind_horn: None,
            bind_lights: None,
            bind_cruise: None,
            bind_center_view: None,
            bind_auto_reverse: None,
            bind_gears: [None; 7],
            veh_cams: BTreeMap::new(),
        }
    }
}

pub static INI_DIR: OnceLock<PathBuf> = OnceLock::new();
pub static LIVE_CONFIG: Mutex<Option<Arc<Config>>> = Mutex::new(None);
static SAVE_LOCK: Mutex<()> = Mutex::new(());
static DIRTY_AT_MS: AtomicU64 = AtomicU64::new(0);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

pub fn get_config() -> Arc<Config> {
    let mut g = LIVE_CONFIG.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(g.get_or_insert_with(|| Arc::new(Config::default())))
}

pub fn update_config(f: impl FnOnce(&mut Config)) {
    let mut g = LIVE_CONFIG.lock().unwrap_or_else(PoisonError::into_inner);
    let mut next = g.as_deref().cloned().unwrap_or_default();
    f(&mut next);
    *g = Some(Arc::new(next));
}

pub fn flush_dirty_config() {
    let dirty_ms = DIRTY_AT_MS.load(Relaxed);
    if dirty_ms == 0 {
        return;
    }
    let now = START.elapsed().as_millis() as u64;
    if now.saturating_sub(dirty_ms) >= 500
        && DIRTY_AT_MS
            .compare_exchange(dirty_ms, 0, Relaxed, Relaxed)
            .is_ok()
    {
        save_config(&get_config());
    }
}

pub fn get_veh_cam(model: u64) -> VehCamPreset {
    let cfg = get_config();
    if model != 0 {
        if let Some(&p) = cfg.veh_cams.get(&model) {
            return p;
        }
    }
    VehCamPreset {
        fov: 1.0,
        seat_y: cfg.fp_seat_y,
        seat_z: cfg.fp_seat_z,
    }
}

pub fn set_veh_cam(model: u64, preset: VehCamPreset) {
    if model == 0 {
        return;
    }
    let clamped = VehCamPreset {
        fov: preset.fov.clamp(0.60, 1.60),
        seat_y: preset.seat_y.clamp(-0.20, 0.20),
        seat_z: preset.seat_z.clamp(-0.15, 0.15),
    };
    update_config(|cfg| {
        let is_default = (clamped.fov - 1.0).abs() < 0.005
            && (clamped.seat_y - cfg.fp_seat_y).abs() < 0.005
            && (clamped.seat_z - cfg.fp_seat_z).abs() < 0.005;
        if is_default {
            cfg.veh_cams.remove(&model);
        } else {
            cfg.veh_cams.insert(model, clamped);
        }
    });
    DIRTY_AT_MS.store((START.elapsed().as_millis() as u64).max(1), Relaxed);
}

fn parse_bool(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

pub fn load_from_dir(dir: PathBuf) -> Config {
    let _ = INI_DIR.set(dir.clone());
    let ini_path = dir.join("WheelFFB.ini");
    let mut cfg = Config::default();

    match std::fs::read_to_string(&ini_path) {
        Ok(text) => {
            for raw in text.lines() {
                let line = raw.split([';', '#']).next().unwrap_or("").trim();
                let Some((k, v)) = line.split_once('=') else { continue };
                let k = k.trim().to_ascii_lowercase();
                let v = v.trim();
                match k.as_str() {
                    "enabled" => cfg.enabled = parse_bool(v),
                "hw_angle" => if let Ok(n) = v.parse::<f32>() { cfg.hw_angle = n.clamp(180.0, 1440.0); },
                "lock_angle" => if let Ok(n) = v.parse::<f32>() { cfg.lock_angle = n.clamp(180.0, 1080.0); },
                "anti_deadzone" => if let Ok(n) = v.parse::<f32>() { cfg.anti_deadzone = n.clamp(0.0, 0.45); },
                "min_force" => if let Ok(n) = v.parse::<f32>() { cfg.min_force = n.clamp(0.0, 0.25); },
                "ffb_gain" => if let Ok(n) = v.parse::<f32>() { cfg.ffb_gain = n.clamp(0.0, 2.0); },
                "sat_gain" | "spring" => if let Ok(n) = v.parse::<f32>() { cfg.sat_gain = n.clamp(0.0, 2.0); },
                "road_gain" => if let Ok(n) = v.parse::<f32>() { cfg.road_gain = n.clamp(0.0, 2.0); },
                "vibe_gain" => if let Ok(n) = v.parse::<f32>() { cfg.vibe_gain = n.clamp(0.0, 2.0); },
                "damper" => if let Ok(n) = v.parse::<f32>() { cfg.damper = n.clamp(0.0, 1.0); },
                "ffb_smoothing" => if let Ok(n) = v.parse::<f32>() { cfg.ffb_smoothing = n.clamp(0.0, 0.95); },
                "ffb_invert" => cfg.ffb_invert = parse_bool(v),
                "ffb_soft_clip" => cfg.ffb_soft_clip = parse_bool(v),
                "auto_ffb" => cfg.auto_ffb = parse_bool(v),
                "pedal_deadzone" => if let Ok(n) = v.parse::<f32>() { cfg.pedal_deadzone = n.clamp(0.0, 0.15); },
                "clutch_bite" => if let Ok(n) = v.parse::<f32>() { cfg.clutch_bite = n.clamp(0.40, 0.92); },
                "drift_assist" => if let Ok(n) = v.parse::<f32>() { cfg.drift_assist = n.clamp(0.0, 1.0); },
                "launch_rpm" => if let Ok(n) = v.parse::<f32>() { cfg.launch_rpm = n.clamp(0.0, 7000.0); },
                "auto_blip" => cfg.auto_blip = parse_bool(v),
                "ign_cut_shift" => cfg.ign_cut_shift = parse_bool(v),
                "rack_weight" => if let Ok(n) = v.parse::<f32>() { cfg.rack_weight = n.clamp(0.50, 1.50); },
                "dry_steer_scrub" => cfg.dry_steer_scrub = parse_bool(v),
                "speed_limiter_kmh" => if let Ok(n) = v.parse::<f32>() { cfg.speed_limiter_kmh = n.clamp(0.0, 220.0); },
                "transmission" => cfg.transmission = TransmissionMode::from_str(v),
                "realistic_clutch" => cfg.realistic_clutch = parse_bool(v),
                "clutch_realism" => if let Ok(n) = v.parse::<f32>() { cfg.clutch_realism = n.clamp(0.0, 1.0); },
                "manual_ignition_only" => cfg.manual_ignition_only = parse_bool(v),
                "keep_engine_on_exit" => cfg.keep_engine_on_exit = parse_bool(v),
                "pedals_as_keys" => cfg.pedals_as_keys = parse_bool(v),
                "cam_mode" => cfg.cam_mode = CameraFollowMode::from_str(v),
                "cam_follow" => if let Ok(n) = v.parse::<f32>() { cfg.cam_follow = n.clamp(0.1, 2.0); },
                "cam_apex" => if let Ok(n) = v.parse::<f32>() { cfg.cam_apex = n.clamp(0.0, 40.0); },
                "fp_seat_y" => if let Ok(n) = v.parse::<f32>() { cfg.fp_seat_y = n.clamp(-0.20, 0.20); },
                "fp_seat_z" => if let Ok(n) = v.parse::<f32>() { cfg.fp_seat_z = n.clamp(-0.15, 0.15); },
                "fp_fov_boost" => if let Ok(n) = v.parse::<f32>() { cfg.fp_fov_boost = n.clamp(0.0, 0.30); },
                "hud_enabled" => cfg.hud_enabled = parse_bool(v),
                "hud_mph" => cfg.hud_mph = parse_bool(v) || v.eq_ignore_ascii_case("mph"),
                "hud_telemetry" => cfg.hud_telemetry = parse_bool(v),
                "simhub_enabled" => cfg.simhub_enabled = parse_bool(v),
                "simhub_port" => if let Ok(n) = v.parse::<u16>() { cfg.simhub_port = n; },
                "log" => cfg.log = parse_bool(v),
                "bind_steer" => cfg.bind_steer = AxisBind::parse_ini(v),
                "bind_gas" => cfg.bind_gas = AxisBind::parse_ini(v),
                "bind_brake" => cfg.bind_brake = AxisBind::parse_ini(v),
                "bind_clutch" => cfg.bind_clutch = AxisBind::parse_ini(v),
                "bind_shift_up" => cfg.bind_shift_up = ButtonBind::parse_ini(v),
                "bind_shift_down" => cfg.bind_shift_down = ButtonBind::parse_ini(v),
                "bind_handbrake" => cfg.bind_handbrake = ButtonBind::parse_ini(v),
                "bind_handbrake_axis" => cfg.bind_handbrake_axis = AxisBind::parse_ini(v),
                "bind_clutch_btn" => cfg.bind_clutch_btn = ButtonBind::parse_ini(v),
                "bind_starter" => cfg.bind_starter = ButtonBind::parse_ini(v),
                "bind_horn" => cfg.bind_horn = ButtonBind::parse_ini(v),
                "bind_lights" => cfg.bind_lights = ButtonBind::parse_ini(v),
                "bind_cruise" => cfg.bind_cruise = ButtonBind::parse_ini(v),
                "bind_center_view" => cfg.bind_center_view = ButtonBind::parse_ini(v),
                "bind_auto_reverse" => cfg.bind_auto_reverse = ButtonBind::parse_ini(v),
                "bind_gear_r" => cfg.bind_gears[0] = ButtonBind::parse_ini(v),
                "bind_gear_1" => cfg.bind_gears[1] = ButtonBind::parse_ini(v),
                "bind_gear_2" => cfg.bind_gears[2] = ButtonBind::parse_ini(v),
                "bind_gear_3" => cfg.bind_gears[3] = ButtonBind::parse_ini(v),
                "bind_gear_4" => cfg.bind_gears[4] = ButtonBind::parse_ini(v),
                "bind_gear_5" => cfg.bind_gears[5] = ButtonBind::parse_ini(v),
                "bind_gear_6" => cfg.bind_gears[6] = ButtonBind::parse_ini(v),
                // Unknown key, check for vehicle FOV overrides
                _ => {
                    if let Some(hex) = k.strip_prefix("veh_cam_0x") {
                        let mut parts = v.split(':');
                        if let (Ok(model), Some(Ok(fov)), Some(Ok(sy)), Some(Ok(sz))) = (
                            u64::from_str_radix(hex, 16),
                            parts.next().map(str::parse::<f32>),
                            parts.next().map(str::parse::<f32>),
                            parts.next().map(str::parse::<f32>),
                        ) {
                            cfg.veh_cams.insert(
                                model,
                                VehCamPreset {
                                    fov: fov.clamp(0.60, 1.60),
                                    seat_y: sy.clamp(-0.20, 0.20),
                                    seat_z: sz.clamp(-0.15, 0.15),
                                },
                            );
                        }
                    } else if let Some(hex) = k.strip_prefix("veh_fov_0x") {
                        if let (Ok(model), Ok(fov)) =
                            (u64::from_str_radix(hex, 16), v.parse::<f32>())
                        {
                            cfg.veh_cams.insert(
                                model,
                                VehCamPreset {
                                    fov: fov.clamp(0.60, 1.60),
                                    seat_y: cfg.fp_seat_y,
                                    seat_z: cfg.fp_seat_z,
                                },
                            );
                        }
                    }
                }
            }
        }
    }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            save_config(&cfg);
        }
        Err(_) => {}
    }

    let mut g = LIVE_CONFIG.lock().unwrap_or_else(PoisonError::into_inner);
    *g = Some(Arc::new(cfg.clone()));
    cfg
}

pub fn save_config(cfg: &Config) {
    let path = INI_DIR
        .get()
        .map(|d| d.join("WheelFFB.ini"))
        .unwrap_or_else(|| PathBuf::from("WheelFFB.ini"));

    let fmt_ax = |b: Option<AxisBind>| b.map_or_else(|| "auto".to_owned(), |x| x.fmt_ini());
    let fmt_btn = |b: Option<ButtonBind>| b.map_or_else(|| "auto".to_owned(), |x| x.fmt_ini());

    let mut text = format!(
        "[WheelFFB]\n\
         enabled={}\n\
         hw_angle={:.0}\n\
         lock_angle={:.0}\n\
         anti_deadzone={:.2}\n\
         min_force={:.2}\n\
         ffb_gain={:.2}\n\
         sat_gain={:.2}\n\
         road_gain={:.2}\n\
         vibe_gain={:.2}\n\
         damper={:.2}\n\
         ffb_smoothing={:.2}\n\
         ffb_invert={}\n\
         ffb_soft_clip={}\n\
         auto_ffb={}\n\
         pedal_deadzone={:.2}\n\
         clutch_bite={:.2}\n\
         drift_assist={:.2}\n\
         launch_rpm={:.0}\n\
         auto_blip={}\n\
         ign_cut_shift={}\n\
         rack_weight={:.2}\n\
         dry_steer_scrub={}\n\
         speed_limiter_kmh={:.0}\n\
         transmission={}\n\
         realistic_clutch={}\n\
         clutch_realism={:.2}\n\
         manual_ignition_only={}\n\
         keep_engine_on_exit={}\n\
         pedals_as_keys={}\n\
         cam_mode={}\n\
         cam_follow={:.2}\n\
         cam_apex={:.0}\n\
         fp_seat_y={:.2}\n\
         fp_seat_z={:.2}\n\
         fp_fov_boost={:.2}\n\
         hud_enabled={}\n\
         hud_mph={}\n\
         hud_telemetry={}\n\
         simhub_enabled={}\n\
         simhub_port={}\n\
         log={}\n\
         bind_steer={}\n\
         bind_gas={}\n\
         bind_brake={}\n\
         bind_clutch={}\n\
         bind_shift_up={}\n\
         bind_shift_down={}\n\
         bind_handbrake={}\n\
         bind_handbrake_axis={}\n\
         bind_clutch_btn={}\n\
         bind_starter={}\n\
         bind_horn={}\n\
         bind_lights={}\n\
         bind_cruise={}\n\
         bind_center_view={}\n\
         bind_auto_reverse={}\n\
         bind_gear_r={}\n\
         bind_gear_1={}\n\
         bind_gear_2={}\n\
         bind_gear_3={}\n\
         bind_gear_4={}\n\
         bind_gear_5={}\n\
         bind_gear_6={}\n",
        u8::from(cfg.enabled),
        cfg.hw_angle,
        cfg.lock_angle,
        cfg.anti_deadzone,
        cfg.min_force,
        cfg.ffb_gain,
        cfg.sat_gain,
        cfg.road_gain,
        cfg.vibe_gain,
        cfg.damper,
        cfg.ffb_smoothing,
        u8::from(cfg.ffb_invert),
        u8::from(cfg.ffb_soft_clip),
        u8::from(cfg.auto_ffb),
        cfg.pedal_deadzone,
        cfg.clutch_bite,
        cfg.drift_assist,
        cfg.launch_rpm,
        u8::from(cfg.auto_blip),
        u8::from(cfg.ign_cut_shift),
        cfg.rack_weight,
        u8::from(cfg.dry_steer_scrub),
        cfg.speed_limiter_kmh,
        cfg.transmission.label(),
        u8::from(cfg.realistic_clutch),
        cfg.clutch_realism,
        u8::from(cfg.manual_ignition_only),
        u8::from(cfg.keep_engine_on_exit),
        u8::from(cfg.pedals_as_keys),
        cfg.cam_mode as i32,
        cfg.cam_follow,
        cfg.cam_apex,
        cfg.fp_seat_y,
        cfg.fp_seat_z,
        cfg.fp_fov_boost,
        u8::from(cfg.hud_enabled),
        u8::from(cfg.hud_mph),
        u8::from(cfg.hud_telemetry),
        u8::from(cfg.simhub_enabled),
        cfg.simhub_port,
        u8::from(cfg.log),
        fmt_ax(cfg.bind_steer),
        fmt_ax(cfg.bind_gas),
        fmt_ax(cfg.bind_brake),
        fmt_ax(cfg.bind_clutch),
        fmt_btn(cfg.bind_shift_up),
        fmt_btn(cfg.bind_shift_down),
        fmt_btn(cfg.bind_handbrake),
        fmt_ax(cfg.bind_handbrake_axis),
        fmt_btn(cfg.bind_clutch_btn),
        fmt_btn(cfg.bind_starter),
        fmt_btn(cfg.bind_horn),
        fmt_btn(cfg.bind_lights),
        fmt_btn(cfg.bind_cruise),
        fmt_btn(cfg.bind_center_view),
        fmt_btn(cfg.bind_auto_reverse),
        fmt_btn(cfg.bind_gears[0]),
        fmt_btn(cfg.bind_gears[1]),
        fmt_btn(cfg.bind_gears[2]),
        fmt_btn(cfg.bind_gears[3]),
        fmt_btn(cfg.bind_gears[4]),
        fmt_btn(cfg.bind_gears[5]),
        fmt_btn(cfg.bind_gears[6]),
    );
    for (&model, p) in &cfg.veh_cams {
        text.push_str(&format!(
            "veh_cam_0x{model:016X}={:.2}:{:.2}:{:.2}\n",
            p.fov, p.seat_y, p.seat_z
        ));
    }
    let _guard = SAVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let tmp = path.with_extension("ini.tmp");
    if std::fs::write(&tmp, &text).is_ok() {
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::write(&path, &text);
            let _ = std::fs::remove_file(&tmp);
        }
    } else {
        let _ = std::fs::write(&path, &text);
    }
}
