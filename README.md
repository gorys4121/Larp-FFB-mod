# WheelFFB (v2.11.0)

Universal DirectInput steering wheel, multi-device pedal/H-shifter, physics Force Feedback, realistic clutch/gearbox, dynamic camera (including First-Person cockpit DriveCam with per-vehicle presets), and telemetry HUD mod (`WheelFFB.asi`) for game (`1.0.2.1` on `vodka` / `larp`).

---

## Features

### Universal Wheel, Pedal & Shifter Support
- **Any DirectInput (DI8) Force Feedback Wheel**: Automatically detects `DIDC_FORCEFEEDBACK` wheels (`Logitech` DFGT / G25 / G27 / G29 / G920 / G923 / G Pro, `Thrustmaster` T150 / T248 / T300 / T500 / T818 / TMX / T-GT / TS-PC / TS-XW, `Fanatec` CSL / ClubSport / Podium, `Moza`, `Simagic`, `Simucube`, `Cammus`, `Asetek`, `VRS`, `AccuForce`, `OpenFFBoard`, `PXN`, etc.).
- **Up to 8 Simultaneous USB Devices**: Mix and match any wheel base, standalone pedals, USB H-shifter, and handbrake (`128` buttons & `8` axes per device).
- **Interactive Binding + 6-Speed H-Shifter Wizard**: Bind any axis/button (including **analog or button handbrakes** like Moza HBP on Moza R9) or run the step-by-step `R -> 1..6` Shifter Wizard in `F8 -> Device Bindings`.
- **Map & Pause Menu Isolation**: Automatically detects when the Map or Pause Menu is open and blocks wheel/pedal input from interfering with UI navigation, while holding the wheel steady with light damping and resuming FFB cleanly upon unpausing.
- **Live Wheel & FFB Toggle**: Toggle **Wheel & FFB Active** in `F8 -> FFB & Steering` to immediately enable or disable wheel steering, pedals, and force feedback in real time without restarting the game.
- **Controller Coexistence**: Leaves centered steering and right-stick camera look untouched so PlayStation/Xbox controllers still work in-vehicle for looking around, pause map panning, and hotwire minigames, even with secondary USB shifters (e.g. MT-12) plugged in.
- **Hardware Shift LEDs**: Native Windows HID driver for Logitech `G27`, `G29`, `G923`, and `G Pro` physical RPM shift LEDs (flashes at redline).

### Physics-Based Force Feedback
- **Progressive Steering-Rack & Drift Counter-Steer**: Speed-weighted self-centering, front-axle lateral slip & load transfer (including trail-braking front bite), understeer washout lightening, and smooth slip-angle counter-steer during drifts.
- **FFB Soft-Clip Guard & Auto-FFB Clipping Tuner**: Optional `tanh` compression above `80%` torque plus automatic gain tuning to maximize detail without flat-top clipping.
- **Hardware Tire Scrub Damper**: Heavy dry-steering resistance at standstill (`0–3.5 m/s`) that frees up while rolling and stiffens gently at highway speed.
- **Clean Mechanical & Surface Feedback**:
  - Soft-lock endstop spring when `Wheel Range (HW) > Steer Lock (Game)`
  - Hard-braking ABS / front-lockup pulse
  - Gear-grind clunk, pre-stall lugging shudder, and starter crank pulse
  - Dirt / gravel / water surface texture (smooth asphalt stays calm)
- **FFB Polarity Toggle & 4 Presets**: `Real Sim`, `Balanced`, `Light`, and `Direct Drive` (`0%` Min Force).
- **High-Speed Understeer Unlock**: Bypasses GTA's high-speed steering curve & boosts high-speed turn-in authority cleanly.

