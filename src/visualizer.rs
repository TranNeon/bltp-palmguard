use crate::config::Config;
use crate::palm_engine::{ContactVerdict, VisualizerSnapshot};
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, Ellipse, EndPaint, FillRect, FrameRect, HDC, LineTo, MoveToEx, PAINTSTRUCT,
    PS_DASH, PS_SOLID, Rectangle, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn paint_visualizer(hwnd: HWND, snap: &VisualizerSnapshot, cfg: &Config) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_null() {
            return;
        }

        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let win_w = (rc.right - rc.left).max(1);
        let win_h = (rc.bottom - rc.top).max(1);

        // Double-buffered GDI rendering for flicker-free 30-60 FPS live contact display
        let mem_dc = CreateCompatibleDC(hdc);
        let mem_bmp = CreateCompatibleBitmap(hdc, win_w, win_h);
        let old_bmp = SelectObject(mem_dc, mem_bmp as _);

        render_scene(mem_dc, win_w, win_h, snap, cfg);

        BitBlt(hdc, 0, 0, win_w, win_h, mem_dc, 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        DeleteObject(mem_bmp as _);
        DeleteDC(mem_dc);
        EndPaint(hwnd, &ps);
    }
}

unsafe fn render_scene(
    hdc: HDC,
    win_w: i32,
    win_h: i32,
    snap: &VisualizerSnapshot,
    cfg: &Config,
) {
    unsafe {
        // Background
        let bg_brush = CreateSolidBrush(rgb(15, 23, 42));
        let full_rc = RECT {
            left: 0,
            top: 0,
            right: win_w,
            bottom: win_h,
        };
        FillRect(hdc, &full_rc, bg_brush);
        DeleteObject(bg_brush as _);

        let font_name = to_wide("Segoe UI\0");
        let font_title = CreateFontW(
            -18, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, font_name.as_ptr(),
        );
        let font_body = CreateFontW(
            -13, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 5, 0, font_name.as_ptr(),
        );
        let font_small = CreateFontW(
            -12, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, font_name.as_ptr(),
        );

        SetBkMode(hdc, TRANSPARENT as i32);

        // Header bar
        let old_font = SelectObject(hdc, font_title as _);
        let status_color = if !snap.enabled {
            rgb(148, 163, 184)
        } else if snap.typing_edge_remaining_ms > 0 {
            rgb(251, 191, 36)
        } else {
            rgb(52, 211, 153)
        };
        SetTextColor(hdc, status_color);
        let header = format!(
            "BLTP-PalmGuard  |  {}  |  Preset: {:?}",
            if snap.enabled { "ACTIVE" } else { "PAUSED" },
            cfg.preset
        );
        draw_text_line(hdc, &header, 16, 10, win_w - 32, 26, DT_LEFT);

        SelectObject(hdc, font_body as _);
        SetTextColor(hdc, rgb(148, 163, 184));
        let sub = format!(
            "Touchpad: {:.1} x {:.1} mm   |   Blocked: {} moves, {} clicks, {} scrolls   |   Last: {}",
            snap.width_mm,
            snap.height_mm,
            snap.blocked_moves,
            snap.blocked_clicks,
            snap.blocked_scrolls,
            snap.last_block_reason
        );
        draw_text_line(hdc, &sub, 16, 36, win_w - 32, 20, DT_LEFT);

        // Compute scaled touchpad rect preserving exact physical aspect ratio
        let pad_area_top = 66;
        let pad_area_bottom = win_h - 118;
        let pad_area_left = 24;
        let pad_area_right = win_w - 24;
        let avail_w = (pad_area_right - pad_area_left).max(120) as f32;
        let avail_h = (pad_area_bottom - pad_area_top).max(80) as f32;

        let scale = (avail_w / snap.width_mm.max(1.0)).min(avail_h / snap.height_mm.max(1.0));
        let pad_w = (snap.width_mm * scale).round() as i32;
        let pad_h = (snap.height_mm * scale).round() as i32;
        let pad_x = pad_area_left + ((avail_w as i32 - pad_w) / 2);
        let pad_y = pad_area_top + ((avail_h as i32 - pad_h) / 2);

        let mm_to_px = |x_mm: f32, y_mm: f32| -> (i32, i32) {
            let px = pad_x + (x_mm * scale).round() as i32;
            let py = pad_y + (y_mm * scale).round() as i32;
            (px, py)
        };

        // Pad base surface (Active Center)
        let pad_rc = RECT {
            left: pad_x,
            top: pad_y,
            right: pad_x + pad_w,
            bottom: pad_y + pad_h,
        };
        let pad_brush = CreateSolidBrush(rgb(30, 41, 59));
        FillRect(hdc, &pad_rc, pad_brush);
        DeleteObject(pad_brush as _);

        // Palm exclusion zones (shaded dark red)
        let palm_brush = CreateSolidBrush(rgb(69, 26, 36));
        let corner_brush = CreateSolidBrush(rgb(88, 28, 42));
        let z = &cfg.zones;

        let left_px = (z.left_mm * scale).round() as i32;
        let right_px = (z.right_mm * scale).round() as i32;
        let top_px = (z.top_mm * scale).round() as i32;
        let bottom_px = (z.bottom_mm * scale).round() as i32;
        let corner_px = (z.corner_extra_mm * scale).round() as i32;
        let corner_band_h = (pad_h as f32 * 0.30).round() as i32;

        // Left, Right, Top, Bottom palm rectangles
        fill_rect_clamped(hdc, pad_x, pad_y, pad_x + left_px, pad_y + pad_h, palm_brush);
        fill_rect_clamped(hdc, pad_x + pad_w - right_px, pad_y, pad_x + pad_w, pad_y + pad_h, palm_brush);
        fill_rect_clamped(hdc, pad_x, pad_y, pad_x + pad_w, pad_y + top_px, palm_brush);
        fill_rect_clamped(hdc, pad_x, pad_y + pad_h - bottom_px, pad_x + pad_w, pad_y + pad_h, palm_brush);

        // Corner palm-heel extensions (top & bottom 30%)
        if corner_px > 0 {
            fill_rect_clamped(hdc, pad_x + left_px, pad_y, pad_x + left_px + corner_px, pad_y + corner_band_h, corner_brush);
            fill_rect_clamped(hdc, pad_x + left_px, pad_y + pad_h - corner_band_h, pad_x + left_px + corner_px, pad_y + pad_h, corner_brush);
            fill_rect_clamped(hdc, pad_x + pad_w - right_px - corner_px, pad_y, pad_x + pad_w - right_px, pad_y + corner_band_h, corner_brush);
            fill_rect_clamped(hdc, pad_x + pad_w - right_px - corner_px, pad_y + pad_h - corner_band_h, pad_x + pad_w - right_px, pad_y + pad_h, corner_brush);
        }
        DeleteObject(palm_brush as _);
        DeleteObject(corner_brush as _);

        // Typing-expanded curtain dashed border
        let typing_active = snap.typing_edge_remaining_ms > 0;
        let typing_color = if typing_active {
            rgb(251, 191, 36)
        } else {
            rgb(100, 116, 139)
        };
        let dash_pen = CreatePen(PS_DASH as i32, 1, typing_color);
        let old_pen = SelectObject(hdc, dash_pen as _);
        let null_brush = windows_sys::Win32::Graphics::Gdi::GetStockObject(
            windows_sys::Win32::Graphics::Gdi::NULL_BRUSH as i32,
        );
        let old_brush = SelectObject(hdc, null_brush);
        let t_left = pad_x + ((z.left_mm + z.typing_extra_mm) * scale).round() as i32;
        let t_right = pad_x + pad_w - ((z.right_mm + z.typing_extra_mm) * scale).round() as i32;
        let t_top = pad_y + ((z.top_mm + z.typing_extra_mm * 0.6) * scale).round() as i32;
        let t_bottom = pad_y + pad_h - bottom_px;
        if t_right > t_left && t_bottom > t_top {
            Rectangle(hdc, t_left, t_top, t_right, t_bottom);
        }
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(dash_pen as _);

        // Outer border of touchpad (highlights cyan if physical clickpad button pressed)
        let border_brush = CreateSolidBrush(if snap.button_down {
            rgb(56, 189, 248)
        } else {
            rgb(100, 116, 139)
        });
        FrameRect(hdc, &pad_rc, border_brush);
        DeleteObject(border_brush as _);

        // Zone dimension labels inside the pad
        SelectObject(hdc, font_small as _);
        SetTextColor(hdc, rgb(248, 113, 113));
        draw_text_line(
            hdc,
            &format!("L {:.0}mm", z.left_mm),
            pad_x + 4,
            pad_y + pad_h / 2 - 8,
            left_px.max(54),
            18,
            DT_CENTER,
        );
        draw_text_line(
            hdc,
            &format!("R {:.0}mm", z.right_mm),
            pad_x + pad_w - right_px.max(58) - 4,
            pad_y + pad_h / 2 - 8,
            right_px.max(58),
            18,
            DT_CENTER,
        );
        draw_text_line(
            hdc,
            &format!("TOP SPACEBAR ZONE ({:.0}mm)", z.top_mm),
            pad_x,
            pad_y + 2,
            pad_w,
            18,
            DT_CENTER,
        );
        SetTextColor(hdc, rgb(100, 116, 139));
        draw_text_line(
            hdc,
            "ACTIVE CENTER ZONE",
            pad_x,
            pad_y + pad_h / 2 - 8,
            pad_w,
            18,
            DT_CENTER,
        );

        // Draw live contacts + trails
        for c in &snap.contacts {
            let (is_valid, color, label_suffix) = match c.verdict {
                ContactVerdict::Valid => (true, rgb(34, 197, 94), "OK"),
                ContactVerdict::Rejected(r) => (false, rgb(239, 68, 68), r.label()),
            };

            // Trail
            if c.trail.len() >= 2 {
                let trail_pen = CreatePen(PS_SOLID as i32, 2, color);
                let prev_p = SelectObject(hdc, trail_pen as _);
                let (x0, y0) = mm_to_px(c.trail[0].0, c.trail[0].1);
                MoveToEx(hdc, x0, y0, ptr::null_mut());
                for &(tx, ty) in &c.trail[1..] {
                    let (px, py) = mm_to_px(tx, ty);
                    LineTo(hdc, px, py);
                }
                SelectObject(hdc, prev_p);
                DeleteObject(trail_pen as _);
            }

            // Origin dot
            let (ox, oy) = mm_to_px(c.origin_mm.0, c.origin_mm.1);
            let orig_pen = CreatePen(PS_SOLID as i32, 1, rgb(226, 232, 240));
            let prev_p = SelectObject(hdc, orig_pen as _);
            Ellipse(hdc, ox - 4, oy - 4, ox + 4, oy + 4);
            SelectObject(hdc, prev_p);
            DeleteObject(orig_pen as _);

            // Current contact circle
            let (cx, cy) = mm_to_px(c.pos_mm.0, c.pos_mm.1);
            let radius = if is_valid { 14 } else { 18 };
            let c_pen = CreatePen(PS_SOLID as i32, 2, rgb(255, 255, 255));
            let c_brush = CreateSolidBrush(color);
            let prev_p = SelectObject(hdc, c_pen as _);
            let prev_b = SelectObject(hdc, c_brush as _);
            Ellipse(hdc, cx - radius, cy - radius, cx + radius, cy + radius);
            SelectObject(hdc, prev_b);
            SelectObject(hdc, prev_p);
            DeleteObject(c_brush as _);
            DeleteObject(c_pen as _);

            // X mark on rejected palms
            if !is_valid {
                let x_pen = CreatePen(PS_SOLID as i32, 2, rgb(255, 255, 255));
                let pp = SelectObject(hdc, x_pen as _);
                MoveToEx(hdc, cx - 7, cy - 7, ptr::null_mut());
                LineTo(hdc, cx + 7, cy + 7);
                MoveToEx(hdc, cx + 7, cy - 7, ptr::null_mut());
                LineTo(hdc, cx - 7, cy + 7);
                SelectObject(hdc, pp);
                DeleteObject(x_pen as _);
            }

            // Contact label
            SetTextColor(hdc, rgb(248, 250, 252));
            let tag = format!(
                "#{} ({:.0},{:.0}mm) FW:{} [{}]",
                c.id,
                c.pos_mm.0,
                c.pos_mm.1,
                if c.fw_confidence { 1 } else { 0 },
                label_suffix
            );
            draw_text_line(hdc, &tag, cx - 80, cy - radius - 20, 180, 18, DT_CENTER);
        }

        // Bottom HUD: Typing cooldown bar + live tuning shortcuts
        let hud_y = win_h - 106;
        SelectObject(hdc, font_body as _);
        SetTextColor(hdc, rgb(226, 232, 240));
        let typing_str = if cfg.typing.enabled {
            format!(
                "ON ({}ms/{}ms)",
                snap.typing_edge_remaining_ms, snap.typing_center_remaining_ms
            )
        } else {
            "OFF".to_string()
        };
        let win_aap = crate::oem_tuning::get_windows_aap_sensitivity()
            .map(|v| if v == 0 { "0 (Off)".to_string() } else { format!("{v}") })
            .unwrap_or_else(|| "?".to_string());
        let hud1 = format!(
            "Contacts: {}   |   Typing Lock: {}   |   Win AAP: {}   |   Ext Mouse: {}   |   ClickPad: {}",
            snap.contacts.len(),
            typing_str,
            win_aap,
            if snap.external_mouse_active { "ACTIVE" } else { "idle" },
            if snap.button_down { "PRESSED" } else { "up" }
        );
        draw_text_line(hdc, &hud1, 16, hud_y, win_w - 32, 20, DT_LEFT);

        // Typing cooldown progress bar
        let bar_rc = RECT {
            left: 16,
            top: hud_y + 24,
            right: win_w - 16,
            bottom: hud_y + 34,
        };
        let bar_bg = CreateSolidBrush(rgb(30, 41, 59));
        FillRect(hdc, &bar_rc, bar_bg);
        DeleteObject(bar_bg as _);
        if cfg.typing.edge_cooldown_ms > 0 && snap.typing_edge_remaining_ms > 0 {
            let frac = (snap.typing_edge_remaining_ms as f32
                / cfg.typing.edge_cooldown_ms as f32)
                .clamp(0.0, 1.0);
            let fill_w = ((bar_rc.right - bar_rc.left) as f32 * frac).round() as i32;
            let fill_rc = RECT {
                left: bar_rc.left,
                top: bar_rc.top,
                right: bar_rc.left + fill_w,
                bottom: bar_rc.bottom,
            };
            let fill_b = CreateSolidBrush(rgb(245, 158, 11));
            FillRect(hdc, &fill_rc, fill_b);
            DeleteObject(fill_b as _);
        }

        SetTextColor(hdc, rgb(148, 163, 184));
        let keys_help = "Keys: [ / ] Sides (±2mm)  |  - / = Top (±2mm)  |  T Typing On/Off  |  1/2/3 Presets  |  P Pause  |  S Save  |  R Reset";
        draw_text_line(hdc, keys_help, 16, hud_y + 44, win_w - 32, 20, DT_LEFT);

        SetTextColor(hdc, rgb(100, 116, 139));
        let dev_line = format!("HID Device: {}  (Frames: {})", snap.device_name, snap.total_frames);
        draw_text_line(hdc, &dev_line, 16, hud_y + 66, win_w - 32, 20, DT_LEFT);

        SelectObject(hdc, old_font);
        DeleteObject(font_title as _);
        DeleteObject(font_body as _);
        DeleteObject(font_small as _);
    }
}

unsafe fn fill_rect_clamped(
    hdc: HDC,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    brush: windows_sys::Win32::Graphics::Gdi::HBRUSH,
) {
    if right <= left || bottom <= top {
        return;
    }
    let rc = RECT {
        left,
        top,
        right,
        bottom,
    };
    unsafe {
        FillRect(hdc, &rc, brush);
    }
}

unsafe fn draw_text_line(hdc: HDC, text: &str, x: i32, y: i32, w: i32, h: i32, align: u32) {
    let wide = to_wide(text);
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    unsafe {
        DrawTextW(
            hdc,
            wide.as_ptr(),
            wide.len() as i32,
            &mut rc,
            align | DT_SINGLELINE | DT_VCENTER,
        );
    }
}
