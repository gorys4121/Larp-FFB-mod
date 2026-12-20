![WheelFFB v3.1.0 Banner](WheelFFB-v3.1.0-banner.jpg)


# WheelFFB (v3.1.0)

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
- **Hardware Shift LEDs**: Native Windows HID / USB serial driver for **Logitech** `G27`, `G29`, `G923`, `G Pro` and **MOZA** `R3`/`R5`/`R9`/`R12`/`R16`/`R21` physical RPM shift LEDs (flashes at redline).
- **7 Languages Built In**: `Auto` (Windows display language), **English**, **Français**, **Español**, **Deutsch**, **Polski**, **Português**, and **Português (BR)** — switch live in the `F8` Main Menu.
- **Dedicated Road-Texture Channel, Water/Puddles & Boat FFB**: Separate 3rd periodic sine effect for road grain/offroad/puddles (never drowned out by ABS/engine/shift vibrations), directional puddle splash tug & hydroplane lightness, plus boat wave helm sway, landing slams, and hull chop.
- **Turn Signals & Hazards**: Bindable `Left Turn Signal`, `Right Turn Signal`, and `Hazard Lights` with auto-cancel after turns and blinking amber arrows on the HUD.
- **Standout Quality-of-Life & Sim Features**:
  - **One-Click Pedal Calibration Wizard** (`F8 -> Device Bindings`): release -> floor pedals -> auto-saves min/max range, polarity & deadzone per pedal.
  - **4 HUD Themes + Compact Pill Mode** (`Obsidian Carbon`, `Vice Neon`, `GT3 Pro`, `Compact Pill`) with live switching.
  - **0–100 km/h (0–60 mph) & Quarter-Mile (`402 m`) Timer + Trap Speed** plus **Live Drift Score & Combo Counter** (`x1–x4`) with saved personal bests (`best_drift_score`, `best_0_100` in `WheelFFB.ini`).
  - **Pop & Bang / Backfire Wheel Kick** on high-RPM throttle lift-off and 2-step launch cut (`F8 -> Fun & Assists`).
  - **One-Button Burnout / Line Lock** & **Headlight Flash-to-Pass** double high-beam burst (`F8 -> Device Bindings`).
  - **Redline Shift-Light Beep** (`F8 -> Gearbox & Clutch`, warm dual-harmonic GT3 cockpit chime at `>= 88%` RPM).
  - **Built-in Realistic Cabin Sound FX Synth (`44.1 kHz` `waveOut` mixer)** — Bosch-style asymmetric turn-signal relay tick-tock, GT3 shift chime, dog-ring synchro gear grind, copper starter solenoid clack, handbrake click, and ascending timing gate chimes (no external audio files; toggle & volume in `F8 -> HUD & Speedometer`).
  - **USB Hot-Reconnect** & manual **`Rescan USB Devices`** — plug in or wake up a sleeping wheel/shifter mid-game without restarting.
  - **Cockpit Glance (`Look Left / Right / Back`) & Auto Reverse Camera** (`F8 -> Camera` + `Device Bindings`).
  - **Live FFB Test Tool** (`Left Kick`, `Right Kick`, `Sine Sweep` in `F8 -> FFB & Steering`).
  - **Sim-Style TC (`1–5`) & ABS**, **Progressive Analog Handbrake Curve**, and **Per-Car Full Driving Presets** (`Transmission`, `Drift Mode`, `Auto-Blip`, `Lock`, `Launch RPM`).
  - **Draggable & Resizable HUD (`75%–150%`) + Session & Lifetime Stats Card** (`Vmax`, `Peak G`, `0–100`, `1/4 mi`, `Best Drift`, `FFB Clip %`, `Odometer km`) — drag the HUD directly with your mouse while `F8` is open.
  - **Custom Point-to-Point Drift & Sprint Zones** — drop Gate `A` (Start) and Gate `B` (Finish) anywhere on the map with saved personal bests.
  - **Flat-Tire / Burst-Tire Pull & Thump** (reads real integrity/burst/missing flags + flashing hollow rim on HUD) and **Rain Puddle Hash** detection.
  - **Smart Auto-Class FFB Profiles** (`Supercar`, `Sports`, `Sedan`, `SUV`, `Truck`, `Boat`).
  - **Hill-Hold Assist** (auto-holds brake briefly on slope launches) + bindable **`Cruise +5 / -5`** speed buttons.
  - **One-Click Diagnostics Exporter** (`F8 -> Export Diagnostics Report` -> `WheelFFB_diag.txt`).
  - **Wheel D-Pad & Button Menu Navigation** — operate `F8` directly from your rig (`POV`, `B0/Paddles`).
  - **8 Hardware Presets** — `Logitech DFGT/G29`, `G923`, `Thrustmaster T300`, `Moza R3/R5`, `Moza R9/R12`, `Fanatec CSL DD`, `Simucube/DD15+`, and `Drift Spec`.
  - **Clean Assetto-Style Drift Mode** (`Off` / `Street` / `Pro` / `Angle King`) — quick-ratio steering, velocity slip-angle counter-steer stabilizer via the direct steering hook, and automatic `75 ms` clutch-kick initiation (no broken `CWheel` friction hacks or auto-handbrake).
  - **Directional Crash / Curb-Slam Kick** & **Simulated Tire Temps / Heat-Fade** (blue cold → green optimal → amber hot → red overheated, hollow flashing red for flat/burst tires).
  - **Shareable Setup Codes** (`WFFB1:...` via `WheelFFB_setup.txt`), **25 Hz CSV Telemetry Logger** (`WheelFFB_telemetry.csv`), and **Opt-In GitHub Update Check** (`F8 -> Check for Updates`).
  - **SimHub UDP Telemetry Exporter** (`F8 -> HUD & Speedometer`): native 324-byte Forza Horizon 5 "Data Out" stream (`127.0.0.1:9999` default, ~62.5 Hz) for ShakeIt Wind, Bass Shakers, and external dashboards — uses real computed lateral slip ratio & slip angle and silences cleanly when paused/on-foot.
  - **FFB Smoothing, Manual Ignition & Dynamic Keyboard Hook**: temporal low-pass FFB smoothing (`0–95%`), **Manual Ignition Only** + **Keep Engine On Exit** toggles, **Clear All Bindings**, **D-Pad / POV Button Binding**, **Gamepad Auto-Filter**, **Auto Reverse Toggle** bind, and **dynamic `WH_KEYBOARD_LL` hook** (active only while `F8` is open).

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
- **Per-Vehicle First-Person Camera Presets**: Automatically recognizes each vehicle model you enter and smoothly glides to your saved cockpit **FOV**, **Seat Fore/Aft**, and **Seat Height** (`WheelFFB.ini`). Adjust on the fly while seated (auto-saves per vehicle):
  - **`Numpad 5`**: Toggle First-Person camera (works **in-car and on-foot**)
  - **`[` / `]`** or **`Numpad -` / `Numpad +`**: Narrow / widen FOV
  - **`Alt + Up` / `Alt + Down`** or **`Numpad 8` / `Numpad 2`**: Raise / lower seat height
  - **`Alt + Right` / `Alt + Left`** or **`Numpad 6` / `Numpad 4`**: Move seat forward / back
  - **`\`** or **`Numpad *`**: Reset current vehicle's FOV and seat position to defaults
  - Also adjustable via **F8 -> Camera** (`FP Base FOV (This Car)`, `FP Seat Fore / Aft`, and `FP Seat Height`), with saved car presets preserved on Reset to Defaults.
- **GTA-Style `F8` Menu**: Compact double-buffered side panel (`Up/Down` navigate, `Left/Right` adjust, `Enter` select, `Backspace/Esc` back, `Del` clear binding/reset car preset) with `WH_KEYBOARD_LL` game-key locking while open.
- **Bottom-Right Sim HUD**: Gear indicator, `KM/H` / `MPH` speedometer, segmented RPM bar with shift-light flash (`>= 88%`), `CRU`/`LIM` status, **Pedal & FFB clipping bars**, **4-corner Tire Grip/Slip indicators**, and live **G-Force ball**.

---

## Installation

1. Download **`WheelFFB-v3.1.0.zip`** from Releases.
2. Extract **`WheelFFB.asi`** and **`WheelFFB.ini`** into your runner's `mods\` folder (e.g. `vodka_bin\mods\`).
3. Ensure `LARP_NO_MODS=0` (and `LARP_VEHICLE_AUTO_CENTER=auto` for Chase/Drift Apex camera) in your launcher `.cmd`.
4. Press **`F8`** in-game to open the settings menu, bind your wheel/pedals/shifter, and click **Save Config (WheelFFB.ini)**.
5. *(Optional) SimHub Setup*: Enable **SimHub UDP Telemetry** in `F8 -> HUD & Speedometer` (default port `9999`), open SimHub, select **Forza Horizon 5**, and set its UDP telemetry port to match (`9999`).

---

## Building from Source

Requires Rust (`edition = "2024"`, MSVC target on Windows):

```sh
cargo build --release
```

Output DLL is at `target/release/WheelFFB.dll` — rename to `WheelFFB.asi`.

---

## Credits

- **[@kingdroids66](https://github.com/kingdroids66)** — Map/Pause isolation, live Wheel & FFB toggle, FP auto-center & Center View bind, per-vehicle FP camera presets, and binoculars/steering stability fixes ([#7](https://github.com/gorys4121/Larp-FFB-mod/pull/7)), plus SimHub FH5 UDP telemetry bridge, FFB smoothing, manual ignition/keep-engine-on-exit, D-Pad binding, gamepad filter, Clear All Bindings, Numpad camera hotkeys, single-owner view-mode state machine, and dynamic keyboard hook ([#11](https://github.com/gorys4121/Larp-FFB-mod/pull/11)).
- **[kipavy/gta6-wheel](https://github.com/kipavy/gta6-wheel)** (`GPL-3.0-or-later`) — Research for the exact `vehicle -> drivetrain -> gearbox` ECS link (`comp 0x32`), direct steering hook (`0x0513_5CA0`), vehicle lock/mass offsets, cabin steering wheel animation call site (`0x03D0_0CA0`), freewheel coast-trigger approach, and FFB safety guard concept.
- **[maruyamajin/wheel-bridge](https://github.com/maruyamajin/wheel-bridge)** (`GPL-3.0-or-later`) — MOZA serial shift-LED protocol (crediting Monocoque & Boxflat) and FFB safety guard concept.
- **[jackonick/Manual-6](https://github.com/jackonick/Manual-6)** (`GPL-3.0-or-later`) — Base gearbox hook (`0x0519_9c60`) and transmission offsets.
