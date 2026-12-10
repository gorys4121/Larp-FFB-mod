# WheelFFB for GTA 6 (`larp` / `ViceHook`)

Standalone DirectInput 8 steering wheel + physics-based Force Feedback `.asi` plugin for GTA 6 running on `larp` (`1.0.2.1` Xbox Series build).

## Features
- **Auto-detects DirectInput Force Feedback wheels** (Logitech Driving Force GT, G25, G27, G29, G920, G923, etc.) + optional **secondary pedals/shifter** (e.g. G25 pedals & sequential shifter alongside a DFGT wheel).
- **Live Physics-Based Force Feedback** (reads `CVehicle` velocity/yaw rate, `CWheel` lateral slip, suspension compression, ground/off-road/water/skid flags):
  - Self-aligning torque & drift counter-steer
  - Understeer grip drop-off & airborne weightlessness
  - Front axle braking load transfer
  - Asymmetric curb/pothole kicks & collision impact yanks
  - Off-road, water, and tire-scrub vibrations
- **Zero-deadzone `ioPad::SetLeftStick` hook** with high-speed steering compensation.

## Installation
1. Copy `WheelFFB.asi` and `WheelFFB.ini` into your `larp_bin\mods\` folder.
2. Launch `larp` with mods enabled (`LARP_NO_MODS` not set).

## Configuration (`WheelFFB.ini`)
- `lock_angle=900` (`90`–`900` degrees)
- `anti_deadzone=0.15` (`0.0`–`0.45`)
- `ffb_gain=1.0` (`0.0`–`1.0`)
- `spring=0.90` (`0.0`–`1.5`, physics SAT strength)
- `damper=0.28` (`0.0`–`1.0`, mechanical rack damping)
- `pedals_as_keys=1` (`1` = sends `W`/`S`/`Space` for gas/brake/handbrake on stock `larp.exe`; set `0` if using `x360ce`/`vJoy`)
- `log=0` (`1` = writes `WheelFFB.log` next to `WheelFFB.asi`)
