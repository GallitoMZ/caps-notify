use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use crate::config::Config;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    DrawTextW, SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_BOLD, FW_SEMIBOLD,
    TRANSPARENT, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, IsWindow, KillTimer,
    RegisterClassW, SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WM_DESTROY, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const OVERLAY_CLASS_NAME: PCWSTR = w!("CapsNotifyHUDLayered");
const TIMER_ID: usize = 1001;

static OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone)]
struct HudDisplayState {
    key_type: String, // "Caps", "Num", "Scroll"
    enabled: bool,
    theme: String,
}

static HUD_STATE: Mutex<HudDisplayState> = Mutex::new(HudDisplayState {
    key_type: String::new(),
    enabled: false,
    theme: String::new(),
});

/// Displays the floating HUD overlay indicator
pub fn show(key_name: &str, enabled: bool, cfg: &Config) {
    let key_type = if key_name.contains("Caps") {
        "Caps"
    } else if key_name.contains("Num") {
        "Num"
    } else {
        "Scroll"
    };

    {
        if let Ok(mut st) = HUD_STATE.lock() {
            st.key_type = key_type.to_string();
            st.enabled = enabled;
            st.theme = cfg.overlay_theme.clone();
        }
    }

    let hwnd = get_or_create_overlay();
    if hwnd.0.is_null() {
        return;
    }

    let (win_w, win_h) = match cfg.overlay_theme.as_str() {
        "CyberMinimal" => (176, 64),
        "DynamicIsland" => (160, 68),
        "NeumorphicKey" => (130, 130),
        "HaloRing" => (144, 144),
        _ => (152, 152), // CapsNotifyModern & CrystalFrost
    };

    let (screen_w, screen_h) = unsafe {
        (
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
        )
    };
    if screen_w <= 0 || screen_h <= 0 {
        return;
    }

    let margin_x = 45;
    let margin_y = 55;
    let margin_bottom = 85;

    let (x, y) = match cfg.overlay_position.as_str() {
        "TopLeft" => (margin_x, margin_y),
        "TopRight" => (screen_w - win_w - margin_x, margin_y),
        "CenterLeft" => (margin_x, (screen_h - win_h) / 2),
        "Center" => ((screen_w - win_w) / 2, (screen_h - win_h) / 2),
        "CenterRight" => (screen_w - win_w - margin_x, (screen_h - win_h) / 2),
        "BottomLeft" => (margin_x, screen_h - win_h - margin_bottom),
        "BottomCenter" => ((screen_w - win_w) / 2, screen_h - win_h - margin_bottom),
        "BottomRight" => (screen_w - win_w - margin_x, screen_h - win_h - margin_bottom),
        _ => ((screen_w - win_w) / 2, margin_y), // Default: TopCenter
    };

    let render_hud = |target_hwnd: HWND| -> bool {
        match cfg.overlay_theme.as_str() {
            "CrystalFrost" => render_crystal_frost(target_hwnd, x, y, win_w, win_h, key_type, enabled),
            "HaloRing" => render_halo_ring(target_hwnd, x, y, win_w, win_h, key_type, enabled),
            "CyberMinimal" => render_cyber_minimal(target_hwnd, x, y, win_w, win_h, key_type, enabled),
            "NeumorphicKey" => render_neumorphic_key(target_hwnd, x, y, win_w, win_h, key_type, enabled),
            "DynamicIsland" => render_dynamic_island(target_hwnd, x, y, win_w, win_h, key_type, enabled),
            _ => render_caps_notify_modern(target_hwnd, x, y, win_w, win_h, key_type, enabled),
        }
    };

    let mut active_hwnd = hwnd;
    if !render_hud(active_hwnd) {
        destroy();
        active_hwnd = get_or_create_overlay();
        if active_hwnd.0.is_null() || !render_hud(active_hwnd) {
            return;
        }
    }

    unsafe {
        let _ = SetWindowPos(
            active_hwnd,
            HWND_TOPMOST,
            x,
            y,
            win_w,
            win_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
        );
        let _ = KillTimer(active_hwnd, TIMER_ID);
        SetTimer(active_hwnd, TIMER_ID, cfg.overlay_duration_ms, None);
    }
}

fn get_or_create_overlay() -> HWND {
    let raw = OVERLAY_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        let existing = HWND(raw as *mut _);
        if unsafe { IsWindow(existing).as_bool() } {
            return existing;
        }
        OVERLAY_HWND.store(0, Ordering::SeqCst);
    }

    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wndproc),
            hInstance: instance.into(),
            lpszClassName: OVERLAY_CLASS_NAME,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            OVERLAY_CLASS_NAME,
            w!("CapsNotifyHUD"),
            WS_POPUP,
            0,
            0,
            200,
            160,
            None,
            None,
            instance,
            None,
        ).unwrap_or_default();

        if !hwnd.0.is_null() {
            OVERLAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        }

        hwnd
    }
}

pub fn destroy() {
    let raw = OVERLAY_HWND.swap(0, Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(raw as *mut _));
        }
    }
}

