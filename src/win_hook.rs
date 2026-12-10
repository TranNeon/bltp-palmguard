use crate::config::{Config, Preset};
use crate::hid_ptp::HidDeviceCache;
use crate::oem_tuning;
use crate::palm_engine::{ContactVerdict, HookAction, MouseEventKind, PalmEngine};
use crate::tray::{
    CMD_APPLY_OEM_TUNING, CMD_EXIT, CMD_OPEN_CONFIG, CMD_PRESET_BALANCED, CMD_PRESET_GAMING,
    CMD_PRESET_STRICT, CMD_RESET_STATS, CMD_SHOW_VISUALIZER, CMD_TOGGLE_ENABLED,
    CMD_TOGGLE_TYPING, TrayIcon, TrayStatus, WM_TRAYICON,
};
use crate::visualizer::paint_visualizer;
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr;
use std::time::SystemTime;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::RI_KEY_BREAK;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEHID, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CallNextHookEx, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GetMessageW, HHOOK, KillTimer, MSG, PostQuitMessage, RegisterClassExW,
    SW_HIDE, SW_SHOW, SetForegroundWindow, SetTimer, SetWindowsHookExW, ShowWindow,
    TranslateMessage, UnhookWindowsHookEx, WH_MOUSE_LL, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_HOTKEY, WM_INPUT, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

const HOTKEY_TOGGLE_ID: i32 = 1;
const TIMER_CONFIG_POLL: usize = 1;
const TIMER_VISUALIZER_REDRAW: usize = 2;
const TIMER_TRAY_FLASH_RESET: usize = 3;

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub config_path: PathBuf,
    pub show_visualizer: bool,
    pub monitor_console: bool,
    pub enable_hook: bool,
    pub enable_tray: bool,
}

struct RuntimeState {
    engine: PalmEngine,
    hid_cache: HidDeviceCache,
    config_path: PathBuf,
    config_mtime: Option<SystemTime>,
    monitor_console: bool,
    main_hwnd: HWND,
    viz_hwnd: HWND,
    viz_visible: bool,
    tray: Option<TrayIcon>,
    hook: HHOOK,
    raw_buf: Vec<u8>,
    last_flash_ms: u64,
}

