use crate::config::OemPtpTuningConfig;
use std::ffi::c_void;
use std::ptr;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
};

const PTP_SUBKEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad";

// Windows 11 24H2+ (Build 26100) official Precision Touchpad SystemParametersInfo API
const SPI_GETTOUCHPADPARAMETERS: u32 = 0x00AE;
const SPI_SETTOUCHPADPARAMETERS: u32 = 0x00AF;
const TOUCHPAD_PARAMETERS_VERSION_1: u32 = 1;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct TouchpadParametersV1 {
    version_number: u32,
    max_supported_contacts: u32,
    legacy_touchpad_features: u32,
    status_flags: u32,
    user_flags: u32,
    sensitivity_level: u32, // 0=MostSensitive (no typing lockout), 1=High, 2=Medium, 3=Low, 4=Least
    cursor_speed: u32,
    feedback_intensity: u32,
    click_force_sensitivity: u32,
    right_click_zone_width: u32,
    right_click_zone_height: u32,
}

pub fn get_windows_aap_sensitivity() -> Option<u32> {
    let mut params: TouchpadParametersV1 = unsafe { std::mem::zeroed() };
    params.version_number = TOUCHPAD_PARAMETERS_VERSION_1;
    let sz = std::mem::size_of::<TouchpadParametersV1>() as u32;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETTOUCHPADPARAMETERS,
            sz,
            &mut params as *mut TouchpadParametersV1 as *mut c_void,
            0,
        )
    };
    if ok != 0 {
        return Some(params.sensitivity_level);
    }
    read_dword(HKEY_CURRENT_USER, PTP_SUBKEY, "AAPThreshold")
}