unsafe extern "system" fn overlay_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam.0 == TIMER_ID {
                let _ = KillTimer(hwnd, TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            OVERLAY_HWND.store(0, Ordering::SeqCst);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// =========================================================================
// THEME 1 & THEME 5: Glassmorphic Cards (Modern Glass + Crystal Frost)
// =========================================================================
struct GlassCardStyle {
    bg_alpha: f32,
    bg_top: (u8, u8, u8),
    bg_bottom: (u8, u8, u8),
    sheen_boost: f32,
    glow_rgb: (u8, u8, u8),
    glow_strength: f32,
    rim_tl: (u8, u8, u8, f32),
    rim_br: (u8, u8, u8, f32),
    shadow_alpha: f32,
    hdr_color: COLORREF,
    hero_color: COLORREF,
    slash_color: (u8, u8, u8),
    pill_fill: (u8, u8, u8, u8),
    pill_stroke: (u8, u8, u8),
    pill_text: COLORREF,
}

fn render_caps_notify_modern(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
) -> bool {
    let style = if enabled {
        GlassCardStyle {
            bg_alpha: 184.0,
            bg_top: (32, 44, 70),
            bg_bottom: (14, 19, 32),
            sheen_boost: 22.0,
            glow_rgb: (56, 189, 248),
            glow_strength: 0.20,
            rim_tl: (186, 230, 253, 0.56),
            rim_br: (56, 189, 248, 0.24),
            shadow_alpha: 68.0,
            hdr_color: rgb(125, 211, 252),
            hero_color: rgb(255, 255, 255),
            slash_color: (248, 113, 113),
            pill_fill: (56, 189, 248, 56),
            pill_stroke: (96, 165, 250),
            pill_text: rgb(255, 255, 255),
        }
    } else {
        GlassCardStyle {
            bg_alpha: 176.0,
            bg_top: (34, 38, 48),
            bg_bottom: (16, 18, 24),
            sheen_boost: 14.0,
            glow_rgb: (0, 0, 0),
            glow_strength: 0.0,
            rim_tl: (255, 255, 255, 0.24),
            rim_br: (148, 163, 184, 0.11),
            shadow_alpha: 60.0,
            hdr_color: rgb(148, 163, 184),
            hero_color: rgb(203, 213, 225),
            slash_color: (248, 113, 113),
            pill_fill: (148, 163, 184, 28),
            pill_stroke: (100, 116, 139),
            pill_text: rgb(148, 163, 184),
        }
    };
    render_glass_card(hwnd, x, y, w_px, h_px, key_type, enabled, &style)
}

fn render_crystal_frost(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
) -> bool {
    let style = if enabled {
        GlassCardStyle {
            bg_alpha: 204.0,
            bg_top: (252, 253, 255),
            bg_bottom: (224, 235, 250),
            sheen_boost: 16.0,
            glow_rgb: (59, 130, 246),
            glow_strength: 0.12,
            rim_tl: (255, 255, 255, 0.92),
            rim_br: (147, 197, 253, 0.60),
            shadow_alpha: 56.0,
            hdr_color: rgb(37, 99, 235),
            hero_color: rgb(15, 23, 42),
            slash_color: (239, 68, 68),
            pill_fill: (37, 99, 235, 230),
            pill_stroke: (59, 130, 246),
            pill_text: rgb(255, 255, 255),
        }
    } else {
        GlassCardStyle {
            bg_alpha: 196.0,
            bg_top: (244, 247, 251),
            bg_bottom: (219, 226, 236),
            sheen_boost: 12.0,
            glow_rgb: (0, 0, 0),
            glow_strength: 0.0,
            rim_tl: (255, 255, 255, 0.85),
            rim_br: (148, 163, 184, 0.45),
            shadow_alpha: 48.0,
            hdr_color: rgb(100, 116, 139),
            hero_color: rgb(71, 85, 105),
            slash_color: (239, 68, 68),
            pill_fill: (148, 163, 184, 42),
            pill_stroke: (148, 163, 184),
            pill_text: rgb(71, 85, 105),
        }
    };
    render_glass_card(hwnd, x, y, w_px, h_px, key_type, enabled, &style)
}

fn render_glass_card(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
    style: &GlassCardStyle,
) -> bool {
    let w = w_px as usize;
    let h = h_px as usize;

    render_with_dib(hwnd, x, y, w_px, h_px, |hdc_mem, pixels| {
        let pad = 6.0f32;
        let card_w = (w_px as f32) - pad * 2.0;
        let card_h = (h_px as f32) - pad * 2.0;
        let cx = (w_px as f32) / 2.0;
        let cy = (h_px as f32) / 2.0;
        let hw = card_w / 2.0;
        let hh = card_h / 2.0;
        let radius = 24.0f32.min(hw).min(hh);

        for py in 0..h {
            for px in 0..w {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let dist = sd_round_box(fx - cx, fy - cy, hw, hh, radius);
                let idx = (py * w + px) * 4;

                if dist > 0.5 {
                    let sh_dist = sd_round_box(fx - cx, fy - (cy + 1.5), hw, hh, radius);
                    if sh_dist > 0.0 && sh_dist < 6.5 {
                        let k = 1.0 - sh_dist / 6.5;
                        let a = (style.shadow_alpha * k * k) as u8;
                        pixels[idx] = 0;
                        pixels[idx + 1] = 0;
                        pixels[idx + 2] = 0;
                        pixels[idx + 3] = a;
                    }
                    continue;
                }

                let edge = (0.5 - dist).clamp(0.0, 1.0);
                let u = ((fx - pad) / card_w).clamp(0.0, 1.0);
                let v = ((fy - pad) / card_h).clamp(0.0, 1.0);
                let t = (u + v) * 0.5;

                let mut r = style.bg_top.0 as f32 + (style.bg_bottom.0 as f32 - style.bg_top.0 as f32) * t;
                let mut g = style.bg_top.1 as f32 + (style.bg_bottom.1 as f32 - style.bg_top.1 as f32) * t;
                let mut b = style.bg_top.2 as f32 + (style.bg_bottom.2 as f32 - style.bg_top.2 as f32) * t;

                if style.glow_strength > 0.0 {
                    let dx = fx - cx;
                    let dy = fy - (cy - 8.0);
                    let d_glow = (dx * dx + dy * dy).sqrt();
                    let gf = (1.0 - d_glow / 74.0).max(0.0).powi(2) * style.glow_strength;
                    r = r * (1.0 - gf) + style.glow_rgb.0 as f32 * gf;
                    g = g * (1.0 - gf) + style.glow_rgb.1 as f32 * gf;
                    b = b * (1.0 - gf) + style.glow_rgb.2 as f32 * gf;
                }

                let sheen = (1.0 - (u * 0.65 + v * 0.85)).max(0.0).powf(1.8) * style.sheen_boost;
                r = (r + sheen).min(255.0);
                g = (g + sheen).min(255.0);
                b = (b + sheen).min(255.0);

                let mut alpha = style.bg_alpha;
                if dist > -1.35 {
                    let rim_k = (1.0 - (dist + 0.35).abs() / 1.0).clamp(0.0, 1.0);
                    let rim_r = style.rim_tl.0 as f32 * (1.0 - t) + style.rim_br.0 as f32 * t;
                    let rim_g = style.rim_tl.1 as f32 * (1.0 - t) + style.rim_br.1 as f32 * t;
                    let rim_b = style.rim_tl.2 as f32 * (1.0 - t) + style.rim_br.2 as f32 * t;
                    let rim_a = (style.rim_tl.3 * (1.0 - t) + style.rim_br.3 * t) * rim_k;
                    r = r * (1.0 - rim_a) + rim_r * rim_a;
                    g = g * (1.0 - rim_a) + rim_g * rim_a;
                    b = b * (1.0 - rim_a) + rim_b * rim_a;
                    alpha = alpha + (255.0 - alpha) * rim_a * 0.6;
                }

                let a_byte = (alpha * edge).clamp(0.0, 255.0) as u8;
                let a_norm = a_byte as f32 / 255.0;
                pixels[idx] = ((b * a_norm) as u8).min(a_byte);
                pixels[idx + 1] = ((g * a_norm) as u8).min(a_byte);
                pixels[idx + 2] = ((r * a_norm) as u8).min(a_byte);
                pixels[idx + 3] = a_byte;
            }
        }

        // Diagonal slash through 123 / SCR when OFF
        if !enabled && (key_type == "Num" || key_type == "Scroll") {
            draw_line(
                pixels, w, h, 48.0, 90.0, 104.0, 52.0, 3.4,
                style.slash_color.0, style.slash_color.1, style.slash_color.2,
            );
        }

        // Bottom Status Capsule Pill ("[ ● ON ]" / "[ ○ OFF ]")
        let pill_w = 68.0f32;
        let pill_h = 24.0f32;
        let pill_x = ((w_px as f32) - pill_w) / 2.0;
        let pill_y = 108.0f32;
        let pill_rad = pill_h / 2.0;

        draw_solid_round_rect(
            pixels, w, h, pill_x, pill_y, pill_x + pill_w, pill_y + pill_h, pill_rad,
            style.pill_fill.0, style.pill_fill.1, style.pill_fill.2, style.pill_fill.3,
        );
        draw_round_rect_stroke(
            pixels, w, h, pill_x, pill_y, pill_x + pill_w, pill_y + pill_h, pill_rad,
            1.1, style.pill_stroke.0, style.pill_stroke.1, style.pill_stroke.2,
        );

        let bg_snapshot = pixels.to_vec();

        let header_text = match key_type {
            "Caps" => "CAPS LOCK",
            "Num" => "NUM LOCK",
            _ => "SCROLL LOCK",
        };
        let (center_text, font_size, is_bold) = hero_glyph_spec(key_type, enabled, (38, 34, 38, 36, 32));
        let status_str = if enabled { "● ON" } else { "○ OFF" };

        unsafe {
            draw_centered_text(
                hdc_mem, header_text, 12, FW_SEMIBOLD.0 as i32, style.hdr_color,
                RECT { left: 12, top: 20, right: w_px - 12, bottom: 36 },
            );
            draw_centered_text(
                hdc_mem, center_text, font_size,
                if is_bold { FW_BOLD.0 as i32 } else { FW_SEMIBOLD.0 as i32 },
                style.hero_color,
                RECT { left: 12, top: 40, right: w_px - 12, bottom: 100 },
            );
            draw_centered_text(
                hdc_mem, status_str, 12,
                if enabled { FW_BOLD.0 as i32 } else { FW_SEMIBOLD.0 as i32 },
                style.pill_text,
                RECT {
                    left: pill_x as i32,
                    top: pill_y as i32,
                    right: (pill_x + pill_w) as i32,
                    bottom: (pill_y + pill_h) as i32,
                },
            );
        }

        composite_gdi_text_onto_glass(pixels, &bg_snapshot);
    })
}

// =========================================================================
// THEME 6: HaloRing — Circular smoked-glass medallion with luminous ring
// =========================================================================
fn render_halo_ring(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
) -> bool {
    let w = w_px as usize;
    let h = h_px as usize;

    render_with_dib(hwnd, x, y, w_px, h_px, |hdc_mem, pixels| {
        let cx = (w_px as f32) / 2.0;
        let cy = (h_px as f32) / 2.0;
        let radius = 60.0f32;

        for py in 0..h {
            for px in 0..w {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let dx = fx - cx;
                let dy = fy - cy;
                let r_dist = (dx * dx + dy * dy).sqrt();
                let dist = r_dist - radius;
                let idx = (py * w + px) * 4;
                let u = ((fx - (cx - radius)) / (radius * 2.0)).clamp(0.0, 1.0);
                let v = ((fy - (cy - radius)) / (radius * 2.0)).clamp(0.0, 1.0);
                let grad_t = (u * 0.65 + v * 0.35).clamp(0.0, 1.0);

                if dist > 0.5 {
                    if enabled && dist < 10.0 {
                        let k = (1.0 - dist / 10.0).powi(2);
                        let a_byte = (62.0 * k) as u8;
                        let a_norm = a_byte as f32 / 255.0;
                        let gr = 167.0 * (1.0 - grad_t) + 56.0 * grad_t;
                        let gg = 139.0 * (1.0 - grad_t) + 189.0 * grad_t;
                        let gb = 250.0 * (1.0 - grad_t) + 248.0 * grad_t;
                        pixels[idx] = ((gb * a_norm) as u8).min(a_byte);
                        pixels[idx + 1] = ((gg * a_norm) as u8).min(a_byte);
                        pixels[idx + 2] = ((gr * a_norm) as u8).min(a_byte);
                        pixels[idx + 3] = a_byte;
                    } else if !enabled && dist < 6.5 {
                        let k = (1.0 - dist / 6.5).powi(2);
                        pixels[idx + 3] = (46.0 * k) as u8;
                    }
                    continue;
                }

                let edge = (0.5 - dist).clamp(0.0, 1.0);
                let rad_t = (r_dist / radius).clamp(0.0, 1.0);
                let mut r = if enabled { 28.0 - 14.0 * rad_t } else { 26.0 - 11.0 * rad_t };
                let mut g = if enabled { 34.0 - 16.0 * rad_t } else { 29.0 - 12.0 * rad_t };
                let mut b = if enabled { 48.0 - 20.0 * rad_t } else { 36.0 - 14.0 * rad_t };

                let sheen = (1.0 - (u * 0.5 + v * 0.9)).max(0.0).powf(2.0) * 14.0;
                r += sheen;
                g += sheen;
                b += sheen;

                let mut alpha = 190.0f32;
                let ring_w = if enabled { 3.4 } else { 2.2 };
                if dist > -(ring_w + 0.6) {
                    let ring_center = -(ring_w * 0.5);
                    let ring_dist = (dist - ring_center).abs();
                    let ring_k = (1.0 - (ring_dist - (ring_w * 0.5 - 0.5)).max(0.0)).clamp(0.0, 1.0);
                    let (rr, rg, rb) = if enabled {
                        (
                            167.0 * (1.0 - grad_t) + 56.0 * grad_t,
                            139.0 * (1.0 - grad_t) + 189.0 * grad_t,
                            250.0 * (1.0 - grad_t) + 248.0 * grad_t,
                        )
                    } else {
                        (71.0, 85.0, 105.0)
                    };
                    r = r * (1.0 - ring_k) + rr * ring_k;
                    g = g * (1.0 - ring_k) + rg * ring_k;
                    b = b * (1.0 - ring_k) + rb * ring_k;
                    alpha = alpha + (255.0 - alpha) * ring_k;
                }

                let a_byte = (alpha * edge).clamp(0.0, 255.0) as u8;
                let a_norm = a_byte as f32 / 255.0;
                pixels[idx] = ((b * a_norm) as u8).min(a_byte);
                pixels[idx + 1] = ((g * a_norm) as u8).min(a_byte);
                pixels[idx + 2] = ((r * a_norm) as u8).min(a_byte);
                pixels[idx + 3] = a_byte;
            }
        }

        if !enabled && (key_type == "Num" || key_type == "Scroll") {
            draw_line(pixels, w, h, 45.0, 86.0, 99.0, 50.0, 3.2, 248, 113, 113);
        }

        let bg_snapshot = pixels.to_vec();

        let header_text = match key_type {
            "Caps" => "CAPS",
            "Num" => "NUM",
            _ => "SCR",
        };
        let (center_text, font_size, is_bold) = hero_glyph_spec(key_type, enabled, (36, 32, 36, 34, 30));
        let status_str = if enabled { "● ON" } else { "○ OFF" };

        unsafe {
            draw_centered_text(
                hdc_mem, header_text, 11, FW_SEMIBOLD.0 as i32,
                if enabled { rgb(125, 211, 252) } else { rgb(148, 163, 184) },
                RECT { left: 20, top: 24, right: w_px - 20, bottom: 38 },
            );
            draw_centered_text(
                hdc_mem, center_text, font_size,
                if is_bold { FW_BOLD.0 as i32 } else { FW_SEMIBOLD.0 as i32 },
                if enabled { rgb(255, 255, 255) } else { rgb(203, 213, 225) },
                RECT { left: 18, top: 42, right: w_px - 18, bottom: 96 },
            );
            draw_centered_text(
                hdc_mem, status_str, 12,
                if enabled { FW_BOLD.0 as i32 } else { FW_SEMIBOLD.0 as i32 },
                if enabled { rgb(167, 243, 208) } else { rgb(148, 163, 184) },
                RECT { left: 26, top: 98, right: w_px - 26, bottom: 118 },
            );
        }

        composite_gdi_text_onto_glass(pixels, &bg_snapshot);
    })
}

#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

#[inline]
fn sd_round_box(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    let ext_x = qx.max(0.0);
    let ext_y = qy.max(0.0);
    (ext_x * ext_x + ext_y * ext_y).sqrt() + qx.max(qy).min(0.0) - r
}

fn hero_glyph_spec(key_type: &str, enabled: bool, sizes: (i32, i32, i32, i32, i32)) -> (&'static str, i32, bool) {
    match key_type {
        "Caps" => {
            if enabled { ("ABC", sizes.0, true) } else { ("abc", sizes.1, false) }
        }
        "Num" => {
            if enabled { ("123", sizes.2, true) } else { ("123", sizes.3, false) }
        }
        _ => ("SCR", sizes.4, enabled),
    }
}

unsafe fn draw_centered_text(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    size: i32,
    weight: i32,
    color: COLORREF,
    mut rect: RECT,
) {
    let font = CreateFontW(size, 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 4, 0, w!("Segoe UI"));
    let old_font = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    DrawTextW(hdc, &mut wide, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, old_font);
    let _ = DeleteObject(font);
}

fn composite_gdi_text_onto_glass(pixels: &mut [u8], bg_snapshot: &[u8]) {
    for (p, bg) in pixels.chunks_exact_mut(4).zip(bg_snapshot.chunks_exact(4)) {
        if bg[3] == 0 {
            p[3] = 0;
            continue;
        }
        if p[0] == bg[0] && p[1] == bg[1] && p[2] == bg[2] {
            p[3] = bg[3];
            continue;
        }
        let db = (p[0] as i32 - bg[0] as i32).abs();
        let dg = (p[1] as i32 - bg[1] as i32).abs();
        let dr = (p[2] as i32 - bg[2] as i32).abs();
        let t = (db.max(dg).max(dr) as f32 / 110.0).clamp(0.0, 1.0);
        let new_a = (bg[3] as f32 + (255.0 - bg[3] as f32) * t).round() as u8;
        p[3] = new_a.max(p[0]).max(p[1]).max(p[2]);
    }
}

fn render_with_dib<F>(hwnd: HWND, x: i32, y: i32, w_px: i32, h_px: i32, draw_fn: F) -> bool
where
    F: FnOnce(windows::Win32::Graphics::Gdi::HDC, &mut [u8]),
{
    let w = w_px as usize;
    let h = h_px as usize;

    unsafe {
        let hdc_screen = windows::Win32::Graphics::Gdi::GetDC(None);
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_px,
                biHeight: -h_px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut p_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut p_bits, None, 0).unwrap_or_default();
        if hbmp.0.is_null() || p_bits.is_null() {
            let _ = DeleteDC(hdc_mem);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
            return false;
        }

        let old_bmp = SelectObject(hdc_mem, hbmp);
        let _ = SetBkMode(hdc_mem, TRANSPARENT);
        let pixels = std::slice::from_raw_parts_mut(p_bits as *mut u8, w * h * 4);
        draw_fn(hdc_mem, pixels);
        commit_layered_window(hwnd, x, y, w_px, h_px, hdc_mem, old_bmp, hbmp, hdc_screen)
    }
}

// =========================================================================
// THEME 2: CyberMinimal — Sleek compact tech pill
// =========================================================================
fn render_cyber_minimal(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
) -> bool {
    let w = w_px as usize;
    let h = h_px as usize;

    unsafe {
        let hdc_screen = windows::Win32::Graphics::Gdi::GetDC(None);
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_px,
                biHeight: -h_px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut p_bits, None, 0).unwrap_or_default();
        if hbmp.0.is_null() || p_bits.is_null() {
            let _ = DeleteDC(hdc_mem);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
            return false;
        }
        let old_bmp = SelectObject(hdc_mem, hbmp);
        let pixels = std::slice::from_raw_parts_mut(p_bits as *mut u8, w * h * 4);

        // Background: Compact capsule (radius 18px)
        let rad = (h_px as f32) * 0.28;
        draw_base_rounded_background(pixels, w, h, rad, 252.0, 10, 12, 16);

        let (border_r, border_g, border_b) = if enabled { (56u8, 189u8, 248u8) } else { (51u8, 65u8, 85u8) };
        draw_round_rect_stroke(pixels, w, h, 1.5, 1.5, (w_px as f32) - 1.5, (h_px as f32) - 1.5, rad - 1.0, 1.4, border_r, border_g, border_b);

        // Left Icon
        let icon_x = 24.0f32;
        let icon_y = (h_px as f32) * 0.5;
        match key_type {
            "Caps" => {
                draw_line(pixels, w, h, icon_x - 7.0, icon_y + 4.0, icon_x, icon_y - 4.0, 2.8, border_r, border_g, border_b);
                draw_line(pixels, w, h, icon_x, icon_y - 4.0, icon_x + 7.0, icon_y + 4.0, 2.8, border_r, border_g, border_b);
            }
            "Num" => {
                draw_solid_circle(pixels, w, h, icon_x, icon_y, 4.5, border_r, border_g, border_b);
            }
            _ => {
                draw_line(pixels, w, h, icon_x, icon_y - 6.0, icon_x, icon_y + 6.0, 2.5, border_r, border_g, border_b);
            }
        }

        // Center Text
        let txt = match key_type {
            "Caps" => if enabled { "ABC" } else { "abc" },
            "Num" => "123",
            _ => if enabled { "SCR" } else { "scr" },
        };

        let font = CreateFontW(22, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
        let old_f = SelectObject(hdc_mem, font);
        let _ = SetBkMode(hdc_mem, TRANSPARENT);
        SetTextColor(hdc_mem, COLORREF(0x00FFFFFF));

        let mut rect_txt = RECT { left: 46, top: 12, right: 104, bottom: h_px - 12 };
        let wide: Vec<u16> = txt.encode_utf16().collect();
        DrawTextW(hdc_mem, &mut wide.clone(), &mut rect_txt, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc_mem, old_f);
        let _ = DeleteObject(font);

        if !enabled && (key_type == "Num" || key_type == "Scroll") {
            draw_line(pixels, w, h, 52.0, 44.0, 98.0, 20.0, 2.8, 226, 75, 75);
        }

        // Right Tag: [ ON ] / [ OFF ]
        let font_tag = CreateFontW(14, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
        let old_f2 = SelectObject(hdc_mem, font_tag);
        let tag_str = if enabled { "ON" } else { "OFF" };
        let tag_color = if enabled { COLORREF(0x00F8BD38) } else { COLORREF(0x0094A3B8) };
        SetTextColor(hdc_mem, tag_color);

        let mut rect_tag = RECT { left: 108, top: 16, right: w_px - 14, bottom: h_px - 16 };
        let wide_tag: Vec<u16> = tag_str.encode_utf16().collect();
        DrawTextW(hdc_mem, &mut wide_tag.clone(), &mut rect_tag, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc_mem, old_f2);
        let _ = DeleteObject(font_tag);

        fix_gdi_text_alpha(pixels, w, h, rad);
        commit_layered_window(hwnd, x, y, w_px, h_px, hdc_mem, old_bmp, hbmp, hdc_screen)
    }
}

// =========================================================================
// THEME 3: NeumorphicKey — Tactile 3D physical keycap
// =========================================================================
fn render_neumorphic_key(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
) -> bool {
    let w = w_px as usize;
    let h = h_px as usize;

    unsafe {
        let hdc_screen = windows::Win32::Graphics::Gdi::GetDC(None);
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_px,
                biHeight: -h_px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut p_bits, None, 0).unwrap_or_default();
        if hbmp.0.is_null() || p_bits.is_null() {
            let _ = DeleteDC(hdc_mem);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
            return false;
        }
        let old_bmp = SelectObject(hdc_mem, hbmp);
        let pixels = std::slice::from_raw_parts_mut(p_bits as *mut u8, w * h * 4);

        // Base plate (Dark charcoal #121418, alpha 252)
        let rad = (h_px as f32) * 0.16;
        draw_base_rounded_background(pixels, w, h, rad, 252.0, 16, 18, 22);

        // 3D Keycap bevel (size ~96x96)
        let km = 18.0f32;
        let kr = 14.0f32;
        // Keycap body fill
        draw_solid_round_rect(pixels, w, h, km, km, (w_px as f32) - km, (h_px as f32) - km, kr, 32, 36, 46, 255);
        // Highlight top rim
        draw_round_rect_stroke(pixels, w, h, km, km, (w_px as f32) - km, (h_px as f32) - km, kr, 1.6, 68, 76, 94);

        // LED Indicator on keycap
        let led_x = km + 14.0;
        let led_y = km + 14.0;
        let (lr, lg, lb) = if enabled { (56u8, 189u8, 248u8) } else { (64u8, 72u8, 88u8) };
        draw_solid_circle(pixels, w, h, led_x, led_y, 4.2, lr, lg, lb);

        // Center Text
        let txt = match key_type {
            "Caps" => if enabled { "ABC" } else { "abc" },
            "Num" => "123",
            _ => if enabled { "SCR" } else { "scr" },
        };

        let font = CreateFontW(30, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
        let old_f = SelectObject(hdc_mem, font);
        let _ = SetBkMode(hdc_mem, TRANSPARENT);
        SetTextColor(hdc_mem, COLORREF(0x00FFFFFF));

        let mut rect_txt = RECT { left: km as i32, top: (km + 10.0) as i32, right: (w_px as f32 - km) as i32, bottom: (h_px as f32 - km) as i32 };
        let wide: Vec<u16> = txt.encode_utf16().collect();
        DrawTextW(hdc_mem, &mut wide.clone(), &mut rect_txt, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc_mem, old_f);
        let _ = DeleteObject(font);

        if !enabled && (key_type == "Num" || key_type == "Scroll") {
            draw_line(pixels, w, h, km + 12.0, (h_px as f32) - km - 14.0, (w_px as f32) - km - 12.0, km + 14.0, 3.8, 226, 75, 75);
        }

        fix_gdi_text_alpha(pixels, w, h, rad);
        commit_layered_window(hwnd, x, y, w_px, h_px, hdc_mem, old_bmp, hbmp, hdc_screen)
    }
}

// =========================================================================
// THEME 4: DynamicIsland — Fluid rounded capsule
// =========================================================================
fn render_dynamic_island(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    key_type: &str,
    enabled: bool,
) -> bool {
    let w = w_px as usize;
    let h = h_px as usize;

    unsafe {
        let hdc_screen = windows::Win32::Graphics::Gdi::GetDC(None);
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w_px,
                biHeight: -h_px,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut p_bits, None, 0).unwrap_or_default();
        if hbmp.0.is_null() || p_bits.is_null() {
            let _ = DeleteDC(hdc_mem);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
            return false;
        }
        let old_bmp = SelectObject(hdc_mem, hbmp);
        let pixels = std::slice::from_raw_parts_mut(p_bits as *mut u8, w * h * 4);

        // Piano black capsule (radius = height/2 = 34px)
        let rad = (h_px as f32) / 2.0;
        draw_base_rounded_background(pixels, w, h, rad, 252.0, 8, 9, 12);
        draw_round_rect_stroke(pixels, w, h, 1.5, 1.5, (w_px as f32) - 1.5, (h_px as f32) - 1.5, rad - 1.0, 1.2, 45, 52, 66);

        // Left Jewel Dot
        let dot_x = 26.0f32;
        let dot_y = (h_px as f32) * 0.5;
        let (dr, dg, db) = if enabled { (34u8, 197u8, 94u8) } else { (100u8, 116u8, 139u8) };
        draw_solid_circle(pixels, w, h, dot_x, dot_y, 5.0, dr, dg, db);

        // Center text
        let txt = match key_type {
            "Caps" => if enabled { "ABC" } else { "abc" },
            "Num" => "123",
            _ => if enabled { "SCR" } else { "scr" },
        };

        let font = CreateFontW(23, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
        let old_f = SelectObject(hdc_mem, font);
        let _ = SetBkMode(hdc_mem, TRANSPARENT);
        SetTextColor(hdc_mem, COLORREF(0x00FFFFFF));

        let mut rect_txt = RECT { left: 44, top: 8, right: 104, bottom: h_px - 8 };
        let wide: Vec<u16> = txt.encode_utf16().collect();
        DrawTextW(hdc_mem, &mut wide.clone(), &mut rect_txt, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc_mem, old_f);
        let _ = DeleteObject(font);

        if !enabled && (key_type == "Num" || key_type == "Scroll") {
            draw_line(pixels, w, h, 48.0, 48.0, 100.0, 20.0, 2.8, 226, 75, 75);
        }

        // Right Status Pill
        let font_pill = CreateFontW(14, 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
        let old_f2 = SelectObject(hdc_mem, font_pill);
        let status_str = if enabled { "ON" } else { "OFF" };
        let status_color = if enabled { COLORREF(0x005EDB22) } else { COLORREF(0x008B9AA9) };
        SetTextColor(hdc_mem, status_color);

        let mut rect_pill = RECT { left: 106, top: 12, right: w_px - 14, bottom: h_px - 12 };
        let wide_s: Vec<u16> = status_str.encode_utf16().collect();
        DrawTextW(hdc_mem, &mut wide_s.clone(), &mut rect_pill, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc_mem, old_f2);
        let _ = DeleteObject(font_pill);

        fix_gdi_text_alpha(pixels, w, h, rad);
        commit_layered_window(hwnd, x, y, w_px, h_px, hdc_mem, old_bmp, hbmp, hdc_screen)
    }
}

// =========================================================================
// Drawing & Layering primitives
// =========================================================================

fn draw_base_rounded_background(
    pixels: &mut [u8],
    w: usize,
    h: usize,
    radius: f32,
    alpha: f32,
    r_val: u8,
    g_val: u8,
    b_val: u8,
) {
    let cx = (w as f32) / 2.0;
    let cy = (h as f32) / 2.0;
    let hw = cx;
    let hh = cy;
    let safe_r = radius.min(hw).min(hh);

    for py in 0..h {
        for px in 0..w {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;

            let qx = (fx - cx).abs() - (hw - safe_r);
            let qy = (fy - cy).abs() - (hh - safe_r);
            let ext_x = qx.max(0.0);
            let ext_y = qy.max(0.0);
            let dist = (ext_x * ext_x + ext_y * ext_y).sqrt() + qx.max(qy).min(0.0) - safe_r;

            let factor = if dist <= -0.5 {
                1.0
            } else if dist < 0.5 {
                (0.5 - dist).clamp(0.0, 1.0)
            } else {
                0.0
            };

            if factor > 0.0 {
                let a = (alpha * factor) as u8;
                let r = ((r_val as f32 * (a as f32 / 255.0)) as u8).min(255);
                let g = ((g_val as f32 * (a as f32 / 255.0)) as u8).min(255);
                let b = ((b_val as f32 * (a as f32 / 255.0)) as u8).min(255);

                let idx = (py * w + px) * 4;
                pixels[idx] = b;
                pixels[idx + 1] = g;
                pixels[idx + 2] = r;
                pixels[idx + 3] = a;
            }
        }
    }
}

fn draw_round_rect_stroke(
    pixels: &mut [u8],
    w: usize,
    h: usize,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    stroke_w: f32,
    r: u8,
    g: u8,
    b: u8,
) {
    let half_s = stroke_w / 2.0;
    let min_x = (left - stroke_w - 1.0).max(0.0) as usize;
    let max_x = (right + stroke_w + 1.0).min(w as f32 - 1.0) as usize;
    let min_y = (top - stroke_w - 1.0).max(0.0) as usize;
    let max_y = (bottom + stroke_w + 1.0).min(h as f32 - 1.0) as usize;

    let cx = (left + right) / 2.0;
    let cy = (top + bottom) / 2.0;
    let hw = (right - left) / 2.0;
    let hh = (bottom - top) / 2.0;
    let safe_r = radius.min(hw).min(hh);

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;

            let qx = (fx - cx).abs() - (hw - safe_r);
            let qy = (fy - cy).abs() - (hh - safe_r);
            let ext_x = qx.max(0.0);
            let ext_y = qy.max(0.0);
            let dist = (ext_x * ext_x + ext_y * ext_y).sqrt() + qx.max(qy).min(0.0) - safe_r;

            let edge_dist = dist.abs();
            if edge_dist <= half_s + 0.8 {
                let alpha_val = if edge_dist <= half_s - 0.3 {
                    1.0
                } else {
                    ((half_s + 0.8 - edge_dist) / 1.1).clamp(0.0, 1.0)
                };
                blend_pixel(pixels, w, h, px, py, r, g, b, alpha_val);
            }
        }
    }
}

fn draw_solid_round_rect(
    pixels: &mut [u8],
    w: usize,
    h: usize,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    r: u8,
    g: u8,
    b: u8,
    alpha: u8,
) {
    let min_x = left.max(0.0) as usize;
    let max_x = right.min(w as f32 - 1.0) as usize;
    let min_y = top.max(0.0) as usize;
    let max_y = bottom.min(h as f32 - 1.0) as usize;

    let cx = (left + right) / 2.0;
    let cy = (top + bottom) / 2.0;
    let hw = (right - left) / 2.0;
    let hh = (bottom - top) / 2.0;
    let safe_r = radius.min(hw).min(hh);
    let base_a = alpha as f32 / 255.0;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;

            let qx = (fx - cx).abs() - (hw - safe_r);
            let qy = (fy - cy).abs() - (hh - safe_r);
            let ext_x = qx.max(0.0);
            let ext_y = qy.max(0.0);
            let dist = (ext_x * ext_x + ext_y * ext_y).sqrt() + qx.max(qy).min(0.0) - safe_r;

            if dist <= 0.5 {
                let factor = if dist <= -0.5 {
                    1.0
                } else {
                    (0.5 - dist).clamp(0.0, 1.0)
                };
                blend_pixel(pixels, w, h, px, py, r, g, b, base_a * factor);
            }
        }
    }
}