### Realistic Gearbox, Clutch & Pedals
- **3 Transmission Modes**: `Automatic`, `Sequential` (paddles), and `H-Shifter` (`R` + `1..6`).
- **Assetto-Style Realistic Clutch & True Engine Stall**:
  - Progressive clutch bite point (`DRIVE_CLUTCH`), clutch-bite creep in 1st/2nd/R, and gear grinding when shifting without clutch.
  - **True Engine Shutoff on Stall**: Calls `SetVehicleEngineOnInternal` so the engine actually dies (`0 RPM`, audio stops) until restarted by pressing the clutch / shifting to Neutral (or pressing your bound Starter button) with realistic starter cranking.
- **True Analog Pedals & 250 Hz Delta-Sigma PWM**: Choose **Direct Analog** (`Pedals as Keys = Off`, writing straight to the game's analog triggers) or **250 Hz Delta-Sigma PWM** with adjustable `Pedal Deadzone` (`0–15%`) and `Clutch Bite Point` (`40–92%`). In Reverse gear, Gas drives backwards and Brake stops the car.
- **Fun & Assists**:
  - **2-Step Launch Control** (`2500–6500 RPM`)
  - **Auto-Blip Downshift** (130 ms rev-match blip)
  - **Ignition-Cut Upshift** (75 ms race-gearbox throttle cut)
  - **Drift Counter-Steer Boost** (`0–100%`)
  - **Cruise Control** & **City Speed Limiter** (`30–220 km/h`)
  - Bindable **Horn (`E`)**, **Headlights (`H`)**, **Starter**, **Cruise**, and **Center View** buttons.

### Camera Modes & Live HUD
- **4 Camera Modes**:
  - `Off (Game)`
  - `Chase Follow`
  - `Drift + Apex`
  - `First Person` (dynamic cockpit DriveCam with auto-centering on vehicle entry, look-ahead, drift slip yaw, G-force roll/surge, dynamic speed FOV, binoculars/zoom compatibility, and `Seat Fore/Aft`, `Seat Height`, and `Dynamic FOV` sliders)
  
### Camera & Seat Hotkeys *(Keep NumLock ON)*

All camera and cockpit hotkeys use the Numpad so they don't collide with Vodka's built-in `Alt` / `Ctrl + Alt` vehicle modifiers or `F7` camera toggle:

| Action | Key | Notes |
| :--- | :--- | :--- |
| **Toggle First / Third Person** | `Numpad 5` | Works seamlessly **both on foot and in-car**; stays synced with `F8` & `F7` |
| **Seat Up / Down** | `Numpad 8` / `Numpad 2` | Smoothly adjusts cockpit height; auto-saves per vehicle model |
| **Seat Forward / Back** | `Numpad 6` / `Numpad 4` | Smoothly adjusts cockpit fore/aft; auto-saves per vehicle model |
| **FOV Narrow / Widen / Reset** | `Numpad -` / `Numpad +` / `Numpad *` | Per-vehicle cockpit Base FOV (`60%–160%`); `Numpad *` resets current car |

*Tip: You can also bind a physical **Center View** button on your steering wheel under `F8 > Device Bindings` to snap your cockpit or chase camera straight ahead at any time.*

---

### Highlights in v2.11.0
- **Cohesive First-Person & Per-Car Presets:** Enter any car in First Person and your view automatically aligns forward through the windshield while smoothly gliding to that vehicle model's saved FOV and seat position.
- **Controller & Wheel Coexistence:** Leave `WheelFFB.asi` installed even when playing on an Xbox/PlayStation controller—standard gamepads are ignored by DirectInput (no phantom reverse/pedals), while the HUD, camera presets, and SimHub telemetry keep working. Plugging in your wheel mid-game? Hit **`F8 > Device Bindings > Rescan Devices`**.
- **Realistic Ignition & Engine Persistence:** Bind **Engine Start / Stop** (including G923 D-Pad directions), enable **Manual Ignition Only** so pedals don't auto-start a stalled/off engine, and toggle **Keep Engine On Exit** to leave your car idling when you step out.
- **Map & Pause Isolation:** Opening the Map or Pause Menu isolates wheel/pedal input and parks the wheel with steady damping so you can navigate menus freely on a controller without losing your steering angle.
- **Direct Drive FFB Smoothing & Logitech Shift LEDs:** Includes a live **FFB Smoothing** filter (`F8 > FFB & Steering`) tuned for Direct Drive bases alongside native HID RPM shift LEDs for Logitech G27/G29/G923/G Pro wheels.

---

### Native SimHub Setup (Wind, Bass Shakers & Dashes)
`WheelFFB` streams native 324-byte **Forza Horizon 5 "Data Out"** UDP telemetry at ~62.5 Hz—no custom SimHub plugin needed:
1. Open **SimHub** and select **Forza Horizon 5** as the active game.
2. In SimHub's **Game Config**, confirm the UDP Telemetry Port matches `WheelFFB` (default **`9999`**; configurable live under **`F8 > Camera & HUD > SimHub UDP Port`**).
3. Effects automatically quiet down when you exit a vehicle, stall the engine, or pause the game.
=======
- **Per-Vehicle First-Person Camera Presets**: Automatically recognizes each vehicle model you enter and smoothly glides to your saved cockpit **FOV**, **Seat Fore/Aft**, and **Seat Height** (`WheelFFB.ini`). Adjust on the fly while seated (auto-saves per vehicle):
  
| Action | Key | Notes |
| :--- | :--- | :--- |
| **Toggle First / Third Person** | `Numpad 5` | Works seamlessly **both on foot and in-car**; stays synced with `F8` & `F7` |
| **Seat Up / Down** | `Numpad 8` / `Numpad 2` | Smoothly adjusts cockpit height; auto-saves per vehicle model |
| **Seat Forward / Back** | `Numpad 6` / `Numpad 4` | Smoothly adjusts cockpit fore/aft; auto-saves per vehicle model |
| **FOV Narrow / Widen / Reset** | `Numpad -` / `Numpad +` / `Numpad *` | Per-vehicle cockpit Base FOV (`60%–160%`); `Numpad *` resets current car |

*Tip: You can also bind a physical **Center View** button on your steering wheel under `F8 > Device Bindings` to snap your cockpit or chase camera straight ahead at any time.*
  - Also adjustable via **F8 -> Camera & HUD** (`FP Base FOV (This Car)`, `FP Seat Fore / Aft`, and `FP Seat Height`), with saved car presets preserved on Reset to Defaults.
- **GTA-Style `F8` Menu**: Compact double-buffered side panel (`Up/Down` navigate, `Left/Right` adjust, `Enter` select, `Backspace/Esc` back, `Del` clear binding/reset car preset) with `WH_KEYBOARD_LL` game-key locking while open.
- **Bottom-Right Sim HUD**: Gear indicator, `KM/H` / `MPH` speedometer, segmented RPM bar with shift-light flash (`>= 88%`), `CRU`/`LIM` status, **Pedal & FFB clipping bars**, **4-corner Tire Grip/Slip indicators**, and live **G-Force ball**.

---

## Installation

1. Download **`WheelFFB-v2.9.0.zip`** from Releases.
2. Extract **`WheelFFB.asi`** and **`WheelFFB.ini`** into your runner's `mods\` folder (e.g. `vodka_bin\mods\`).
3. Ensure `LARP_NO_MODS=0` (and `LARP_VEHICLE_AUTO_CENTER=auto` for Chase/Drift Apex camera) in your launcher `.cmd`.
4. Press **`F8`** in-game to open the settings menu, bind your wheel/pedals/shifter, and click **Save Config (WheelFFB.ini)**.

---

## Building from Source

Requires Rust (`edition = "2024"`, MSVC target on Windows):

```sh
cargo build --release
```

Output DLL is at `target/release/WheelFFB.dll` — rename to `WheelFFB.asi`.

---

## Credits

- **[@gorys4121](https://github.com/gorys4121)** — For original Repo and Source!