thread_local! {
    static STATE: RefCell<Option<RuntimeState>> = const { RefCell::new(None) };
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub fn run_event_loop(opts: RunOptions) -> Result<(), String> {
    let config = Config::load_or_create(&opts.config_path);
    let mtime = std::fs::metadata(&opts.config_path)
        .ok()
        .and_then(|m| m.modified().ok());

    // Sync Windows 11's built-in Precision Touchpad AAP sensitivity so the OS typing lockout
    // never overrides PalmGuard's `[typing]` settings (especially `typing.enabled = false`!).
    let original_win_aap = oem_tuning::get_windows_aap_sensitivity();
    if config.typing.manage_windows_aap {
        let _ = oem_tuning::set_windows_aap_sensitivity(0);
    }

    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());

        // Register hidden message/tray window class
        let main_cls = to_wide("BltpPalmGuardMainClass");
        let wc_main = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(main_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: main_cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc_main);

        let main_title = to_wide("BLTP-PalmGuard");
        let main_hwnd = CreateWindowExW(
            0,
            main_cls.as_ptr(),
            main_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if main_hwnd.is_null() {
            return Err("Failed to create message window".into());
        }

        // Register live visualizer window class
        let viz_cls = to_wide("BltpPalmGuardVizClass");
        let wc_viz = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(viz_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: viz_cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc_viz);

        let viz_title = to_wide("BLTP-PalmGuard — Live Touchpad Visualizer & Tuner");
        let viz_hwnd = CreateWindowExW(
            0,
            viz_cls.as_ptr(),
            viz_title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            780,
            580,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );

        // Register Raw Input:
        // 1. Precision Touchpad (UsagePage 0x0D, Usage 0x05)
        // 2. Keyboard (UsagePage 0x01, Usage 0x06)
        // 3. Mouse (UsagePage 0x01, Usage 0x02) — to distinguish external USB/BT mice
        let rids = [
            RAWINPUTDEVICE {
                usUsagePage: 0x0D,
                usUsage: 0x05,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: main_hwnd,
            },
            RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: main_hwnd,
            },
            RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: main_hwnd,
            },
        ];
        if RegisterRawInputDevices(
            rids.as_ptr(),
            rids.len() as u32,
            std::mem::size_of::<RAWINPUTDEVICE>() as u32,
        ) == 0
        {
            return Err("RegisterRawInputDevices failed".into());
        }

        // Global hotkey Ctrl+Alt+Shift+P to toggle pause/resume
        let _ = RegisterHotKey(
            main_hwnd,
            HOTKEY_TOGGLE_ID,
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            0x50, // 'P'
        );

        let tray = if opts.enable_tray {
            Some(TrayIcon::new(main_hwnd))
        } else {
            None
        };

        let hid_cache = HidDeviceCache::new(
            &config.device_filter,
            config.fallback_width_mm,
            config.fallback_height_mm,
        );
        let engine = PalmEngine::new(config);

        let hook = if opts.enable_hook {
            let h = SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), hinstance, 0);
            if h.is_null() {
                return Err("SetWindowsHookExW(WH_MOUSE_LL) failed".into());
            }
            h
        } else {
            ptr::null_mut()
        };

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(RuntimeState {
                engine,
                hid_cache,
                config_path: opts.config_path.clone(),
                config_mtime: mtime,
                monitor_console: opts.monitor_console,
                main_hwnd,
                viz_hwnd,
                viz_visible: opts.show_visualizer,
                tray,
                hook,
                raw_buf: vec![0u8; 512],
                last_flash_ms: 0,
            });
        });

        SetTimer(main_hwnd, TIMER_CONFIG_POLL, 1000, None);
        if opts.show_visualizer && !viz_hwnd.is_null() {
            ShowWindow(viz_hwnd, SW_SHOW);
            SetForegroundWindow(viz_hwnd);
            SetTimer(main_hwnd, TIMER_VISUALIZER_REDRAW, 33, None);
        }

        if opts.monitor_console {
            println!("BLTP-PalmGuard live monitor running (Ctrl+C to exit)...");
            println!(
                "Hook active: {} | Config: {}",
                opts.enable_hook,
                opts.config_path.display()
            );
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Guaranteed clean teardown
        STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().take() {
                if !st.hook.is_null() {
                    UnhookWindowsHookEx(st.hook);
                }
                UnregisterHotKey(st.main_hwnd, HOTKEY_TOGGLE_ID);
                // If user disabled typing lockout, keep Windows AAP at 0; otherwise restore prior OS level.
                if st.engine.config.typing.manage_windows_aap {
                    if !st.engine.config.typing.enabled {
                        let _ = oem_tuning::set_windows_aap_sensitivity(0);
                    } else if let Some(prev) = original_win_aap {
                        let _ = oem_tuning::set_windows_aap_sensitivity(prev);
                    }
                }
                // TrayIcon::drop removes tray icon cleanly
            }
        });
    }

    Ok(())
}

