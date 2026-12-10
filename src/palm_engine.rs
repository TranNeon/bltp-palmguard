use crate::config::Config;
use crate::hid_ptp::TouchpadFrame;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Center,
    LeftPalm,
    RightPalm,
    TopPalm,
    BottomPalm,
}

impl Zone {
    pub fn is_palm_zone(self) -> bool {
        self != Zone::Center
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    FirmwareConfidence,
    EdgeZone(Zone),
    TypingEdgeLockout,
    TypingCenterLockout,
    PalmCluster,
    EdgeTeleport,
}

impl RejectReason {
    pub fn label(self) -> &'static str {
        match self {
            RejectReason::FirmwareConfidence => "FW Confidence=0",
            RejectReason::EdgeZone(Zone::LeftPalm) => "Left Palm Zone",
            RejectReason::EdgeZone(Zone::RightPalm) => "Right Palm Zone",
            RejectReason::EdgeZone(Zone::TopPalm) => "Top Spacebar Zone",
            RejectReason::EdgeZone(Zone::BottomPalm) => "Bottom Rim Zone",
            RejectReason::EdgeZone(Zone::Center) => "Palm Zone",
            RejectReason::TypingEdgeLockout => "Typing (Edge)",
            RejectReason::TypingCenterLockout => "Typing (Center)",
            RejectReason::PalmCluster => "Palm Cluster",
            RejectReason::EdgeTeleport => "Edge Jump",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactVerdict {
    Valid,
    Rejected(RejectReason),
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TrackedContact {
    pub id: u8,
    pub origin_mm: (f32, f32),
    pub pos_mm: (f32, f32),
    pub trail: Vec<(f32, f32)>,
    pub max_displacement_mm: f32,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub fw_confidence: bool,
    pub fw_confidence_ever_low: bool,
    pub origin_zone: Zone,
    pub verdict: ContactVerdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    Move,
    LeftDown,
    LeftUp,
    RightDown,
    RightUp,
    MiddleDown,
    MiddleUp,
    Wheel,
    HWheel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookAction {
    Allow,
    Block(&'static str),
}

#[derive(Debug, Clone)]
pub struct VisualizerSnapshot {
    pub enabled: bool,
    pub device_name: String,
    pub width_mm: f32,
    pub height_mm: f32,
    pub contacts: Vec<TrackedContact>,
    pub button_down: bool,
    pub typing_edge_remaining_ms: u64,
    pub typing_center_remaining_ms: u64,
    pub external_mouse_active: bool,
    pub blocked_moves: u64,
    pub blocked_clicks: u64,
    pub blocked_scrolls: u64,
    pub total_frames: u64,
    pub last_block_reason: &'static str,
}

pub struct PalmEngine {
    pub config: Config,
    pub width_mm: f32,
    pub height_mm: f32,
    pub device_name: String,

    contacts: HashMap<u8, TrackedContact>,
    held_vkeys: HashSet<u16>,

    last_typing_ms: u64,
    last_frame_ms: u64,
    last_valid_contact_ms: u64,
    last_rejected_liftoff_ms: u64,
    last_external_mouse_ms: u64,
    button_down: bool,

    // Anti-stuck-button state: only swallow UP if we swallowed its DOWN!
    suppressed_left_btn: bool,
    suppressed_right_btn: bool,
    suppressed_middle_btn: bool,

    // Telemetry
    pub blocked_moves: u64,
    pub blocked_clicks: u64,
    pub blocked_scrolls: u64,
    pub total_frames: u64,
    pub last_block_reason: &'static str,
}

impl PalmEngine {
    pub fn new(config: Config) -> Self {
        let w = config.fallback_width_mm;
        let h = config.fallback_height_mm;
        Self {
            config,
            width_mm: w,
            height_mm: h,
            device_name: "Waiting for touchpad input...".to_string(),
            contacts: HashMap::new(),
            held_vkeys: HashSet::new(),
            last_typing_ms: 0,
            last_frame_ms: 0,
            last_valid_contact_ms: 0,
            last_rejected_liftoff_ms: 0,
            last_external_mouse_ms: 0,
            button_down: false,
            suppressed_left_btn: false,
            suppressed_right_btn: false,
            suppressed_middle_btn: false,
            blocked_moves: 0,
            blocked_clicks: 0,
            blocked_scrolls: 0,
            total_frames: 0,
            last_block_reason: "None",
        }
    }

    pub fn set_config(&mut self, config: Config) {
        if !config.typing.enabled {
            self.last_typing_ms = 0;
            self.held_vkeys.clear();
        }
        self.config = config;
    }

    pub fn on_external_mouse_event(&mut self, now_ms: u64) {
        self.last_external_mouse_ms = now_ms;
    }

    pub fn on_key_event(&mut self, vkey: u16, is_key_up: bool, now_ms: u64) {
        if is_key_up {
            self.held_vkeys.remove(&vkey);
            return;
        }
        let was_held = !self.held_vkeys.insert(vkey);
        if !self.config.typing.enabled {
            return;
        }
        if self.config.typing.ignore_held_repeats && was_held {
            return;
        }
        if self.config.typing.ignore_modifiers && is_modifier_vkey(vkey) {
            return;
        }
        if self.config.typing.ignore_navigation_keys && is_navigation_or_fn_vkey(vkey) {
            return;
        }
        self.last_typing_ms = now_ms;
    }

    pub fn classify_zone(&self, x_mm: f32, y_mm: f32, typing_expanded: bool) -> Zone {
        let z = &self.config.zones;
        let extra_t = if typing_expanded { z.typing_extra_mm } else { 0.0 };

        // Corner super-zones in top 30% and bottom 30% where palm heels naturally rest
        let in_corner_band = y_mm < self.height_mm * 0.30 || y_mm > self.height_mm * 0.70;
        let extra_c = if in_corner_band { z.corner_extra_mm } else { 0.0 };

        let left = z.left_mm + extra_t + extra_c;
        let right = z.right_mm + extra_t + extra_c;
        let top = z.top_mm + extra_t * 0.6;
        let bottom = z.bottom_mm;

        if x_mm < left {
            Zone::LeftPalm
        } else if x_mm > self.width_mm - right {
            Zone::RightPalm
        } else if y_mm < top {
            Zone::TopPalm
        } else if y_mm > self.height_mm - bottom {
            Zone::BottomPalm
        } else {
            Zone::Center
        }
    }

    fn typing_age(&self, now_ms: u64) -> u64 {
        if self.last_typing_ms == 0 {
            u64::MAX
        } else {
            now_ms.saturating_sub(self.last_typing_ms)
        }
    }

    pub fn is_in_typing_edge_window(&self, now_ms: u64) -> bool {
        self.config.typing.enabled
            && self.typing_age(now_ms) < self.config.typing.edge_cooldown_ms
    }

    pub fn is_in_typing_center_window(&self, now_ms: u64) -> bool {
        self.config.typing.enabled
            && self.typing_age(now_ms) < self.config.typing.center_cooldown_ms
    }

    pub fn is_in_typing_click_window(&self, now_ms: u64) -> bool {
        self.config.typing.enabled
            && self.typing_age(now_ms) < self.config.typing.click_cooldown_ms
    }

    pub fn on_touchpad_frame(&mut self, frame: &TouchpadFrame, now_ms: u64) {
        self.total_frames += 1;
        self.last_frame_ms = now_ms;
        self.width_mm = frame.width_mm;
        self.height_mm = frame.height_mm;
        if !frame.device_name.is_empty() {
            self.device_name = frame.device_name.clone();
        }
        self.button_down = frame.button_down;

        let typing_edge = self.is_in_typing_edge_window(now_ms);
        let typing_center = self.is_in_typing_center_window(now_ms);

        let mut seen_active: HashSet<u8> = HashSet::new();

        for rc in &frame.contacts {
            if !rc.tip_switch {
                // Explicit liftoff in this frame
                if let Some(old) = self.contacts.remove(&rc.id) {
                    if matches!(old.verdict, ContactVerdict::Rejected(_)) {
                        self.last_rejected_liftoff_ms = now_ms;
                    }
                }
                continue;
            }

            seen_active.insert(rc.id);

            let cur_zone = self.classify_zone(rc.x_mm, rc.y_mm, false);

            if let Some(existing) = self.contacts.get_mut(&rc.id) {
                let dx_prev = rc.x_mm - existing.pos_mm.0;
                let dy_prev = rc.y_mm - existing.pos_mm.1;
                let jump = (dx_prev * dx_prev + dy_prev * dy_prev).sqrt();

                existing.pos_mm = (rc.x_mm, rc.y_mm);
                existing.last_seen_ms = now_ms;
                existing.fw_confidence = rc.confidence;
                if !rc.confidence {
                    existing.fw_confidence_ever_low = true;
                }
                if existing.trail.len() < 40 {
                    existing.trail.push((rc.x_mm, rc.y_mm));
                } else {
                    existing.trail.remove(0);
                    existing.trail.push((rc.x_mm, rc.y_mm));
                }

                let dx0 = rc.x_mm - existing.origin_mm.0;
                let dy0 = rc.y_mm - existing.origin_mm.1;
                let disp = (dx0 * dx0 + dy0 * dy0).sqrt();
                if disp > existing.max_displacement_mm {
                    existing.max_displacement_mm = disp;
                }

                // Rule 1: Latch firmware Confidence=0
                if self.config.heuristics.latch_firmware_confidence
                    && existing.fw_confidence_ever_low
                {
                    existing.verdict = ContactVerdict::Rejected(RejectReason::FirmwareConfidence);
                }

                // Rule: Edge sudden teleport (palm flattening artifact)
                if jump > self.config.heuristics.edge_teleport_mm
                    && (existing.origin_zone.is_palm_zone() || cur_zone.is_palm_zone())
                {
                    existing.verdict = ContactVerdict::Rejected(RejectReason::EdgeTeleport);
                }

                // Optional escape hatch for deliberate swipe far into center when not typing
                let escape_mm = self.config.zones.escape_to_center_mm;
                if escape_mm > 0.0
                    && !typing_edge
                    && matches!(
                        existing.verdict,
                        ContactVerdict::Rejected(RejectReason::EdgeZone(_))
                    )
                    && !existing.fw_confidence_ever_low
                {
                    let z = &self.config.zones;
                    let deep_center = rc.x_mm >= z.left_mm + escape_mm
                        && rc.x_mm <= self.width_mm - z.right_mm - escape_mm
                        && rc.y_mm >= z.top_mm + escape_mm * 0.5
                        && rc.y_mm <= self.height_mm - z.bottom_mm - escape_mm * 0.5;
                    if deep_center {
                        existing.verdict = ContactVerdict::Valid;
                    }
                }
            } else {
                // Brand new touchdown!
                let base_zone = self.classify_zone(rc.x_mm, rc.y_mm, false);
                let expanded_zone = self.classify_zone(rc.x_mm, rc.y_mm, typing_edge);

                let verdict = if self.config.heuristics.latch_firmware_confidence && !rc.confidence
                {
                    ContactVerdict::Rejected(RejectReason::FirmwareConfidence)
                } else if typing_edge && expanded_zone.is_palm_zone() {
                    ContactVerdict::Rejected(RejectReason::TypingEdgeLockout)
                } else if typing_center {
                    ContactVerdict::Rejected(RejectReason::TypingCenterLockout)
                } else if base_zone.is_palm_zone() {
                    ContactVerdict::Rejected(RejectReason::EdgeZone(base_zone))
                } else {
                    ContactVerdict::Valid
                };

                self.contacts.insert(
                    rc.id,
                    TrackedContact {
                        id: rc.id,
                        origin_mm: (rc.x_mm, rc.y_mm),
                        pos_mm: (rc.x_mm, rc.y_mm),
                        trail: vec![(rc.x_mm, rc.y_mm)],
                        max_displacement_mm: 0.0,
                        first_seen_ms: now_ms,
                        last_seen_ms: now_ms,
                        fw_confidence: rc.confidence,
                        fw_confidence_ever_low: !rc.confidence,
                        origin_zone: base_zone,
                        verdict,
                    },
                );
            }
        }

        // Remove contacts that disappeared from a full-frame report without explicit tip=0
        if frame.reported_contact_count == 0
            || (frame.reported_contact_count as usize) == seen_active.len()
        {
            let stale_ids: Vec<u8> = self
                .contacts
                .keys()
                .copied()
                .filter(|id| !seen_active.contains(id))
                .collect();
            for id in stale_ids {
                if let Some(old) = self.contacts.remove(&id) {
                    if matches!(old.verdict, ContactVerdict::Rejected(_)) {
                        self.last_rejected_liftoff_ms = now_ms;
                    }
                }
            }
        }

        // Rule 4: Edge palm cluster propagation (palm split into multiple close contacts)
        let cluster_r = self.config.heuristics.cluster_radius_mm;
        if cluster_r > 0.0 && self.contacts.len() >= 2 {
            let edge_palm_positions: Vec<(f32, f32)> = self
                .contacts
                .values()
                .filter(|c| {
                    matches!(
                        c.verdict,
                        ContactVerdict::Rejected(
                            RejectReason::EdgeZone(_)
                                | RejectReason::TypingEdgeLockout
                                | RejectReason::FirmwareConfidence
                        )
                    )
                })
                .map(|c| c.pos_mm)
                .collect();

            if !edge_palm_positions.is_empty() {
                let r2 = cluster_r * cluster_r;
                for c in self.contacts.values_mut() {
                    if c.verdict == ContactVerdict::Valid {
                        // Only cluster-reject contacts that appeared close in space to an edge palm
                        // and haven't been actively used as a long-running valid finger far away
                        let near_palm = edge_palm_positions.iter().any(|&(px, py)| {
                            let dx = c.pos_mm.0 - px;
                            let dy = c.pos_mm.1 - py;
                            dx * dx + dy * dy <= r2
                        });
                        if near_palm && c.max_displacement_mm < 10.0 {
                            c.verdict = ContactVerdict::Rejected(RejectReason::PalmCluster);
                        }
                    }
                }
            }
        }

        if self
            .contacts
            .values()
            .any(|c| c.verdict == ContactVerdict::Valid)
        {
            self.last_valid_contact_ms = now_ms;
        }
    }

    /// Garbage-collect stale contacts if the touchpad went completely silent (e.g. lid close / sleep).
    pub fn prune_stale(&mut self, now_ms: u64) {
        if !self.contacts.is_empty() && now_ms.saturating_sub(self.last_frame_ms) > 1500 {
            self.contacts.clear();
            self.button_down = false;
        }
    }

    pub fn evaluate_mouse_event(&mut self, kind: MouseEventKind, now_ms: u64) -> HookAction {
        self.prune_stale(now_ms);

        // Always keep button-up pairs balanced even if PalmGuard was just toggled off!
        match kind {
            MouseEventKind::LeftUp if self.suppressed_left_btn => {
                self.suppressed_left_btn = false;
                return HookAction::Block("Balanced LeftUp");
            }
            MouseEventKind::RightUp if self.suppressed_right_btn => {
                self.suppressed_right_btn = false;
                return HookAction::Block("Balanced RightUp");
            }
            MouseEventKind::MiddleUp if self.suppressed_middle_btn => {
                self.suppressed_middle_btn = false;
                return HookAction::Block("Balanced MiddleUp");
            }
            MouseEventKind::LeftUp | MouseEventKind::RightUp | MouseEventKind::MiddleUp => {
                // Never block an UP for a DOWN we allowed!
                return HookAction::Allow;
            }
            _ => {}
        }

        if !self.config.enabled {
            return HookAction::Allow;
        }

        // External USB/BT mouse active recently -> never interfere!
        if self.last_external_mouse_ms > 0
            && now_ms.saturating_sub(self.last_external_mouse_ms)
                < self.config.heuristics.external_mouse_grace_ms
        {
            return HookAction::Allow;
        }

        let valid_count = self
            .contacts
            .values()
            .filter(|c| c.verdict == ContactVerdict::Valid)
            .count();
        let rejected_reason = self.contacts.values().find_map(|c| match c.verdict {
            ContactVerdict::Rejected(r) => Some(r),
            ContactVerdict::Valid => None,
        });
        let rejected_count = self.contacts.len() - valid_count;

        let in_rejected_tap_window = self.last_rejected_liftoff_ms > 0
            && now_ms.saturating_sub(self.last_rejected_liftoff_ms)
                < self.config.heuristics.tap_suppression_window_ms
            && self.last_rejected_liftoff_ms >= self.last_valid_contact_ms;

        let recent_touchpad_activity =
            self.last_frame_ms > 0 && now_ms.saturating_sub(self.last_frame_ms) < 280;

        match kind {
            MouseEventKind::Move => {
                if valid_count == 0 && rejected_count > 0 {
                    let label = rejected_reason.map(|r| r.label()).unwrap_or("Palm");
                    self.blocked_moves += 1;
                    self.last_block_reason = label;
                    return HookAction::Block(label);
                }
                if valid_count == 0
                    && recent_touchpad_activity
                    && self.is_in_typing_center_window(now_ms)
                {
                    self.blocked_moves += 1;
                    self.last_block_reason = "Typing Lockout";
                    return HookAction::Block("Typing Lockout");
                }
                HookAction::Allow
            }
            MouseEventKind::LeftDown | MouseEventKind::RightDown | MouseEventKind::MiddleDown => {
                if !self.config.heuristics.block_palm_clicks {
                    return HookAction::Allow;
                }

                let block_reason: Option<&'static str> = if valid_count == 0 && rejected_count > 0 {
                    Some(rejected_reason.map(|r| r.label()).unwrap_or("Palm Click"))
                } else if valid_count == 0 && in_rejected_tap_window {
                    Some("Palm Tap")
                } else if valid_count == 0
                    && recent_touchpad_activity
                    && self.is_in_typing_click_window(now_ms)
                {
                    Some("Typing Tap/Click")
                } else {
                    None
                };

                if let Some(reason) = block_reason {
                    self.blocked_clicks += 1;
                    self.last_block_reason = reason;
                    match kind {
                        MouseEventKind::LeftDown => self.suppressed_left_btn = true,
                        MouseEventKind::RightDown => self.suppressed_right_btn = true,
                        MouseEventKind::MiddleDown => self.suppressed_middle_btn = true,
                        _ => {}
                    }
                    return HookAction::Block(reason);
                }
                HookAction::Allow
            }
            MouseEventKind::Wheel | MouseEventKind::HWheel => {
                if self.config.heuristics.block_phantom_scroll {
                    // Case 1: Only rejected palms on pad
                    if valid_count == 0 && (rejected_count > 0 || in_rejected_tap_window) {
                        let label = rejected_reason.map(|r| r.label()).unwrap_or("Palm Scroll");
                        self.blocked_scrolls += 1;
                        self.last_block_reason = label;
                        return HookAction::Block(label);
                    }
                    // Case 2: 1 resting palm + 1 valid finger tricked Windows PTP into 2-finger scroll!
                    if valid_count == 1 && rejected_count >= 1 {
                        self.blocked_scrolls += 1;
                        self.last_block_reason = "Palm+Finger Phantom Scroll";
                        return HookAction::Block("Palm+Finger Phantom Scroll");
                    }
                    // Case 3: Typing lockout while touchpad active
                    if valid_count < 2
                        && recent_touchpad_activity
                        && self.is_in_typing_center_window(now_ms)
                    {
                        self.blocked_scrolls += 1;
                        self.last_block_reason = "Typing Scroll";
                        return HookAction::Block("Typing Scroll");
                    }
                }
                HookAction::Allow
            }
            _ => HookAction::Allow,
        }
    }

    pub fn snapshot(&self, now_ms: u64) -> VisualizerSnapshot {
        let typing_age = self.typing_age(now_ms);
        let typing_edge_rem = if self.config.typing.enabled {
            self.config
                .typing
                .edge_cooldown_ms
                .saturating_sub(typing_age)
        } else {
            0
        };
        let typing_center_rem = if self.config.typing.enabled {
            self.config
                .typing
                .center_cooldown_ms
                .saturating_sub(typing_age)
        } else {
            0
        };

        let mut contacts: Vec<TrackedContact> = self.contacts.values().cloned().collect();
        contacts.sort_by_key(|c| c.id);

        VisualizerSnapshot {
            enabled: self.config.enabled,
            device_name: self.device_name.clone(),
            width_mm: self.width_mm,
            height_mm: self.height_mm,
            contacts,
            button_down: self.button_down,
            typing_edge_remaining_ms: typing_edge_rem,
            typing_center_remaining_ms: typing_center_rem,
            external_mouse_active: self.last_external_mouse_ms > 0
                && now_ms.saturating_sub(self.last_external_mouse_ms)
                    < self.config.heuristics.external_mouse_grace_ms,
            blocked_moves: self.blocked_moves,
            blocked_clicks: self.blocked_clicks,
            blocked_scrolls: self.blocked_scrolls,
            total_frames: self.total_frames,
            last_block_reason: self.last_block_reason,
        }
    }
}

fn is_modifier_vkey(vk: u16) -> bool {
    matches!(
        vk,
        0x10..=0x14 // SHIFT, CTRL, ALT, PAUSE, CAPSLOCK
            | 0x5B..=0x5D // LWIN, RWIN, APPS
            | 0x90..=0x91 // NUMLOCK, SCROLLLOCK
            | 0xA0..=0xA5 // L/R SHIFT, CTRL, MENU
    )
}

fn is_navigation_or_fn_vkey(vk: u16) -> bool {
    matches!(
        vk,
        0x1B          // ESC
            | 0x21..=0x28 // PGUP, PGDN, END, HOME, LEFT, UP, RIGHT, DOWN
            | 0x2C..=0x2E // PRTSCR, INS, DEL
            | 0x70..=0x87 // F1..F24
            | 0xA6..=0xB7 // Browser/Media/Volume keys
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hid_ptp::RawContact;

    fn make_frame(contacts: Vec<(u8, f32, f32, bool, bool)>) -> TouchpadFrame {
        let count = contacts.len() as u8;
        TouchpadFrame {
            device_name: "BLTP7853".into(),
            width_mm: 124.0,
            height_mm: 84.3,
            scan_time: 100,
            reported_contact_count: count,
            button_down: false,
            contacts: contacts
                .into_iter()
                .map(|(id, x, y, tip, conf)| RawContact {
                    id,
                    x_logical: (x / 124.0 * 3684.0) as i32,
                    y_logical: (y / 84.3 * 2176.0) as i32,
                    x_mm: x,
                    y_mm: y,
                    tip_switch: tip,
                    confidence: conf,
                    width: None,
                    height: None,
                })
                .collect(),
        }
    }

    #[test]
    fn rejects_left_edge_palm_and_its_tap_after_liftoff() {
        let mut engine = PalmEngine::new(Config::default());
        // Palm lands at x=12mm, y=50mm (inside 22mm left palm zone)
        engine.on_touchpad_frame(&make_frame(vec![(0, 12.0, 50.0, true, true)]), 1000);
        assert!(matches!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 1005),
            HookAction::Block(_)
        ));
        // Palm lifts off
        engine.on_touchpad_frame(&make_frame(vec![(0, 12.0, 50.0, false, true)]), 1040);
        // Delayed Windows tap-to-click arrives 60ms after liftoff -> MUST be blocked!
        assert!(matches!(
            engine.evaluate_mouse_event(MouseEventKind::LeftDown, 1100),
            HookAction::Block(_)
        ));
        assert!(matches!(
            engine.evaluate_mouse_event(MouseEventKind::LeftUp, 1110),
            HookAction::Block(_)
        ));
    }

    #[test]
    fn allows_valid_center_finger_and_never_sticks_buttons() {
        let mut engine = PalmEngine::new(Config::default());
        // Center finger at x=62mm, y=42mm
        engine.on_touchpad_frame(&make_frame(vec![(0, 62.0, 42.0, true, true)]), 2000);
        assert_eq!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 2005),
            HookAction::Allow
        );
        assert_eq!(
            engine.evaluate_mouse_event(MouseEventKind::LeftDown, 2010),
            HookAction::Allow
        );
        // Even if typing starts mid-drag, LeftUp must ALWAYS pass through!
        engine.on_key_event(0x41, false, 2020);
        assert_eq!(
            engine.evaluate_mouse_event(MouseEventKind::LeftUp, 2025),
            HookAction::Allow
        );
    }

    #[test]
    fn blocks_phantom_scroll_when_palm_and_one_finger_touch_together() {
        let mut engine = PalmEngine::new(Config::default());
        // Contact 0 = resting left palm (10, 60), Contact 1 = valid center finger (62, 42)
        engine.on_touchpad_frame(
            &make_frame(vec![
                (0, 10.0, 60.0, true, true),
                (1, 62.0, 42.0, true, true),
            ]),
            3000,
        );
        // Cursor move with valid finger is allowed
        assert_eq!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 3005),
            HookAction::Allow
        );
        // Phantom 2-finger scroll triggered by palm+finger is BLOCKED!
        assert!(matches!(
            engine.evaluate_mouse_event(MouseEventKind::Wheel, 3006),
            HookAction::Block(_)
        ));
    }

