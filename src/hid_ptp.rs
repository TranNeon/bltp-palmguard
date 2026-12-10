use std::collections::HashMap;
use std::ffi::c_void;
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_BUTTON_CAPS, HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS,
    HidP_GetButtonCaps, HidP_GetCaps, HidP_GetUsageValue, HidP_GetUsages, HidP_GetValueCaps,
    HidP_Input, PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICENAME,
    RIDI_PREPARSEDDATA, RIM_TYPEHID,
};

const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
const USAGE_PAGE_BUTTON: u16 = 0x09;
const USAGE_PAGE_DIGITIZER: u16 = 0x0D;

const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;
const USAGE_TOUCHPAD: u16 = 0x05;
const USAGE_TIP_SWITCH: u16 = 0x42;
const USAGE_CONFIDENCE: u16 = 0x47;
const USAGE_WIDTH: u16 = 0x48;
const USAGE_HEIGHT: u16 = 0x49;
const USAGE_CONTACT_ID: u16 = 0x51;
const USAGE_CONTACT_COUNT: u16 = 0x54;
const USAGE_SCAN_TIME: u16 = 0x56;
const USAGE_BUTTON_1: u16 = 0x01;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct RawContact {
    pub id: u8,
    pub x_logical: i32,
    pub y_logical: i32,
    pub x_mm: f32,
    pub y_mm: f32,
    pub tip_switch: bool,
    pub confidence: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TouchpadFrame {
    pub device_name: String,
    pub width_mm: f32,
    pub height_mm: f32,
    pub scan_time: u32,
    pub reported_contact_count: u8,
    pub button_down: bool,
    pub contacts: Vec<RawContact>,
}

#[derive(Debug, Clone)]
struct AxisBounds {
    log_min: i32,
    log_max: i32,
    phys_mm: f32,
}

impl AxisBounds {
    fn to_mm(&self, value: i32) -> f32 {
        let span = (self.log_max - self.log_min).max(1) as f32;
        let norm = ((value - self.log_min) as f32 / span).clamp(0.0, 1.0);
        norm * self.phys_mm
    }
}

pub struct ParsedTouchpadDevice {
    pub device_name: String,
    preparsed: Vec<u8>,
    finger_links: Vec<u16>,
    x_axis: AxisBounds,
    y_axis: AxisBounds,
    has_width: bool,
    has_height: bool,
    has_button1: bool,
    has_scan_time: bool,
    has_contact_count: bool,
}

impl ParsedTouchpadDevice {
    pub fn from_raw_handle(
        hdevice: HANDLE,
        fallback_width_mm: f32,
        fallback_height_mm: f32,
    ) -> Option<Self> {
        let device_name = query_device_name(hdevice).unwrap_or_default();

        let mut pp_size: u32 = 0;
        let res = unsafe {
            GetRawInputDeviceInfoW(
                hdevice,
                RIDI_PREPARSEDDATA,
                std::ptr::null_mut(),
                &mut pp_size,
            )
        };
        if res == u32::MAX || pp_size == 0 {
            return None;
        }

        let mut preparsed = vec![0u8; pp_size as usize];
        let res2 = unsafe {
            GetRawInputDeviceInfoW(
                hdevice,
                RIDI_PREPARSEDDATA,
                preparsed.as_mut_ptr() as *mut c_void,
                &mut pp_size,
            )
        };
        if res2 == u32::MAX {
            return None;
        }

        let pp = preparsed.as_mut_ptr() as PHIDP_PREPARSED_DATA;
        let mut caps: HIDP_CAPS = unsafe { std::mem::zeroed() };
        let st = unsafe { HidP_GetCaps(pp, &mut caps) };
        if st != HIDP_STATUS_SUCCESS {
            return None;
        }
        if caps.UsagePage != USAGE_PAGE_DIGITIZER || caps.Usage != USAGE_TOUCHPAD {
            return None;
        }

        let mut val_count = caps.NumberInputValueCaps;
        let mut val_caps: Vec<HIDP_VALUE_CAPS> =
            vec![unsafe { std::mem::zeroed() }; val_count as usize];
        if val_count > 0 {
            let st_v = unsafe {
                HidP_GetValueCaps(HidP_Input, val_caps.as_mut_ptr(), &mut val_count, pp)
            };
            if st_v != HIDP_STATUS_SUCCESS {
                val_caps.clear();
            } else {
                val_caps.truncate(val_count as usize);
            }
        }

        let mut btn_count = caps.NumberInputButtonCaps;
        let mut btn_caps: Vec<HIDP_BUTTON_CAPS> =
            vec![unsafe { std::mem::zeroed() }; btn_count as usize];
        if btn_count > 0 {
            let st_b = unsafe {
                HidP_GetButtonCaps(HidP_Input, btn_caps.as_mut_ptr(), &mut btn_count, pp)
            };
            if st_b != HIDP_STATUS_SUCCESS {
                btn_caps.clear();
            } else {
                btn_caps.truncate(btn_count as usize);
            }
        }

        let mut finger_links: Vec<u16> = Vec::new();
        let mut x_axis = AxisBounds {
            log_min: 0,
            log_max: 3684,
            phys_mm: fallback_width_mm,
        };
        let mut y_axis = AxisBounds {
            log_min: 0,
            log_max: 2176,
            phys_mm: fallback_height_mm,
        };
        let mut got_x = false;
        let mut got_y = false;
        let mut has_width = false;
        let mut has_height = false;
        let mut has_scan_time = false;
        let mut has_contact_count = false;

        for vc in &val_caps {
            if vc.IsRange != 0 {
                continue;
            }
            let usage = unsafe { vc.Anonymous.NotRange.Usage };
            if vc.LinkCollection > 0
                && vc.UsagePage == USAGE_PAGE_DIGITIZER
                && usage == USAGE_CONTACT_ID
                && !finger_links.contains(&vc.LinkCollection)
            {
                finger_links.push(vc.LinkCollection);
            }

            if vc.UsagePage == USAGE_PAGE_GENERIC_DESKTOP && usage == USAGE_X && !got_x {
                got_x = true;
                let phys_mm = decode_physical_mm(
                    vc.PhysicalMin,
                    vc.PhysicalMax,
                    vc.Units,
                    vc.UnitsExp,
                )
                .unwrap_or(fallback_width_mm);
                x_axis = AxisBounds {
                    log_min: vc.LogicalMin,
                    log_max: vc.LogicalMax,
                    phys_mm,
                };
            } else if vc.UsagePage == USAGE_PAGE_GENERIC_DESKTOP && usage == USAGE_Y && !got_y {
                got_y = true;
                let phys_mm = decode_physical_mm(
                    vc.PhysicalMin,
                    vc.PhysicalMax,
                    vc.Units,
                    vc.UnitsExp,
                )
                .unwrap_or(fallback_height_mm);
                y_axis = AxisBounds {
                    log_min: vc.LogicalMin,
                    log_max: vc.LogicalMax,
                    phys_mm,
                };
            } else if vc.UsagePage == USAGE_PAGE_DIGITIZER && usage == USAGE_WIDTH {
                has_width = true;
            } else if vc.UsagePage == USAGE_PAGE_DIGITIZER && usage == USAGE_HEIGHT {
                has_height = true;
            } else if vc.UsagePage == USAGE_PAGE_DIGITIZER && usage == USAGE_SCAN_TIME {
                has_scan_time = true;
            } else if vc.UsagePage == USAGE_PAGE_DIGITIZER && usage == USAGE_CONTACT_COUNT {
                has_contact_count = true;
            }
        }

        finger_links.sort_unstable();

        let has_button1 = btn_caps.iter().any(|bc| {
            bc.UsagePage == USAGE_PAGE_BUTTON
                && bc.LinkCollection == 0
                && if bc.IsRange != 0 {
                    let r = unsafe { bc.Anonymous.Range };
                    USAGE_BUTTON_1 >= r.UsageMin && USAGE_BUTTON_1 <= r.UsageMax
                } else {
                    unsafe { bc.Anonymous.NotRange.Usage == USAGE_BUTTON_1 }
                }
        });

        Some(Self {
            device_name,
            preparsed,
            finger_links,
            x_axis,
            y_axis,
            has_width,
            has_height,
            has_button1,
            has_scan_time,
            has_contact_count,
        })
    }

    pub fn dimensions_mm(&self) -> (f32, f32) {
        (self.x_axis.phys_mm, self.y_axis.phys_mm)
    }

    pub fn summary(&self) -> String {
        format!(
            "{}\n    Physical: {:.1} x {:.1} mm | Logical: [{}..{}] x [{}..{}] | Slots: {} | Width/Height: {}/{} | ClickPad Btn: {}",
            self.device_name,
            self.x_axis.phys_mm,
            self.y_axis.phys_mm,
            self.x_axis.log_min,
            self.x_axis.log_max,
            self.y_axis.log_min,
            self.y_axis.log_max,
            self.finger_links.len(),
            self.has_width,
            self.has_height,
            self.has_button1
        )
    }

    pub fn parse_report(&self, report: &[u8]) -> Option<TouchpadFrame> {
        if report.is_empty() {
            return None;
        }
        let pp = self.preparsed.as_ptr() as PHIDP_PREPARSED_DATA;
        let rep_ptr = report.as_ptr();
        let rep_len = report.len() as u32;

        let scan_time = if self.has_scan_time {
            let mut v = 0u32;
            let st = unsafe {
                HidP_GetUsageValue(
                    HidP_Input,
                    USAGE_PAGE_DIGITIZER,
                    0,
                    USAGE_SCAN_TIME,
                    &mut v,
                    pp,
                    rep_ptr,
                    rep_len,
                )
            };
            if st == HIDP_STATUS_SUCCESS { v } else { 0 }
        } else {
            0
        };

        let reported_contact_count = if self.has_contact_count {
            let mut v = 0u32;
            let st = unsafe {
                HidP_GetUsageValue(
                    HidP_Input,
                    USAGE_PAGE_DIGITIZER,
                    0,
                    USAGE_CONTACT_COUNT,
                    &mut v,
                    pp,
                    rep_ptr,
                    rep_len,
                )
            };
            if st == HIDP_STATUS_SUCCESS { v as u8 } else { 0 }
        } else {
            0
        };

        let button_down = if self.has_button1 {
            let mut usages = [0u16; 8];
            let mut len = usages.len() as u32;
            let st = unsafe {
                HidP_GetUsages(
                    HidP_Input,
                    USAGE_PAGE_BUTTON,
                    0,
                    usages.as_mut_ptr(),
                    &mut len,
                    pp,
                    rep_ptr as *mut u8,
                    rep_len,
                )
            };
            st == HIDP_STATUS_SUCCESS && usages[..len as usize].contains(&USAGE_BUTTON_1)
        } else {
            false
        };

        let mut contacts = Vec::with_capacity(self.finger_links.len());
        let max_slots = if reported_contact_count > 0 {
            (reported_contact_count as usize).min(self.finger_links.len())
        } else {
            self.finger_links.len()
        };

        for &link in self.finger_links.iter().take(max_slots) {
            let mut btn_usages = [0u16; 16];
            let mut btn_len = btn_usages.len() as u32;
            let st_b = unsafe {
                HidP_GetUsages(
                    HidP_Input,
                    USAGE_PAGE_DIGITIZER,
                    link,
                    btn_usages.as_mut_ptr(),
                    &mut btn_len,
                    pp,
                    rep_ptr as *mut u8,
                    rep_len,
                )
            };
            let active_btns = if st_b == HIDP_STATUS_SUCCESS {
                &btn_usages[..btn_len as usize]
            } else {
                &[]
            };

            let tip_switch = active_btns.contains(&USAGE_TIP_SWITCH);
            let confidence = active_btns.contains(&USAGE_CONFIDENCE);

            let mut cid = 0u32;
            let mut x_raw = 0u32;
            let mut y_raw = 0u32;
            let st_id = unsafe {
                HidP_GetUsageValue(
                    HidP_Input,
                    USAGE_PAGE_DIGITIZER,
                    link,
                    USAGE_CONTACT_ID,
                    &mut cid,
                    pp,
                    rep_ptr,
                    rep_len,
                )
            };
            let st_x = unsafe {
                HidP_GetUsageValue(
                    HidP_Input,
                    USAGE_PAGE_GENERIC_DESKTOP,
                    link,
                    USAGE_X,
                    &mut x_raw,
                    pp,
                    rep_ptr,
                    rep_len,
                )
            };
            let st_y = unsafe {
                HidP_GetUsageValue(
                    HidP_Input,
                    USAGE_PAGE_GENERIC_DESKTOP,
                    link,
                    USAGE_Y,
                    &mut y_raw,
                    pp,
                    rep_ptr,
                    rep_len,
                )
            };

            if st_id != HIDP_STATUS_SUCCESS
                || st_x != HIDP_STATUS_SUCCESS
                || st_y != HIDP_STATUS_SUCCESS
            {
                continue;
            }

            // Only emit slots that are touching or reported in a non-zero contact frame
            if !tip_switch && reported_contact_count == 0 {
                continue;
            }

            let width = if self.has_width {
                let mut v = 0u32;
                let st = unsafe {
                    HidP_GetUsageValue(
                        HidP_Input,
                        USAGE_PAGE_DIGITIZER,
                        link,
                        USAGE_WIDTH,
                        &mut v,
                        pp,
                        rep_ptr,
                        rep_len,
                    )
                };
                (st == HIDP_STATUS_SUCCESS).then_some(v)
            } else {
                None
            };

            let height = if self.has_height {
                let mut v = 0u32;
                let st = unsafe {
                    HidP_GetUsageValue(
                        HidP_Input,
                        USAGE_PAGE_DIGITIZER,
                        link,
                        USAGE_HEIGHT,
                        &mut v,
                        pp,
                        rep_ptr,
                        rep_len,
                    )
                };
                (st == HIDP_STATUS_SUCCESS).then_some(v)
            } else {
                None
            };

            let x_logical = x_raw as i32;
            let y_logical = y_raw as i32;

            contacts.push(RawContact {
                id: cid as u8,
                x_logical,
                y_logical,
                x_mm: self.x_axis.to_mm(x_logical),
                y_mm: self.y_axis.to_mm(y_logical),
                tip_switch,
                confidence,
                width,
                height,
            });
        }

        Some(TouchpadFrame {
            device_name: self.device_name.clone(),
            width_mm: self.x_axis.phys_mm,
            height_mm: self.y_axis.phys_mm,
            scan_time,
            reported_contact_count,
            button_down,
            contacts,
        })
    }
}

/// Decodes HID Unit + UnitExponent physical span into millimeters.
/// Supports SI Linear (cm, 0x11) and English Linear (inch, 0x13, used by BLTP7853!).
pub fn decode_physical_mm(
    phys_min: i32,
    phys_max: i32,
    units: u32,
    units_exp: u32,
) -> Option<f32> {
    let span = phys_max - phys_min;
    if span <= 0 {
        return None;
    }

    // 4-bit signed two's complement exponent per USB HID 1.11 spec
    let raw_nibble = (units_exp & 0x0F) as i32;
    let exp = if raw_nibble >= 8 {
        raw_nibble - 16
    } else {
        raw_nibble
    };
    let scale = 10.0f32.powi(exp);

    let system = units & 0x0F;
    let length_nibble = (units >> 4) & 0x0F;
    if length_nibble != 1 {
        return None;
    }

    let mm = match system {
        1 => (span as f32) * scale * 10.0,   // SI Linear: cm -> mm
        3 => (span as f32) * scale * 25.4,   // English Linear: inch -> mm
        _ => return None,
    };

    if (20.0..=300.0).contains(&mm) {
        Some(mm)
    } else {
        None
    }
}

pub fn enumerate_touchpads(
    fallback_width_mm: f32,
    fallback_height_mm: f32,
) -> Vec<ParsedTouchpadDevice> {
    let mut num: u32 = 0;
    let elem_sz = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
    let r = unsafe { GetRawInputDeviceList(std::ptr::null_mut(), &mut num, elem_sz) };
    if r == u32::MAX || num == 0 {
        return Vec::new();
    }
    let mut list: Vec<RAWINPUTDEVICELIST> = vec![unsafe { std::mem::zeroed() }; num as usize];
    let r2 = unsafe { GetRawInputDeviceList(list.as_mut_ptr(), &mut num, elem_sz) };
    if r2 == u32::MAX {
        return Vec::new();
    }
    list.truncate(r2 as usize);

    let mut out = Vec::new();
    for item in list {
        if item.dwType == RIM_TYPEHID {
            if let Some(tp) =
                ParsedTouchpadDevice::from_raw_handle(item.hDevice, fallback_width_mm, fallback_height_mm)
            {
                out.push(tp);
            }
        }
    }
    out
}

pub fn query_device_name(hdevice: HANDLE) -> Option<String> {
    if hdevice.is_null() {
        return None;
    }
    let mut len: u32 = 0;
    let r1 = unsafe {
        GetRawInputDeviceInfoW(hdevice, RIDI_DEVICENAME, std::ptr::null_mut(), &mut len)
    };
    if r1 == u32::MAX || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    let r2 = unsafe {
        GetRawInputDeviceInfoW(
            hdevice,
            RIDI_DEVICENAME,
            buf.as_mut_ptr() as *mut c_void,
            &mut len,
        )
    };
    if r2 == u32::MAX {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

pub struct HidDeviceCache {
    touchpads: HashMap<isize, Option<ParsedTouchpadDevice>>,
    mouse_is_touchpad: HashMap<isize, bool>,
    device_filter_upper: String,
    fallback_width_mm: f32,
    fallback_height_mm: f32,
}

impl HidDeviceCache {
    pub fn new(device_filter: &str, fallback_width_mm: f32, fallback_height_mm: f32) -> Self {
        Self {
            touchpads: HashMap::new(),
            mouse_is_touchpad: HashMap::new(),
            device_filter_upper: device_filter.to_ascii_uppercase(),
            fallback_width_mm,
            fallback_height_mm,
        }
    }

    pub fn update_config(
        &mut self,
        device_filter: &str,
        fallback_width_mm: f32,
        fallback_height_mm: f32,
    ) {
        let up = device_filter.to_ascii_uppercase();
        if up != self.device_filter_upper {
            self.device_filter_upper = up;
            self.touchpads.clear();
        }
        self.fallback_width_mm = fallback_width_mm;
        self.fallback_height_mm = fallback_height_mm;
    }

    pub fn get_touchpad(&mut self, hdevice: HANDLE) -> Option<&ParsedTouchpadDevice> {
        let key = hdevice as isize;
        let filter = self.device_filter_upper.clone();
        let fw = self.fallback_width_mm;
        let fh = self.fallback_height_mm;

        self.touchpads
            .entry(key)
            .or_insert_with(|| {
                let parsed = ParsedTouchpadDevice::from_raw_handle(hdevice, fw, fh)?;
                if !filter.is_empty()
                    && !parsed.device_name.to_ascii_uppercase().contains(&filter)
                {
                    return None;
                }
                Some(parsed)
            })
            .as_ref()
    }

    /// Returns true if a RIM_TYPEMOUSE device handle belongs to an EXTERNAL mouse (not BLTP/touchpad).
    pub fn is_external_mouse(&mut self, hdevice: HANDLE) -> bool {
        if hdevice.is_null() {
            return false; // Synthesized PTP / SendInput mouse event
        }
        let key = hdevice as isize;
        let is_tp = *self.mouse_is_touchpad.entry(key).or_insert_with(|| {
            let name = query_device_name(hdevice)
                .unwrap_or_default()
                .to_ascii_uppercase();
            // Known I2C touchpad mouse-fallback collections (BLTP7853&Col01, ELAN, SYNA, MSFT0001, etc.)
            name.contains("BLTP")
                || name.contains("ELAN")
                || name.contains("SYNA")
                || name.contains("SYN")
                || name.contains("GDX")
                || name.contains("MSFT0001")
                || name.contains("PNP0C50")
                || (!self.device_filter_upper.is_empty()
                    && name.contains(&self.device_filter_upper))
        });
        !is_tp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_bltp7853_english_linear_dimensions() {
        // From live BLTP7853&Col02 HID descriptor:
        // X: Phys=[0,488], Units=0x13, Exp=14 (-2) -> 4.88 in = 123.952 mm
        // Y: Phys=[0,332], Units=0x13, Exp=14 (-2) -> 3.32 in = 84.328 mm
        let w = decode_physical_mm(0, 488, 0x13, 14).unwrap();
        let h = decode_physical_mm(0, 332, 0x13, 14).unwrap();
        assert!((w - 123.952).abs() < 0.05, "got {w}");
        assert!((h - 84.328).abs() < 0.05, "got {h}");
    }

    #[test]
    fn decodes_si_linear_cm() {
        // 1200 * 10^-2 cm = 12.0 cm = 120.0 mm
        let w = decode_physical_mm(0, 1200, 0x11, 14).unwrap();
        assert!((w - 120.0).abs() < 0.05, "got {w}");
    }
}