fn draw_line(
    pixels: &mut [u8],
    w: usize,
    h: usize,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    stroke_w: f32,
    r: u8,
    g: u8,
    b: u8,
) {
    let half_s = stroke_w / 2.0;
    let min_x = (x1.min(x2) - stroke_w).max(0.0) as usize;
    let max_x = (x1.max(x2) + stroke_w).min(w as f32 - 1.0) as usize;
    let min_y = (y1.min(y2) - stroke_w).max(0.0) as usize;
    let max_y = (y1.max(y2) + stroke_w).min(h as f32 - 1.0) as usize;

    let line_dx = x2 - x1;
    let line_dy = y2 - y1;
    let line_len_sq = line_dx * line_dx + line_dy * line_dy;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let fx = px as f32;
            let fy = py as f32;

            let t = if line_len_sq > 0.0 {
                (((fx - x1) * line_dx + (fy - y1) * line_dy) / line_len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let proj_x = x1 + t * line_dx;
            let proj_y = y1 + t * line_dy;
            let dist = ((fx - proj_x) * (fx - proj_x) + (fy - proj_y) * (fy - proj_y)).sqrt();

            if dist <= half_s + 0.8 {
                let alpha_val = if dist <= half_s - 0.4 {
                    1.0
                } else {
                    ((half_s + 0.8 - dist) / 1.2).clamp(0.0, 1.0)
                };
                blend_pixel(pixels, w, h, px, py, r, g, b, alpha_val);
            }
        }
    }
}

