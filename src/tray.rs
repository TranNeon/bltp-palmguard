use crate::config::Preset;
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TrackPopupMenu, WM_USER,
};

pub const WM_TRAYICON: u32 = WM_USER + 101;

pub const CMD_SHOW_VISUALIZER: usize = 1001;
pub const CMD_TOGGLE_ENABLED: usize = 1002;
pub const CMD_TOGGLE_TYPING: usize = 1003;
pub const CMD_PRESET_BALANCED: usize = 1010;
pub const CMD_PRESET_STRICT: usize = 1011;
pub const CMD_PRESET_GAMING: usize = 1012;
pub const CMD_OPEN_CONFIG: usize = 1020;
pub const CMD_APPLY_OEM_TUNING: usize = 1021;
pub const CMD_RESET_STATS: usize = 1022;
pub const CMD_EXIT: usize = 1099;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Active,
    Blocking,
    Paused,
}

pub struct TrayIcon {
    hwnd: HWND,
    icon_active: HICON,
    icon_blocking: HICON,
    icon_paused: HICON,
    current_status: TrayStatus,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon_active = create_pad_icon((34, 197, 94), (20, 83, 45));     // Emerald green
        let icon_blocking = create_pad_icon((245, 158, 11), (120, 53, 15)); // Amber flash
        let icon_paused = create_pad_icon((148, 163, 184), (51, 65, 85));   // Slate gray

        let mut tray = Self {
            hwnd,
            icon_active,
            icon_blocking,
            icon_paused,
            current_status: TrayStatus::Active,
            added: false,
        };
        tray.add("BLTP-PalmGuard: Active (Ctrl+Alt+Shift+P to pause)");
        tray
    }

    fn icon_for(&self, status: TrayStatus) -> HICON {
        match status {
            TrayStatus::Active => self.icon_active,
            TrayStatus::Blocking => self.icon_blocking,
            TrayStatus::Paused => self.icon_paused,
        }
    }

    fn add(&mut self, tooltip: &str) {
        let mut nid = make_nid(self.hwnd, self.icon_active, tooltip);
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &mut nid) != 0 {
                self.added = true;
            }
        }
    }

    pub fn set_status(&mut self, status: TrayStatus, tooltip: &str) {
        if !self.added {
            return;
        }
        self.current_status = status;
        let mut nid = make_nid(self.hwnd, self.icon_for(status), tooltip);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &mut nid);
        }
    }

    pub fn current_status(&self) -> TrayStatus {
        self.current_status
    }

    pub fn show_context_menu(
        &self,
        enabled: bool,
        typing_enabled: bool,
        preset: Preset,
        blocked_total: u64,
    ) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }

            append_item(menu, CMD_SHOW_VISUALIZER, "Open Live Touchpad Visualizer...", false);
            append_item(
                menu,
                CMD_TOGGLE_ENABLED,
                if enabled {
                    "Palm Rejection Enabled  (Ctrl+Alt+Shift+P)"
                } else {
                    "Palm Rejection Paused  (Ctrl+Alt+Shift+P)"
                },
                enabled,
            );
            append_item(
                menu,
                CMD_TOGGLE_TYPING,
                if typing_enabled {
                    "Typing Lockout: Enabled"
                } else {
                    "Typing Lockout: Disabled (Edge Palm Zones Only)"
                },
                typing_enabled,
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            append_item(
                menu,
                CMD_PRESET_BALANCED,
                "Preset: Balanced (22mm sides, 650/260ms typing)",
                preset == Preset::Balanced,
            );
            append_item(
                menu,
                CMD_PRESET_STRICT,
                "Preset: Strict (26mm sides, 900/420ms typing)",
                preset == Preset::Strict,
            );
            append_item(
                menu,
                CMD_PRESET_GAMING,
                "Preset: Gaming (20mm sides, fast recovery)",
                preset == Preset::Gaming,
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            append_item(menu, CMD_OPEN_CONFIG, "Edit palmguard.toml...", false);
            append_item(
                menu,
                CMD_APPLY_OEM_TUNING,
                "Apply Windows PTP OEM Curtain Tuning (Admin)...",
                false,
            );
            let stats_label = format!("Reset Blocked Counter ({blocked_total} blocked)");
            append_item(menu, CMD_RESET_STATS, &stats_label, false);
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            append_item(menu, CMD_EXIT, "Exit BLTP-PalmGuard", false);

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                ptr::null(),
            );
            DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = 1;
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &mut nid);
            }
        }
        unsafe {
            if !self.icon_active.is_null() {
                DestroyIcon(self.icon_active);
            }
            if !self.icon_blocking.is_null() {
                DestroyIcon(self.icon_blocking);
            }
            if !self.icon_paused.is_null() {
                DestroyIcon(self.icon_paused);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn append_item(
    menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    id: usize,
    text: &str,
    checked: bool,
) {
    let w = to_wide(text);
    let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
    unsafe {
        AppendMenuW(menu, flags, id, w.as_ptr());
    }
}

fn make_nid(hwnd: HWND, icon: HICON, tooltip: &str) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = icon;

    let tip_u16: Vec<u16> = tooltip.encode_utf16().take(127).collect();
    for (i, ch) in tip_u16.into_iter().enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}

/// Synthesizes a clean 16x16 touchpad tray icon in memory (no external .ico file needed).
fn create_pad_icon(accent_rgb: (u8, u8, u8), border_rgb: (u8, u8, u8)) -> HICON {
    const W: i32 = 16;
    const H: i32 = 16;

    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = W;
    bmi.bmiHeader.biHeight = -H; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits_ptr: *mut std::ffi::c_void = ptr::null_mut();
    let hbm_color = unsafe {
        CreateDIBSection(
            ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            ptr::null_mut(),
            0,
        )
    };
    if hbm_color.is_null() || bits_ptr.is_null() {
        return ptr::null_mut();
    }

    let pixels = unsafe { std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (W * H) as usize) };
    let pack = |(r, g, b): (u8, u8, u8), a: u8| -> u32 {
        ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    };

    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) as usize;
            let in_pad = (1..=14).contains(&x) && (2..=13).contains(&y);
            let on_border =
                in_pad && (x == 1 || x == 14 || y == 2 || y == 13);
            let in_side_curtain = in_pad && !on_border && (x <= 3 || x >= 12);
            let is_center_dot = (x - 8).abs() <= 1 && (y - 7).abs() <= 1;

            pixels[idx] = if !in_pad {
                0x0000_0000
            } else if on_border {
                pack(border_rgb, 255)
            } else if is_center_dot {
                pack(accent_rgb, 255)
            } else if in_side_curtain {
                pack((185, 28, 28), 235) // subtle red palm curtains
            } else {
                pack((30, 41, 59), 255) // dark slate touchpad center
            };
        }
    }

    let mask_bytes = [0u8; (W * H / 8) as usize];
    let hbm_mask = unsafe { CreateBitmap(W, H, 1, 1, mask_bytes.as_ptr() as *const _) };

    let mut ii = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = unsafe { CreateIconIndirect(&mut ii) };
    unsafe {
        DeleteObject(hbm_color as _);
        DeleteObject(hbm_mask as _);
    }
    hicon
}
