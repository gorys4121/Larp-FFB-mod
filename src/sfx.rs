//! Realistic automotive cabin Sound FX synthesizer (`winmm` `waveOut` 44.1 kHz mixer).
//! Zero external asset files: uses physical-modeling damped modal resonances,
//! band-passed noise transients, asymmetric relay mechanics, and a soft-limiting
//! multi-voice mixer so overlapping sounds never interrupt each other.

use std::f32::consts::TAU;
use std::ffi::c_void;
use std::sync::{LazyLock, Mutex};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

const SR: f32 = 44_100.0;
const SR_U32: u32 = 44_100;
const BUF_SAMPLES: usize = 882; // 20 ms latency @ 44.1 kHz
const NUM_BUFS: usize = 3;
const MAX_VOICES: usize = 8;

#[derive(Clone, Copy, Debug)]
pub enum Sfx {
    SignalTick,
    SignalTock,
    ShiftChime,
    GearGrind,
    StarterClick,
    GateCue,
    HandbrakeClick,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WaveHdr,
    reserved: usize,
}

const WHDR_DONE: u32 = 0x0000_0001;
const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
const WAVE_FORMAT_PCM: u16 = 1;

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveOutOpen(
        phwo: *mut isize,
        u_device_id: u32,
        pwfx: *const WaveFormatEx,
        dw_callback: usize,
        dw_instance: usize,
        fdw_open: u32,
    ) -> u32;
    fn waveOutPrepareHeader(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutUnprepareHeader(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutWrite(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutClose(hwo: isize) -> u32;
}

/// Deterministic xorshift32 PRNG for repeatable filtered noise transients.
struct Rng(u32);
impl Rng {
    #[inline]
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// Simple RBJ biquad bandpass filter for body/cavity & synchro-tooth coloration.
#[derive(Clone, Copy)]
struct BandPass {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BandPass {
    fn new(freq: f32, q: f32) -> Self {
        let w0 = TAU * (freq / SR).clamp(0.001, 0.45);
        let alpha = w0.sin() / (2.0 * q.max(0.25));
        let cos_w0 = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b2: -alpha / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// One-pole low-pass filter to tame harsh ultrasonic edges and add dash housing warmth.
struct LowPass {
    a: f32,
    y: f32,
}

impl LowPass {
    fn new(cutoff_hz: f32) -> Self {
        let rc = 1.0 / (TAU * cutoff_hz.max(40.0));
        let dt = 1.0 / SR;
        Self { a: dt / (rc + dt), y: 0.0 }
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        self.y += self.a * (x - self.y);
        self.y
    }
}

struct SoundBank {
    signal_tick: Vec<f32>,
    signal_tock: Vec<f32>,
    shift_chime: Vec<f32>,
    gear_grind: Vec<f32>,
    starter_click: Vec<f32>,
    gate_cue: Vec<f32>,
    handbrake_click: Vec<f32>,
}

fn synth_relay_click(seed: u32, f_hi: f32, f_mid: f32, f_body: f32, amp: f32) -> Vec<f32> {
    // Models a real automotive flasher relay inside a plastic steering column shroud:
    // ultra-brief contact snap + two damped spring/armature modes + muted housing thump.
    let len = (SR * 0.068) as usize;
    let mut out = vec![0.0f32; len];
    let mut rng = Rng(seed);
    let mut bp_snap = BandPass::new(f_hi * 1.15, 2.2);
    let mut bp_shroud = BandPass::new(620.0, 1.4);
    let mut lp = LowPass::new(5200.0);

    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / SR;
        // Double micro-bounce typical of mechanical contacts (0 ms & 2.6 ms)
        let n1 = rng.next_f32() * (-t / 0.0014).exp();
        let dt2 = (t - 0.0026).max(0.0);
        let n2 = if t >= 0.0026 {
            rng.next_f32() * 0.42 * (-dt2 / 0.0011).exp()
        } else {
            0.0
        };
        let impulse = bp_snap.tick(n1 + n2) * 0.85;
        let mode_hi = (TAU * f_hi * t).sin() * (-t / 0.0042).exp() * 0.34;
        let mode_mid = (TAU * f_mid * t).sin() * (-t / 0.0065).exp() * 0.42;
        let body = ((TAU * f_body * t).sin() + 0.3 * (TAU * (f_body * 1.55) * t).sin())
            * (-t / 0.011).exp()
            * 0.38;
        let shroud = bp_shroud.tick(n1) * (-t / 0.009).exp() * 0.45;
        // Soft 0.35 ms attack ramp avoids any digital click
        let env = (t / 0.00035).min(1.0);
        *s = (lp.tick(impulse + mode_hi + mode_mid + body + shroud) * env * amp).clamp(-1.0, 1.0);
    }
    out
}

fn synth_shift_chime() -> Vec<f32> {
    // Warm GT3-style cockpit shift alert (soft attack, dual pure harmonics + subtle wooden transient).
    let len = (SR * 0.14) as usize;
    let mut out = vec![0.0f32; len];
    let mut lp = LowPass::new(4800.0);
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / SR;
        let att = (t / 0.006).min(1.0);
        let f1 = 1318.5; // E6
        let f2 = 2637.0; // E7 shimmer
        let f3 = 1975.5; // B6 fifth warmth
        let w = (TAU * f1 * t).sin() * (-t / 0.055).exp() * 0.62
            + (TAU * f3 * t).sin() * (-t / 0.032).exp() * 0.20
            + (TAU * f2 * t).sin() * (-t / 0.022).exp() * 0.14;
        // Slight release taper in the final 10 ms
        let rel = if i + 441 > len {
            (len - i) as f32 / 441.0
        } else {
            1.0
        };
        *s = (lp.tick(w) * att * rel * 0.55).clamp(-1.0, 1.0);
    }
    out
}

fn synth_gear_grind() -> Vec<f32> {
    // Synchronizer tooth-mesh crunch: band-passed metallic noise amplitude-modulated
    // by a jittered ~48 Hz dog-ring chatter plus damped gearbox case resonance.
    let len = (SR * 0.24) as usize;
    let mut out = vec![0.0f32; len];
    let mut rng = Rng(0x5A1C_92D3);
    let mut bp1 = BandPass::new(1080.0, 2.8);
    let mut bp2 = BandPass::new(2280.0, 3.4);
    let mut bp_case = BandPass::new(340.0, 1.8);
    let mut lp = LowPass::new(5600.0);

    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / SR;
        let env = (t / 0.008).min(1.0) * (-t / 0.088).exp();
        // Rapid tooth strikes slowing slightly as synchro slows down
        let chatter_f = 54.0 - t * 65.0;
        let mod_tooth = 0.28 + 0.72 * ((TAU * chatter_f * t).sin() * 0.5 + 0.5).powf(2.2);
        let noise = rng.next_f32();
        let metal = bp1.tick(noise) * 0.85 + bp2.tick(noise) * 0.65;
        let case_thud = bp_case.tick(noise) * 0.55 + (TAU * 185.0 * t).sin() * (-t / 0.045).exp() * 0.16;
        let raw = (metal * mod_tooth + case_thud) * env * 1.15;
        *s = (lp.tick(raw) * 0.72).tanh();
    }
    out
}

fn synth_starter_click() -> Vec<f32> {
    // Heavy copper solenoid clack + slight spring rattle.
    let len = (SR * 0.095) as usize;
    let mut out = vec![0.0f32; len];
    let mut rng = Rng(0x7B31_04F1);
    let mut bp = BandPass::new(1650.0, 2.1);
    let mut lp = LowPass::new(3800.0);

    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / SR;
        let n = rng.next_f32() * (-t / 0.0045).exp();
        let thump = (TAU * (195.0 - t * 420.0).max(95.0) * t).sin() * (-t / 0.018).exp() * 0.62;
        let clack = bp.tick(n) * 0.75 + (TAU * 940.0 * t).sin() * (-t / 0.009).exp() * 0.30;
        let t2 = (t - 0.019).max(0.0);
        let rebound = if t >= 0.019 {
            (TAU * 410.0 * t2).sin() * (-t2 / 0.010).exp() * 0.22
        } else {
            0.0
        };
        let env = (t / 0.0008).min(1.0);
        *s = (lp.tick(thump + clack + rebound) * env * 0.80).tanh();
    }
    out
}

fn synth_gate_cue() -> Vec<f32> {
    // Clean motorsport timing gate chime: ascending two-note soft bell (A5 -> E6).
    let len = (SR * 0.28) as usize;
    let mut out = vec![0.0f32; len];
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f32 / SR;
        let n1 = (TAU * 880.0 * t).sin() * (-t / 0.085).exp() * (t / 0.006).min(1.0) * 0.45
            + (TAU * 1760.0 * t).sin() * (-t / 0.045).exp() * 0.12;
        let n2 = if t >= 0.085 {
            let t2 = t - 0.085;
            (TAU * 1318.5 * t2).sin() * (-t2 / 0.095).exp() * (t2 / 0.006).min(1.0) * 0.48
                + (TAU * 2637.0 * t2).sin() * (-t2 / 0.045).exp() * 0.14
        } else {
            0.0
        };
        let rel = if i + 600 > len {
            (len - i) as f32 / 600.0
        } else {
            1.0
        };
        *s = ((n1 + n2) * rel * 0.60).clamp(-1.0, 1.0);
    }
    out
}

static BANK: LazyLock<SoundBank> = LazyLock::new(|| SoundBank {
    signal_tick: synth_relay_click(0xA123_4567, 1920.0, 980.0, 290.0, 0.72),
    signal_tock: synth_relay_click(0xB891_2345, 1620.0, 840.0, 248.0, 0.58),
    shift_chime: synth_shift_chime(),
    gear_grind: synth_gear_grind(),
    starter_click: synth_starter_click(),
    gate_cue: synth_gate_cue(),
    handbrake_click: synth_relay_click(0xC456_789A, 2450.0, 1280.0, 460.0, 0.40),
});

#[derive(Clone, Copy)]
struct Voice {
    kind: Sfx,
    pos: usize,
    gain: f32,
}

static VOICES: Mutex<Vec<Voice>> = Mutex::new(Vec::new());
static STARTED: AtomicBool = AtomicBool::new(false);

fn clip_of(kind: Sfx) -> &'static [f32] {
    let b = &*BANK;
    match kind {
        Sfx::SignalTick => &b.signal_tick,
        Sfx::SignalTock => &b.signal_tock,
        Sfx::ShiftChime => &b.shift_chime,
        Sfx::GearGrind => &b.gear_grind,
        Sfx::StarterClick => &b.starter_click,
        Sfx::GateCue => &b.gate_cue,
        Sfx::HandbrakeClick => &b.handbrake_click,
    }
}

