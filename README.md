# BLTP-PalmGuard

A lightweight, **universal Windows Precision Touchpad palm-rejection engine, live HID visualizer, and OEM curtain tuner** written in Rust (~690 KB native binary) — works with **Windows 11 Secure Boot enabled** (no custom kernel signing, no test-mode watermark, no anti-cheat conflicts).

---

## Why This Project Exists

Many modern laptops—especially newer gaming and value-flagship machines like the **Lecoo Bellator N176** (and various Honor, Tongfang, Clevo, and OEM-chassis laptops)—ship with **gigantic glass/mylar I2C touchpads** driven by budget controllers such as **Shenzhen BetterLife `BLTP7853` (`ACPI\BLTP7853\1`, `VID_347D`)**.

If you own one of these laptops, you quickly hit a wall of frustration:

1. **Vendor drivers won't install:** Trying to install **Synaptics**, **ELAN**, or **Dell/Alps** touchpad suites (to get old-school PalmCheck or edge-zone sliders) outright fails—those `.inf` packages only match their own Hardware IDs and speak proprietary registers. BetterLife doesn't ship a consumer control panel; it relies strictly on Microsoft's barebones inbox I2C HID Precision Touchpad driver (`hidi2c` + `MTConfig`).
2. **Firmware omits contact geometry:** Dumping the live HID report descriptor of `HID\BLTP7853&Col02` (`UP:000D_U:0005`, 30-byte Report ID `4`) reveals a huge **`124.0 mm × 84.3 mm`** (`3684 × 2176` logical, 5-finger ClickPad) surface—but **no `Width` (`0x48`), no `Height` (`0x49`), and no `Pressure` (`0x30`)**. Windows only gets `(X, Y, ContactID, TipSwitch, Confidence)` and has to blindly trust the firmware's weak 1-bit `Confidence` flag.
3. **OEM left Windows Precision Touchpad tuning completely blank:** `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PrecisionTouchPad` was never configured by the manufacturer—no `SuperCurtain` / `Curtain` palm-exclusion borders and no `SpaceBarOffset` / `HorizontalOffset` were ever set for a pad that stretches right under both palms.
4. **Why not a custom kernel driver (`KMDF`)?** A ring-0 HID upper filter can rewrite each contact's `Confidence` bit before `win32k` sees it, *but* on Windows 11 x64 with **UEFI Secure Boot enabled**, loading any self-signed kernel or UMDF driver requires disabling Secure Boot and enabling `testsigning on`—which breaks kernel anti-cheats (Vanguard, FaceIt, EAC) and adds a Test Mode watermark.

**BLTP-PalmGuard** solves this cleanly with **Secure Boot ON** by combining:
- **Layer 1:** Windows 11's own unconfigured **native OEM Precision Touchpad Curtains** (`HKLM\...\PrecisionTouchPad`) + live Windows 11 24H2 `SPI_SETTOUCHPADPARAMETERS` typing-delay synchronization.
- **Layer 2:** A tiny **Rust Raw-HID palm-rejection engine & live visualizer** that brings Linux `libinput` / Synaptics-style spatial palm zones and smart typing rules to Windows Precision Touchpads.

---

## Who Can Use It?

Although born out of diagnosing the **BetterLife `BLTP7853`**, **BLTP-PalmGuard is universal across almost all modern Windows Precision Touchpads**.

| Setup | Supported? | Notes |
|---|---|---|
| **BetterLife (`BLTP7853`, etc.) I2C Precision Touchpads** | Yes (out of the box) | Defaults tuned directly for giant `124 × 84 mm` pads |
| **Any Windows Precision Touchpad** (ELAN, Synaptics, Goodix, FocalTech, Microsoft, Cirque, etc.) | Yes | Dynamically parses any `0x0D:0x05` HID descriptor (inch or cm units, any logical resolution & slot count); set `device_filter = ""` (default) and adjust `left_mm`/`right_mm` if your pad is smaller |
| **Windows 11 24H2+ (Build 26100+)** | Full support | Includes instant live OS typing-sensitivity sync via `SPI_SETTOUCHPADPARAMETERS` |
| **Windows 10 / Windows 11 < 24H2** | Supported | Core Raw-HID engine, visualizer, and OEM curtains work; OS `AAPThreshold` changes fall back to `HKCU` registry (requires sign-out/reboot) |
| **Legacy non-Precision (PS/2 mouse-mode only) touchpads** | No | Requires a HID Precision Touchpad (`UsagePage 0x0D, Usage 0x05`) |

> **Tip for smaller touchpads:** The default `20–26 mm` side palm zones are sized for a `124 mm`-wide pad. Open `--visualizer` and press `[` / `]` to shrink the side borders live to match your laptop, then press `S` to save to `palmguard.toml`.

---

## How It Works (Two Layers)

### Layer 1 — Native Windows Precision Touchpad OEM Tuning (`HKLM`)
Configures Windows 11's official `PrecisionTouchPad` curtain keys (`SuperCurtainLeft/Right/Top/Bottom`, `CurtainLeft/Right/Top`, `SpaceBarOffset`, `HorizontalOffset`) in himetric units (`100 = 1 mm`). Because this runs natively inside `win32k`, it deadens outer palm edges before gesture recognition while preserving all native 2/3/4-finger gestures and smooth scrolling.