fn draw_solid_circle(
    pixels: &mut [u8],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    r: u8,
    g: u8,
    b: u8,
) {
    let min_x = (cx - radius - 1.0).max(0.0) as usize;
    let max_x = (cx + radius + 1.0).min(w as f32 - 1.0) as usize;
    let min_y = (cy - radius - 1.0).max(0.0) as usize;
    let max_y = (cy + radius + 1.0).min(h as f32 - 1.0) as usize;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let fx = px as f32;
            let fy = py as f32;
            let dist = ((fx - cx) * (fx - cx) + (fy - cy) * (fy - cy)).sqrt();

            if dist <= radius + 0.8 {
                let alpha_val = if dist <= radius - 0.4 {
                    1.0
                } else {
                    ((radius + 0.8 - dist) / 1.2).clamp(0.0, 1.0)
                };
                blend_pixel(pixels, w, h, px, py, r, g, b, alpha_val);
            }
        }
    }
}

#[inline]
fn blend_pixel(pixels: &mut [u8], w: usize, _h: usize, x: usize, y: usize, r: u8, g: u8, b: u8, alpha: f32) {
    let idx = (y * w + x) * 4;
    let a_byte = (255.0 * alpha) as u8;
    let premul_r = ((r as f32 * alpha) as u8).min(255);
    let premul_g = ((g as f32 * alpha) as u8).min(255);
    let premul_b = ((b as f32 * alpha) as u8).min(255);

    let cur_a = pixels[idx + 3] as f32 / 255.0;
    let new_a = alpha + cur_a * (1.0 - alpha);

    if new_a > 0.0 {
        pixels[idx] = (premul_b as f32 + pixels[idx] as f32 * (1.0 - alpha)).min(255.0) as u8;
        pixels[idx + 1] = (premul_g as f32 + pixels[idx + 1] as f32 * (1.0 - alpha)).min(255.0) as u8;
        pixels[idx + 2] = (premul_r as f32 + pixels[idx + 2] as f32 * (1.0 - alpha)).min(255.0) as u8;
        pixels[idx + 3] = (new_a * 255.0).max(a_byte as f32).min(255.0) as u8;
    }
}