unsafe extern "system" fn low_level_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let kind = match w_param as u32 {
            WM_MOUSEMOVE => Some(MouseEventKind::Move),
            WM_LBUTTONDOWN => Some(MouseEventKind::LeftDown),
            WM_LBUTTONUP => Some(MouseEventKind::LeftUp),
            WM_RBUTTONDOWN => Some(MouseEventKind::RightDown),
            WM_RBUTTONUP => Some(MouseEventKind::RightUp),
            WM_MBUTTONDOWN => Some(MouseEventKind::MiddleDown),
            WM_MBUTTONUP => Some(MouseEventKind::MiddleUp),
            WM_MOUSEWHEEL => Some(MouseEventKind::Wheel),
            WM_MOUSEHWHEEL => Some(MouseEventKind::HWheel),
            _ => None,
        };

        if let Some(k) = kind {
            let mut blocked = false;
            let t = now_ms();
            STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        match st.engine.evaluate_mouse_event(k, t) {
                            HookAction::Allow => {}
                            HookAction::Block(reason) => {
                                blocked = true;
                                if st.monitor_console && k != MouseEventKind::Move {
                                    println!("[BLOCKED] {:?} -> {}", k, reason);
                                }
                                // Brief amber flash on tray icon
                                if t.saturating_sub(st.last_flash_ms) > 250 {
                                    st.last_flash_ms = t;
                                    let total = st.engine.blocked_moves
                                        + st.engine.blocked_clicks
                                        + st.engine.blocked_scrolls;
                                    if let Some(tray) = st.tray.as_mut() {
                                        if tray.current_status() == TrayStatus::Active {
                                            let tip = format!(
                                                "BLTP-PalmGuard: Blocking {reason} ({total} blocked)"
                                            );
                                            tray.set_status(TrayStatus::Blocking, &tip);
                                            unsafe {
                                                SetTimer(
                                                    st.main_hwnd,
                                                    TIMER_TRAY_FLASH_RESET,
                                                    450,
                                                    None,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            });

            if blocked {
                return 1;
            }
        }
    }

    unsafe { CallNextHookEx(ptr::null_mut(), n_code, w_param, l_param) }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            handle_raw_input(l_param as HRAWINPUT);
            0
        }
        WM_HOTKEY => {
            if w_param as i32 == HOTKEY_TOGGLE_ID {
                toggle_enabled();
            }
            0
        }
        WM_TRAYICON => {
            let ev = (l_param & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                // Extract menu snapshot and DROP the RefCell borrow BEFORE TrackPopupMenu,
                // because TrackPopupMenu runs a nested modal Win32 message loop!
                let menu_info = STATE.with(|cell| {
                    cell.try_borrow().ok().and_then(|g| {
                        let st = g.as_ref()?;
                        if st.tray.is_none() {
                            return None;
                        }
                        let total = st.engine.blocked_moves
                            + st.engine.blocked_clicks
                            + st.engine.blocked_scrolls;
                        Some((
                            st.main_hwnd,
                            st.engine.config.enabled,
                            st.engine.config.typing.enabled,
                            st.engine.config.preset,
                            total,
                        ))
                    })
                });
                if let Some((h, enabled, typing_enabled, preset, total)) = menu_info {
                    crate::tray::show_context_menu(h, enabled, typing_enabled, preset, total);
                }
            } else if ev == WM_LBUTTONDBLCLK {
                set_visualizer_visible(true);
            }
            0
        }
        WM_COMMAND => {
            let cmd = w_param & 0xFFFF;
            handle_command(cmd);
            0
        }
        WM_TIMER => {
            match w_param {
                TIMER_CONFIG_POLL => poll_config_hot_reload(),
                TIMER_VISUALIZER_REDRAW => {
                    let viz = STATE.with(|cell| {
                        cell.try_borrow().ok().and_then(|g| {
                            let st = g.as_ref()?;
                            if st.viz_visible && !st.viz_hwnd.is_null() {
                                Some(st.viz_hwnd)
                            } else {
                                None
                            }
                        })
                    });
                    if let Some(viz_hwnd) = viz {
                        unsafe {
                            InvalidateRect(viz_hwnd, ptr::null(), 0);
                        }
                    }
                }
                TIMER_TRAY_FLASH_RESET => {
                    unsafe {
                        KillTimer(hwnd, TIMER_TRAY_FLASH_RESET);
                    }
                    sync_tray_status();
                }
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

unsafe extern "system" fn viz_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let t = now_ms();
            let paint_data = STATE.with(|cell| {
                cell.try_borrow().ok().and_then(|g| {
                    let st = g.as_ref()?;
                    Some((st.engine.snapshot(t), st.engine.config.clone()))
                })
            });
            if let Some((snap, cfg)) = paint_data {
                paint_visualizer(hwnd, &snap, &cfg);
            }
            0
        }
        WM_KEYDOWN => {
            handle_visualizer_key(w_param as u32);
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            // If running with tray, closing visualizer hides it; without tray, exits app.
            let has_tray = STATE.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.tray.is_some()))
                    .unwrap_or(false)
            });
            if has_tray {
                set_visualizer_visible(false);
            } else {
                unsafe {
                    PostQuitMessage(0);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

fn handle_raw_input(hraw: HRAWINPUT) {
    let t = now_ms();
    STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return;
        };
        let Some(st) = guard.as_mut() else {
            return;
        };

        let mut size: u32 = 0;
        let hdr_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        unsafe {
            GetRawInputData(hraw, RID_INPUT, ptr::null_mut(), &mut size, hdr_size);
        }
        if size == 0 {
            return;
        }
        if st.raw_buf.len() < size as usize {
            st.raw_buf.resize(size as usize, 0);
        }
        let read = unsafe {
            GetRawInputData(
                hraw,
                RID_INPUT,
                st.raw_buf.as_mut_ptr() as *mut _,
                &mut size,
                hdr_size,
            )
        };
        if read == u32::MAX || (read as usize) < std::mem::size_of::<RAWINPUTHEADER>() {
            return;
        }

        let raw = unsafe { &*(st.raw_buf.as_ptr() as *const RAWINPUT) };
        match raw.header.dwType {
            RIM_TYPEKEYBOARD => {
                let kb = unsafe { raw.data.keyboard };
                let is_up = (kb.Flags as u32 & RI_KEY_BREAK) != 0;
                st.engine.on_key_event(kb.VKey, is_up, t);
            }
            RIM_TYPEMOUSE => {
                if st.hid_cache.is_external_mouse(raw.header.hDevice) {
                    st.engine.on_external_mouse_event(t);
                }
            }
            RIM_TYPEHID => {
                let hid_ptr = unsafe { &raw.data.hid };
                let count = hid_ptr.dwCount as usize;
                let item_sz = hid_ptr.dwSizeHid as usize;
                if count == 0 || item_sz == 0 {
                    return;
                }
                let data_offset =
                    std::mem::size_of::<RAWINPUTHEADER>() + std::mem::size_of::<u32>() * 2;
                let total_bytes = count.saturating_mul(item_sz);
                if data_offset + total_bytes > st.raw_buf.len() {
                    return;
                }

                // Clone report slices briefly to avoid overlapping borrow with hid_cache
                let report_bytes = st.raw_buf[data_offset..data_offset + total_bytes].to_vec();
                let hdev = raw.header.hDevice;
                if let Some(tp) = st.hid_cache.get_touchpad(hdev) {
                    for i in 0..count {
                        let slice = &report_bytes[i * item_sz..(i + 1) * item_sz];
                        if let Some(frame) = tp.parse_report(slice) {
                            st.engine.on_touchpad_frame(&frame, t);
                            if st.monitor_console {
                                let snap = st.engine.snapshot(t);
                                let summary: Vec<String> = snap
                                    .contacts
                                    .iter()
                                    .map(|c| {
                                        let v = match c.verdict {
                                            ContactVerdict::Valid => "VALID".to_string(),
                                            ContactVerdict::Rejected(r) => {
                                                format!("PALM({})", r.label())
                                            }
                                        };
                                        format!(
                                            "#{}({:.1},{:.1}mm FW={} -> {})",
                                            c.id,
                                            c.pos_mm.0,
                                            c.pos_mm.1,
                                            if c.fw_confidence { 1 } else { 0 },
                                            v
                                        )
                                    })
                                    .collect();
                                println!(
                                    "[PTP] btn={} cnt={} | {}",
                                    if frame.button_down { 1 } else { 0 },
                                    snap.contacts.len(),
                                    if summary.is_empty() {
                                        "(lift)".to_string()
                                    } else {
                                        summary.join("  ")
                                    }
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    });
}

fn handle_command(cmd: usize) {
    match cmd {
        CMD_SHOW_VISUALIZER => set_visualizer_visible(true),
        CMD_TOGGLE_ENABLED => toggle_enabled(),
        CMD_TOGGLE_TYPING => toggle_typing(),
        CMD_PRESET_BALANCED => set_preset(Preset::Balanced),
        CMD_PRESET_STRICT => set_preset(Preset::Strict),
        CMD_PRESET_GAMING => set_preset(Preset::Gaming),
        CMD_OPEN_CONFIG => {
            let path_opt = STATE.with(|cell| {
                cell.try_borrow().ok().and_then(|g| {
                    let st = g.as_ref()?;
                    let _ = st.engine.config.save(&st.config_path);
                    Some(st.config_path.to_string_lossy().into_owned())
                })
            });
            if let Some(path_str) = path_opt {
                let path_w = to_wide(&path_str);
                let open_w = to_wide("open");
                unsafe {
                    ShellExecuteW(
                        ptr::null_mut(),
                        open_w.as_ptr(),
                        path_w.as_ptr(),
                        ptr::null(),
                        ptr::null(),
                        SW_SHOW,
                    );
                }
            }
        }
        CMD_APPLY_OEM_TUNING => {
            // Relaunch self elevated with --apply-oem-tuning so Windows UAC prompts cleanly
            if let Ok(exe) = std::env::current_exe() {
                let verb = to_wide("runas");
                let exe_w = to_wide(&exe.to_string_lossy());
                let args_w = to_wide("--apply-oem-tuning");
                unsafe {
                    ShellExecuteW(
                        ptr::null_mut(),
                        verb.as_ptr(),
                        exe_w.as_ptr(),
                        args_w.as_ptr(),
                        ptr::null(),
                        SW_SHOW,
                    );
                }
            }
        }
        CMD_RESET_STATS => {
            STATE.with(|cell| {
                if let Ok(mut g) = cell.try_borrow_mut() {
                    if let Some(st) = g.as_mut() {
                        st.engine.blocked_moves = 0;
                        st.engine.blocked_clicks = 0;
                        st.engine.blocked_scrolls = 0;
                        st.engine.last_block_reason = "None";
                    }
                }
            });
        }
        CMD_EXIT => unsafe {
            PostQuitMessage(0);
        },
        _ => {}
    }
}

fn handle_visualizer_key(vk: u32) {
    let mut need_aap_zero = false;
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                let cfg = &mut st.engine.config;
                match vk {
                    0xDB => {
                        // '[' shrink side zones
                        cfg.zones.left_mm = (cfg.zones.left_mm - 2.0).max(0.0);
                        cfg.zones.right_mm = (cfg.zones.right_mm - 2.0).max(0.0);
                        cfg.preset = Preset::Custom;
                    }
                    0xDD => {
                        // ']' widen side zones
                        cfg.zones.left_mm = (cfg.zones.left_mm + 2.0).min(45.0);
                        cfg.zones.right_mm = (cfg.zones.right_mm + 2.0).min(45.0);
                        cfg.preset = Preset::Custom;
                    }
                    0xBD => {
                        // '-' shrink top zone
                        cfg.zones.top_mm = (cfg.zones.top_mm - 2.0).max(0.0);
                        cfg.preset = Preset::Custom;
                    }
                    0xBB => {
                        // '=' widen top zone
                        cfg.zones.top_mm = (cfg.zones.top_mm + 2.0).min(30.0);
                        cfg.preset = Preset::Custom;
                    }
                    0x31 => cfg.apply_preset(Preset::Balanced),
                    0x32 => cfg.apply_preset(Preset::Strict),
                    0x33 => cfg.apply_preset(Preset::Gaming),
                    0x50 | 0x20 => {
                        // 'P' or Space
                        cfg.enabled = !cfg.enabled;
                    }
                    0x54 => {
                        // 'T' toggle typing lockout live
                        cfg.typing.enabled = !cfg.typing.enabled;
                        cfg.preset = Preset::Custom;
                        need_aap_zero = !cfg.typing.enabled && cfg.typing.manage_windows_aap;
                        let cloned = cfg.clone();
                        st.engine.set_config(cloned);
                    }
                    0x53 => {
                        // 'S' save to TOML
                        if cfg.save(&st.config_path).is_ok() {
                            st.config_mtime = std::fs::metadata(&st.config_path)
                                .ok()
                                .and_then(|m| m.modified().ok());
                            st.engine.last_block_reason = "Saved palmguard.toml";
                        }
                    }
                    0x52 => {
                        // 'R' reset counters
                        st.engine.blocked_moves = 0;
                        st.engine.blocked_clicks = 0;
                        st.engine.blocked_scrolls = 0;
                        st.engine.last_block_reason = "Counters reset";
                    }
                    _ => {}
                }
            }
        }
    });
    if need_aap_zero {
        let _ = oem_tuning::set_windows_aap_sensitivity(0);
    }
    sync_tray_status();
}

fn toggle_enabled() {
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                st.engine.config.enabled = !st.engine.config.enabled;
            }
        }
    });
    sync_tray_status();
}