### Layer 2 — Custom Rust Raw-HID PalmGuard Engine (`bltp-palmguard.exe`)
Reads every raw Precision Touchpad contact frame (`WM_INPUT`, `0x0D:0x05`) plus raw keyboard & mouse events in real time, then filters accidental palm input via `WH_MOUSE_LL`:

- **Origin-Locked Edge & Corner Palm Zones:** Contacts starting in the left/right/top/bottom exclusion borders (plus wider palm-heel corner zones) are rejected until liftoff.
- **Two-Tier Smart Typing Lockout + Live Windows AAP Sync:**
  - Automatically sets Windows's blunt built-in `AAPThreshold` to `0` (`Most Sensitive`) via `SPI_SETTOUCHPADPARAMETERS` while running (`manage_windows_aap = true`) so the OS never fights your config.
  - When `[typing] enabled = false` (default in the `Gaming` preset): **zero typing lockout** while edge/corner palm zones stay active.
  - When `[typing] enabled = true`: longer edge cooldown (`650 ms`), fast center recovery (`260 ms`), and ignores pure modifiers (`Ctrl`, `Shift`, `Alt`, `Win`) & navigation keys so **`Ctrl+scroll`** and **`Shift+click`** keep working.
- **Phantom Tap & ClickPad Suppression:** Blocks delayed Windows tap-to-click events for `240 ms` after a rejected palm lifts off, with strict button-up balancing (buttons can never get stuck down).
- **Phantom 2-Finger Scroll Blocking:** If 1 resting palm + 1 valid finger trick Windows PTP into scrolling, blocks the unintended scroll wheel while still allowing cursor movement.
- **Edge Palm-Cluster & Firmware Confidence Latching:** Catches palms split into multiple ghost contacts near an edge, and latches `Confidence = 0` contacts until liftoff.
- **External Mouse Safe:** Tracks external USB/Bluetooth mouse handles via `WM_INPUT` so external mice are never blocked.

---

## Quick Start

### 1. Apply Native Windows PTP OEM Curtain Tuning (One-Time, Admin)
```powershell
.\scripts\apply-oem-ptp-tuning.ps1
```
*(Prompts for UAC elevation, writes `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PrecisionTouchPad`, then **sign out and back in or reboot** so Windows PTP reloads the curtains. Run `.\scripts\revert-oem-ptp-tuning.ps1` at any time to undo.)*

### 2. Launch the Live Touchpad Visualizer & Tuner
```powershell
.\target\release\bltp-palmguard.exe --visualizer
```
Rest your palms on the touchpad to see **exact real-time contact positions (mm)**, the firmware's `FW:0/1` confidence bit, shaded palm zones, live `Win AAP` status, and rejection reasons.

**Live Visualizer Shortcuts:**
| Key | Action |
|---|---|
| `[` / `]` | Shrink / widen Left & Right palm zones (±2 mm) |
| `-` / `=` | Shrink / widen Top spacebar zone (±2 mm) |
| `T` | Toggle Typing Lockout ON / OFF live |
| `1` / `2` / `3` | Switch preset (`Balanced` / `Strict` / `Gaming`) |
| `P` or `Space` | Pause / Resume filtering |
| `S` | Save current settings to `palmguard.toml` |
| `R` | Reset blocked counters |

### 3. Run Silently in System Tray & Enable Auto-Start on Logon
```powershell
.\scripts\install-startup.ps1
```
*(Uninstall autostart anytime with `.\scripts\install-startup.ps1 -Uninstall`.)*

- **Global Emergency Toggle Hotkey:** `Ctrl + Alt + Shift + P` pauses/resumes PalmGuard instantly from anywhere.
- **Tray Icon:** Green = Active, Amber flash = Blocking a palm touch, Gray = Paused. Right-click for Typing Lockout toggle, Presets, Visualizer, `palmguard.toml`, or Exit.
- **Live Config Hot-Reload:** Edit `palmguard.toml` in any editor and save—changes apply automatically within 1 second.

---

## CLI Commands

```powershell
# Run in system tray (default)
.\target\release\bltp-palmguard.exe --tray

# Run with live visualizer window open
.\target\release\bltp-palmguard.exe --visualizer

# Console diagnostic telemetry (add --observe-only to log without blocking)
.\target\release\bltp-palmguard.exe --monitor --observe-only

# Probe detected Precision Touchpads & show Windows PTP registry/AAP status
.\target\release\bltp-palmguard.exe --status

# Instantly change Windows 11 live typing sensitivity (0=no OS typing delay, 3=max)
.\target\release\bltp-palmguard.exe --set-win-aap 0

# Apply or revert HKLM OEM curtains directly (from elevated PowerShell)
.\target\release\bltp-palmguard.exe --apply-oem-tuning
.\target\release\bltp-palmguard.exe --revert-oem-tuning
```

## Building from Source
```powershell
cargo test
cargo build --release
```