    #[test]
    fn modifier_keys_do_not_trigger_typing_lockout() {
        let mut engine = PalmEngine::new(Config::default());
        // Press LCtrl (0xA2)
        engine.on_key_event(0xA2, false, 4000);
        // Touch center right away -> allowed (so Ctrl+scroll works!)
        engine.on_touchpad_frame(&make_frame(vec![(0, 62.0, 42.0, true, true)]), 4010);
        assert_eq!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 4015),
            HookAction::Allow
        );
        // Now press 'A' (0x41) -> typing lockout engages
        engine.on_key_event(0x41, false, 4100);
        engine.on_touchpad_frame(&make_frame(vec![(1, 62.0, 42.0, true, true)]), 4120);
        assert!(matches!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 4125),
            HookAction::Block(_)
        ));
    }

    #[test]
    fn external_mouse_is_never_blocked() {
        let mut engine = PalmEngine::new(Config::default());
        // Resting palm on touchpad
        engine.on_touchpad_frame(&make_frame(vec![(0, 8.0, 65.0, true, true)]), 5000);
        // External mouse moves
        engine.on_external_mouse_event(5010);
        assert_eq!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 5020),
            HookAction::Allow
        );
    }

    #[test]
    fn latches_firmware_confidence_zero() {
        let mut engine = PalmEngine::new(Config::default());
        // Firmware marks contact as Confidence=0 once
        engine.on_touchpad_frame(&make_frame(vec![(0, 60.0, 42.0, true, false)]), 6000);
        // Firmware flickers back to Confidence=1 on next frame
        engine.on_touchpad_frame(&make_frame(vec![(0, 61.0, 42.0, true, true)]), 6010);
        assert!(matches!(
            engine.evaluate_mouse_event(MouseEventKind::Move, 6015),
            HookAction::Block(_)
        ));
    }
}