fn toggle_typing() {
    let mut need_aap_zero = false;
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                let mut new_cfg = st.engine.config.clone();
                new_cfg.typing.enabled = !new_cfg.typing.enabled;
                new_cfg.preset = Preset::Custom;
                need_aap_zero = new_cfg.typing.manage_windows_aap;
                if new_cfg.save(&st.config_path).is_ok() {
                    st.config_mtime = std::fs::metadata(&st.config_path)
                        .ok()
                        .and_then(|m| m.modified().ok());
                }
                st.engine.set_config(new_cfg);
            }
        }
    });
    if need_aap_zero {
        let _ = oem_tuning::set_windows_aap_sensitivity(0);
    }
    sync_tray_status();
}

fn set_preset(preset: Preset) {
    let mut need_aap_zero = false;
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                let mut new_cfg = st.engine.config.clone();
                new_cfg.apply_preset(preset);
                need_aap_zero = new_cfg.typing.manage_windows_aap;
                if new_cfg.save(&st.config_path).is_ok() {
                    st.config_mtime = std::fs::metadata(&st.config_path)
                        .ok()
                        .and_then(|m| m.modified().ok());
                }
                st.engine.set_config(new_cfg);
            }
        }
    });
    if need_aap_zero {
        let _ = oem_tuning::set_windows_aap_sensitivity(0);
    }
    sync_tray_status();
}