fn fix_gdi_text_alpha(pixels: &mut [u8], w: usize, h: usize, bg_radius: f32) {
    let cx = (w as f32) / 2.0;
    let cy = (h as f32) / 2.0;
    let hw = cx;
    let hh = cy;
    let safe_r = bg_radius.min(hw).min(hh);

    for py in 0..h {
        for px in 0..w {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;

            let qx = (fx - cx).abs() - (hw - safe_r);
            let qy = (fy - cy).abs() - (hh - safe_r);
            let ext_x = qx.max(0.0);
            let ext_y = qy.max(0.0);
            let dist = (ext_x * ext_x + ext_y * ext_y).sqrt() + qx.max(qy).min(0.0) - safe_r;

            let idx = (py * w + px) * 4;
            if dist <= -0.5 {
                pixels[idx + 3] = 252;
            } else if dist < 0.5 {
                let factor = (0.5 - dist).clamp(0.0, 1.0);
                pixels[idx + 3] = ((252.0 * factor) as u8).max(pixels[idx + 3]);
            }
        }
    }
}

unsafe fn commit_layered_window(
    hwnd: HWND,
    x: i32,
    y: i32,
    w_px: i32,
    h_px: i32,
    hdc_mem: windows::Win32::Graphics::Gdi::HDC,
    old_bmp: windows::Win32::Graphics::Gdi::HGDIOBJ,
    hbmp: windows::Win32::Graphics::Gdi::HBITMAP,
    hdc_screen: windows::Win32::Graphics::Gdi::HDC,
) -> bool {
    let pt_dst = POINT { x, y };
    let pt_src = POINT { x: 0, y: 0 };
    let sz = SIZE { cx: w_px, cy: h_px };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    let ok = UpdateLayeredWindow(
        hwnd, None, Some(&pt_dst), Some(&sz), hdc_mem, Some(&pt_src), COLORREF(0), Some(&blend), ULW_ALPHA,
    ).is_ok();

    SelectObject(hdc_mem, old_bmp);
    let _ = DeleteObject(hbmp);
    let _ = DeleteDC(hdc_mem);
    windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
    ok
}
