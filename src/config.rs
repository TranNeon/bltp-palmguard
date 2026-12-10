use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Balanced,
    Strict,
    Gaming,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PalmZonesConfig {
    /// Left palm exclusion margin in millimeters (BLTP7853 width is 124.0 mm)
    pub left_mm: f32,
    /// Right palm exclusion margin in millimeters
    pub right_mm: f32,
    /// Top palm exclusion margin in millimeters (right below spacebar; pad height is 84.3 mm)
    pub top_mm: f32,
    /// Bottom exclusion margin in millimeters (keep small so bottom clickpad stays usable)
    pub bottom_mm: f32,
    /// Extra horizontal palm-heel margin added in the lower/upper 30% corner zones (mm)
    pub corner_extra_mm: f32,
    /// Extra margin temporarily added to left/right/top during active typing (mm)
    pub typing_extra_mm: f32,
    /// If > 0, an edge-originated contact can escape rejection by sliding this far into
    /// the center zone while NOT typing. Set to 0.0 to strictly keep palm-origin contacts blocked.
    pub escape_to_center_mm: f32,
}

impl Default for PalmZonesConfig {
    fn default() -> Self {
        Self {
            left_mm: 22.0,
            right_mm: 22.0,
            top_mm: 10.0,
            bottom_mm: 5.0,
            corner_extra_mm: 7.0,
            typing_extra_mm: 10.0,
            escape_to_center_mm: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TypingConfig {
    /// Enable keyboard-aware palm lockout
    pub enabled: bool,
    /// Automatically set Windows's own built-in typing delay (AAPThreshold) to 0 (Most Sensitive)
    /// while PalmGuard runs so OS typing lockout never overrides `[typing]` settings.
    pub manage_windows_aap: bool,
    /// Cooldown (ms) after typing during which touches in palm/curtain zones are blocked
    pub edge_cooldown_ms: u64,
    /// Cooldown (ms) after typing during which touches in the center zone are blocked
    pub center_cooldown_ms: u64,
    /// Cooldown (ms) after typing during which accidental taps/clicks are blocked
    pub click_cooldown_ms: u64,
    /// Ignore pure modifier keys (Ctrl, Shift, Alt, Win) so Ctrl+scroll / Shift+click works
    pub ignore_modifiers: bool,
    /// Ignore navigation & function keys (Arrows, PgUp/Dn, Home/End, F1-F12)
    pub ignore_navigation_keys: bool,
    /// Ignore held-down key auto-repeats (helpful for WASD gaming while using touchpad)
    pub ignore_held_repeats: bool,
}

impl Default for TypingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            manage_windows_aap: true,
            edge_cooldown_ms: 650,
            center_cooldown_ms: 260,
            click_cooldown_ms: 380,
            ignore_modifiers: true,
            ignore_navigation_keys: true,
            ignore_held_repeats: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HeuristicsConfig {
    /// Permanently reject a contact until liftoff if firmware Confidence bit ever drops to 0
    pub latch_firmware_confidence: bool,
    /// Reject contacts that cluster near an edge-zone contact within this radius (mm)
    /// (catches cheap capacitive controllers splitting one palm into 2-3 ghost contacts)
    pub cluster_radius_mm: f32,
    /// Suppress accidental tap-to-click for this long (ms) after a rejected palm lifts off
    pub tap_suppression_window_ms: u64,
    /// Block synthesized 2-finger scroll wheels when fewer than 2 VALID contacts exist
    /// (prevents 1 resting palm + 1 finger from triggering accidental scrolling)
    pub block_phantom_scroll: bool,
    /// Block physical clickpad clicks if all contacts on the pad are rejected palms
    pub block_palm_clicks: bool,
    /// Grace window (ms) to treat an external USB/BT mouse as active so it is never blocked
    pub external_mouse_grace_ms: u64,
    /// Reject sudden single-frame coordinate teleports larger than this (mm) in edge zones
    pub edge_teleport_mm: f32,
}

impl Default for HeuristicsConfig {
    fn default() -> Self {
        Self {
            latch_firmware_confidence: true,
            cluster_radius_mm: 34.0,
            tap_suppression_window_ms: 240,
            block_phantom_scroll: true,
            block_palm_clicks: true,
            external_mouse_grace_ms: 220,
            edge_teleport_mm: 26.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OemPtpTuningConfig {
    /// Native Windows HKLM PrecisionTouchPad curtain margins (mm -> converted to himetric = mm * 100)
    pub super_curtain_left_mm: f32,
    pub super_curtain_right_mm: f32,
    pub super_curtain_top_mm: f32,
    pub super_curtain_bottom_mm: f32,
    pub curtain_left_mm: f32,
    pub curtain_right_mm: f32,
    pub curtain_top_mm: f32,
    /// Physical distance from bottom of spacebar to top of touchpad (mm)
    pub space_bar_offset_mm: f32,
    /// Horizontal offset of touchpad center relative to spacebar center (mm, 0 = centered)
    pub horizontal_offset_mm: f32,
    /// HKCU PrecisionTouchPad AAPThreshold (0=most sensitive, 1=high, 2=medium, 3=low/strongest AAP)
    pub aap_threshold: u32,
}

impl Default for OemPtpTuningConfig {
    fn default() -> Self {
        Self {
            super_curtain_left_mm: 16.0,
            super_curtain_right_mm: 16.0,
            super_curtain_top_mm: 8.0,
            super_curtain_bottom_mm: 4.0,
            curtain_left_mm: 24.0,
            curtain_right_mm: 24.0,
            curtain_top_mm: 14.0,
            space_bar_offset_mm: 10.0,
            horizontal_offset_mm: 0.0,
            aap_threshold: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub preset: Preset,
    /// Start enabled on launch
    pub enabled: bool,
    /// Optional substring filter to match touchpad device path (default matches BLTP7853; empty = any PTP)
    pub device_filter: String,
    /// Fallback touchpad dimensions in mm if HID descriptor lacks physical units
    pub fallback_width_mm: f32,
    pub fallback_height_mm: f32,
    pub zones: PalmZonesConfig,
    pub typing: TypingConfig,
    pub heuristics: HeuristicsConfig,
    pub oem_ptp: OemPtpTuningConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self::from_preset(Preset::Balanced)
    }
}

impl Config {
    pub fn from_preset(preset: Preset) -> Self {
        let mut cfg = Self {
            preset,
            enabled: true,
            device_filter: String::new(), // Accept any PTP (auto-detects BLTP7853 and reads its exact dimensions)
            fallback_width_mm: 124.0,
            fallback_height_mm: 84.3,
            zones: PalmZonesConfig::default(),
            typing: TypingConfig::default(),
            heuristics: HeuristicsConfig::default(),
            oem_ptp: OemPtpTuningConfig::default(),
        };

        match preset {
            Preset::Balanced => {}
            Preset::Strict => {
                cfg.zones.left_mm = 26.0;
                cfg.zones.right_mm = 26.0;
                cfg.zones.top_mm = 13.0;
                cfg.zones.bottom_mm = 7.0;
                cfg.zones.corner_extra_mm = 9.0;
                cfg.zones.typing_extra_mm = 14.0;
                cfg.zones.escape_to_center_mm = 0.0;
                cfg.typing.edge_cooldown_ms = 900;
                cfg.typing.center_cooldown_ms = 420;
                cfg.typing.click_cooldown_ms = 550;
                cfg.heuristics.cluster_radius_mm = 40.0;
                cfg.heuristics.tap_suppression_window_ms = 300;
            }
            Preset::Gaming => {
                cfg.zones.left_mm = 20.0;
                cfg.zones.right_mm = 20.0;
                cfg.zones.top_mm = 8.0;
                cfg.zones.bottom_mm = 4.0;
                cfg.zones.corner_extra_mm = 5.0;
                cfg.zones.typing_extra_mm = 6.0;
                cfg.zones.escape_to_center_mm = 16.0;
                cfg.typing.enabled = false;
                cfg.typing.edge_cooldown_ms = 320;
                cfg.typing.center_cooldown_ms = 80;
                cfg.typing.click_cooldown_ms = 120;
                cfg.typing.ignore_held_repeats = true;
            }
            Preset::Custom => {}
        }

        cfg
    }

    pub fn apply_preset(&mut self, preset: Preset) {
        let keep_filter = self.device_filter.clone();
        let keep_oem = self.oem_ptp.clone();
        *self = Self::from_preset(preset);
        self.device_filter = keep_filter;
        self.oem_ptp = keep_oem;
    }

    pub fn default_path() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let beside_exe = dir.join("palmguard.toml");
                if beside_exe.exists() {
                    return beside_exe;
                }
            }
        }
        let cwd_path = PathBuf::from("palmguard.toml");
        if cwd_path.exists() {
            return cwd_path;
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return dir.join("palmguard.toml");
            }
        }
        cwd_path
    }

    pub fn load_or_create(path: &Path) -> Self {
        if let Ok(text) = fs::read_to_string(path) {
            match toml::from_str::<Config>(&text) {
                Ok(cfg) => return cfg,
                Err(e) => {
                    eprintln!("Warning: failed to parse {}: {e}; using defaults", path.display());
                }
            }
        }
        let cfg = Self::default();
        let _ = cfg.save(path);
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let body = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let header = "# BLTP-PalmGuard configuration (BetterLife BLTP7853 / Windows Precision Touchpad)\n\
                      # Edit and save this file — PalmGuard reloads changes automatically.\n\
                      # All zone dimensions are in millimeters (BLTP7853 physical size: 124.0 x 84.3 mm).\n\n";
        fs::write(path, format!("{header}{body}"))
    }
}