/// Immediately updates Windows 11's built-in Precision Touchpad typing sensitivity (AAPThreshold)
/// in real time (no reboot or admin required!).
/// 0 = Most Sensitive (NO Windows typing lockout), 1 = High, 2 = Medium, 3 = Low (max OS delay).
pub fn set_windows_aap_sensitivity(level: u32) -> Result<(), String> {
    let clamped = level.min(4);
    let mut params: TouchpadParametersV1 = unsafe { std::mem::zeroed() };
    params.version_number = TOUCHPAD_PARAMETERS_VERSION_1;
    let sz = std::mem::size_of::<TouchpadParametersV1>() as u32;

    let got = unsafe {
        SystemParametersInfoW(
            SPI_GETTOUCHPADPARAMETERS,
            sz,
            &mut params as *mut TouchpadParametersV1 as *mut c_void,
            0,
        )
    };
    if got != 0 {
        if params.sensitivity_level == clamped {
            return Ok(());
        }
        params.sensitivity_level = clamped;
        let set_ok = unsafe {
            SystemParametersInfoW(
                SPI_SETTOUCHPADPARAMETERS,
                sz,
                &mut params as *mut TouchpadParametersV1 as *mut c_void,
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        if set_ok != 0 {
            return Ok(());
        }
    }

    // Fallback: write HKCU registry directly
    write_dword(HKEY_CURRENT_USER, PTP_SUBKEY, "AAPThreshold", clamped.min(3))
}

pub fn aap_level_label(level: u32) -> &'static str {
    match level {
        0 => "Most Sensitive (OS Typing Lockout OFF)",
        1 => "High Sensitivity",
        2 => "Medium Sensitivity",
        3 => "Low Sensitivity (Max OS Typing Lockout)",
        _ => "Least Sensitive",
    }
}

const HKLM_VALUE_NAMES: &[&str] = &[
    "SuperCurtainLeft",
    "SuperCurtainRight",
    "SuperCurtainTop",
    "SuperCurtainBottom",
    "CurtainLeft",
    "CurtainRight",
    "CurtainTop",
    "SpaceBarOffset",
    "HorizontalOffset",
];

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn mm_to_himetric(mm: f32) -> u32 {
    (mm.max(0.0) * 100.0).round() as u32
}

fn mm_to_signed_himetric(mm: f32) -> u32 {
    (mm * 100.0).round() as i32 as u32
}

fn write_dword(root: HKEY, subkey: &str, name: &str, value: u32) -> Result<(), String> {
    let subkey_w = to_wide(subkey);
    let name_w = to_wide(name);
    let mut hkey: HKEY = ptr::null_mut();
    let st = unsafe {
        RegCreateKeyExW(
            root,
            subkey_w.as_ptr(),
            0,
            ptr::null(),
            0,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        )
    };
    if st != ERROR_SUCCESS {
        return Err(format!(
            "Failed to open/create registry key {subkey} (error {st}; try running as Administrator)"
        ));
    }
    let bytes = value.to_le_bytes();
    let st2 = unsafe {
        RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_DWORD,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if st2 != ERROR_SUCCESS {
        return Err(format!("Failed to write {name} (error {st2})"));
    }
    Ok(())
}

fn read_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
    let subkey_w = to_wide(subkey);
    let name_w = to_wide(name);
    let mut hkey: HKEY = ptr::null_mut();
    let st = unsafe { RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if st != ERROR_SUCCESS {
        return None;
    }
    let mut data: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let mut reg_type: u32 = 0;
    let st2 = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            ptr::null_mut(),
            &mut reg_type,
            &mut data as *mut u32 as *mut u8,
            &mut size,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if st2 == ERROR_SUCCESS && reg_type == REG_DWORD {
        Some(data)
    } else {
        None
    }
}

pub fn apply_oem_tuning(cfg: &OemPtpTuningConfig, typing_enabled: bool) -> Result<(), String> {
    let pairs: &[(&str, u32)] = &[
        ("SuperCurtainLeft", mm_to_himetric(cfg.super_curtain_left_mm)),
        ("SuperCurtainRight", mm_to_himetric(cfg.super_curtain_right_mm)),
        ("SuperCurtainTop", mm_to_himetric(cfg.super_curtain_top_mm)),
        ("SuperCurtainBottom", mm_to_himetric(cfg.super_curtain_bottom_mm)),
        ("CurtainLeft", mm_to_himetric(cfg.curtain_left_mm)),
        ("CurtainRight", mm_to_himetric(cfg.curtain_right_mm)),
        ("CurtainTop", mm_to_himetric(cfg.curtain_top_mm)),
        ("SpaceBarOffset", mm_to_himetric(cfg.space_bar_offset_mm)),
        ("HorizontalOffset", mm_to_signed_himetric(cfg.horizontal_offset_mm)),
    ];

    for &(name, val) in pairs {
        write_dword(HKEY_LOCAL_MACHINE, PTP_SUBKEY, name, val)?;
    }
    let target_aap = if typing_enabled {
        cfg.aap_threshold.min(3)
    } else {
        0
    };
    set_windows_aap_sensitivity(target_aap)?;
    Ok(())
}

pub fn revert_oem_tuning() -> Result<(), String> {
    let subkey_w = to_wide(PTP_SUBKEY);
    let mut hkey: HKEY = ptr::null_mut();
    let st = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey_w.as_ptr(),
            0,
            KEY_WRITE,
            &mut hkey,
        )
    };
    if st == ERROR_SUCCESS {
        for &name in HKLM_VALUE_NAMES {
            let name_w = to_wide(name);
            unsafe {
                RegDeleteValueW(hkey, name_w.as_ptr());
            }
        }
        unsafe { RegCloseKey(hkey) };
    } else {
        return Err(format!(
            "Failed to open HKLM\\{PTP_SUBKEY} for write (error {st}; run as Administrator)"
        ));
    }
    let _ = set_windows_aap_sensitivity(2);
    Ok(())
}

pub fn status_report() -> String {
    let mut out = String::new();
    out.push_str("Windows Precision Touchpad OEM Registry Status:\n");
    out.push_str(&format!("  HKLM\\{PTP_SUBKEY}\n"));
    let mut any = false;
    for &name in HKLM_VALUE_NAMES {
        if let Some(v) = read_dword(HKEY_LOCAL_MACHINE, PTP_SUBKEY, name) {
            any = true;
            if name == "HorizontalOffset" {
                out.push_str(&format!("    {name} = {} ({:.1} mm)\n", v as i32, (v as i32) as f32 / 100.0));
            } else {
                out.push_str(&format!("    {name} = {v} ({:.1} mm)\n", v as f32 / 100.0));
            }
        }
    }
    if !any {
        out.push_str("    (Not configured — OEM left all Curtain/SuperCurtain zones unset!)\n");
    }
    let aap = get_windows_aap_sensitivity()
        .map(|v| format!("{v} ({})", aap_level_label(v)))
        .unwrap_or_else(|| "(unset)".into());
    out.push_str(&format!("  Windows Live Sensitivity (AAPThreshold) = {aap}\n"));
    out
}