fn set_visualizer_visible(visible: bool) {
    // Drop RefCell borrow BEFORE calling ShowWindow/SetForegroundWindow, which
    // synchronously dispatch WM_SHOWWINDOW/WM_PAINT into viz_wnd_proc!
    let hwnds = STATE.with(|cell| {
        cell.try_borrow_mut().ok().and_then(|mut g| {
            let st = g.as_mut()?;
            st.viz_visible = visible;
            if !st.viz_hwnd.is_null() {
                Some((st.main_hwnd, st.viz_hwnd))
            } else {
                None
            }
        })
    });
    if let Some((main_hwnd, viz_hwnd)) = hwnds {
        unsafe {
            if visible {
                ShowWindow(viz_hwnd, SW_SHOW);
                SetForegroundWindow(viz_hwnd);
                SetTimer(main_hwnd, TIMER_VISUALIZER_REDRAW, 33, None);
            } else {
                ShowWindow(viz_hwnd, SW_HIDE);
                KillTimer(main_hwnd, TIMER_VISUALIZER_REDRAW);
            }
        }
    }
}

fn sync_tray_status() {
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                let enabled = st.engine.config.enabled;
                let preset = st.engine.config.preset;
                let total = st.engine.blocked_moves
                    + st.engine.blocked_clicks
                    + st.engine.blocked_scrolls;
                if let Some(tray) = st.tray.as_mut() {
                    if enabled {
                        let tip = format!(
                            "BLTP-PalmGuard: Active ({preset:?}, {total} blocked)"
                        );
                        tray.set_status(TrayStatus::Active, &tip);
                    } else {
                        tray.set_status(
                            TrayStatus::Paused,
                            "BLTP-PalmGuard: Paused (Ctrl+Alt+Shift+P to resume)",
                        );
                    }
                }
            }
        }
    });
}

fn poll_config_hot_reload() {
    let mut need_aap_zero = false;
    let mut reloaded = false;
    STATE.with(|cell| {
        if let Ok(mut g) = cell.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                let mtime = std::fs::metadata(&st.config_path)
                    .ok()
                    .and_then(|m| m.modified().ok());
                if mtime.is_some() && mtime != st.config_mtime {
                    st.config_mtime = mtime;
                    if let Ok(text) = std::fs::read_to_string(&st.config_path) {
                        if let Ok(new_cfg) = toml::from_str::<Config>(&text) {
                            st.hid_cache.update_config(
                                &new_cfg.device_filter,
                                new_cfg.fallback_width_mm,
                                new_cfg.fallback_height_mm,
                            );
                            need_aap_zero = new_cfg.typing.manage_windows_aap;
                            st.engine.set_config(new_cfg);
                            reloaded = true;
                            if st.monitor_console {
                                println!("Reloaded {}", st.config_path.display());
                            }
                        }
                    }
                }
            }
        }
    });
    if need_aap_zero {
        let _ = oem_tuning::set_windows_aap_sensitivity(0);
    }
    if reloaded {
        sync_tray_status();
    }
}