pub fn play(kind: Sfx, gain: f32) {
    let cfg = crate::config::get_config();
    if !cfg.sfx_enabled || cfg.sfx_volume <= 0.01 {
        return;
    }
    ensure_started();
    let v_gain = (gain * cfg.sfx_volume).clamp(0.0, 1.5);
    if v_gain <= 0.01 {
        return;
    }
    if let Ok(mut vs) = VOICES.lock() {
        if vs.len() >= MAX_VOICES {
            vs.remove(0);
        }
        vs.push(Voice { kind, pos: 0, gain: v_gain });
    }
}

pub fn ensure_started() {
    if STARTED.swap(true, Relaxed) {
        return;
    }
    // Pre-warm sound bank on the audio thread so the first click never stalls.
    std::thread::Builder::new()
        .name("wheel-sfx".into())
        .spawn(mixer_loop)
        .ok();
}

fn mixer_loop() {
    let _ = &*BANK;
    let wfx = WaveFormatEx {
        w_format_tag: WAVE_FORMAT_PCM,
        n_channels: 1,
        n_samples_per_sec: SR_U32,
        n_avg_bytes_per_sec: SR_U32 * 2,
        n_block_align: 2,
        w_bits_per_sample: 16,
        cb_size: 0,
    };
    let mut hwo: isize = 0;
    let res = unsafe { waveOutOpen(&mut hwo, WAVE_MAPPER, &wfx, 0, 0, 0) };
    if res != 0 || hwo == 0 {
        crate::log_msg(&format!("sfx: waveOutOpen failed ({res})"));
        return;
    }

    let mut bufs: Vec<Box<[i16; BUF_SAMPLES]>> = (0..NUM_BUFS)
        .map(|_| Box::new([0i16; BUF_SAMPLES]))
        .collect();
    let mut hdrs: Vec<WaveHdr> = bufs
        .iter_mut()
        .map(|b| WaveHdr {
            lp_data: b.as_mut_ptr().cast::<u8>(),
            dw_buffer_length: (BUF_SAMPLES * 2) as u32,
            dw_bytes_recorded: 0,
            dw_user: 0,
            dw_flags: WHDR_DONE,
            dw_loops: 0,
            lp_next: std::ptr::null_mut(),
            reserved: 0,
        })
        .collect();

    for h in &mut hdrs {
        let _ = unsafe { waveOutPrepareHeader(hwo, h, size_of::<WaveHdr>() as u32) };
    }
    let mut in_flight = [false; NUM_BUFS];

    let mut mix = [0.0f32; BUF_SAMPLES];
    while !crate::STOP_REQUESTED.load(Relaxed) {
        let mut wrote_any = false;
        for (bi, h) in hdrs.iter_mut().enumerate() {
            if in_flight[bi] && (h.dw_flags & WHDR_DONE) == 0 {
                continue;
            }
            in_flight[bi] = false;
            mix.fill(0.0);
            let mut active = false;
            if let Ok(mut vs) = VOICES.lock() {
                let mut i = 0;
                while i < vs.len() {
                    let clip = clip_of(vs[i].kind);
                    let pos = vs[i].pos;
                    let g = vs[i].gain;
                    let remain = clip.len().saturating_sub(pos);
                    let take = remain.min(BUF_SAMPLES);
                    for j in 0..take {
                        mix[j] += clip[pos + j] * g;
                    }
                    if take > 0 {
                        active = true;
                    }
                    vs[i].pos += take;
                    if vs[i].pos >= clip.len() {
                        vs.swap_remove(i);
                    } else {
                        i += 1;
                    }
                }
            }
            if active {
                for (dst, &s) in bufs[bi].iter_mut().zip(mix.iter()) {
                    *dst = (s.tanh() * 31_000.0).clamp(-32_767.0, 32_767.0) as i16;
                }
                if unsafe { waveOutWrite(hwo, h, size_of::<WaveHdr>() as u32) } == 0 {
                    in_flight[bi] = true;
                    wrote_any = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(if wrote_any { 4 } else { 10 }));
    }

    let _ = unsafe {
        for h in &mut hdrs {
            let _ = waveOutUnprepareHeader(hwo, h, size_of::<WaveHdr>() as u32);
        }
        let _ = waveOutClose(hwo);
    };
    let _ = std::ptr::null::<c_void>();
}
