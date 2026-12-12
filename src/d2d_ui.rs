use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::state::{
    clamp01, ModeCardMeta, BG_BTN, BG_BTN_HOVER, BG_CARD, BG_CARD_HI, BG_INSET, BLUE_BG, BORDER,
    BORDER_HI, CYAN, CYAN_HI, RIM_TOP, TEXT_MAIN, TEXT_MUTED, TEXT_SUB,
};

#[derive(Clone, Copy, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }

    pub fn inset(self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: (self.w - d * 2.0).max(0.0),
            h: (self.h - d * 2.0).max(0.0),
        }
    }
}

pub fn hex_rgb(hex: u32) -> (f32, f32, f32) {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;
    (r, g, b)
}

pub fn col_hex(hex: u32, a: f32) -> D2D1_COLOR_F {
    let (r, g, b) = hex_rgb(hex);
    D2D1_COLOR_F { r, g, b, a }
}

pub fn col_rgb(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn lerp_rgb_f(c1: (f32, f32, f32), c2: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    let t = clamp01(t);
    (
        c1.0 + (c2.0 - c1.0) * t,
        c1.1 + (c2.1 - c1.1) * t,
        c1.2 + (c2.2 - c1.2) * t,
    )
}

pub fn blend_hex_col(c1: u32, c2: u32, t: f32, a: f32) -> D2D1_COLOR_F {
    let (r, g, b) = lerp_rgb_f(hex_rgb(c1), hex_rgb(c2), t);
    D2D1_COLOR_F { r, g, b, a }
}

pub fn palette_sample(stops: &[(f32, u32)], t: f32) -> (f32, f32, f32) {
    let t = clamp01(t);
    for win in stops.windows(2) {
        let (p0, c0) = win[0];
        let (p1, c1) = win[1];
        if t <= p1 {
            let local = if p1 <= p0 { 0.0 } else { (t - p0) / (p1 - p0) };
            return lerp_rgb_f(hex_rgb(c0), hex_rgb(c1), local);
        }
    }
    hex_rgb(stops.last().map(|s| s.1).unwrap_or(0xffffff))
}

pub fn enable_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn detect_dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let raw = if dpi > 0 { (dpi as f32 / 96.0).max(1.0) } else { 1.0 };
        let screen_h = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN);
        let capped = if screen_h > 0 {
            let max_s = (screen_h as f32 * 0.88) / 735.0;
            raw.min(max_s.max(0.85))
        } else {
            raw
        };
        (capped * 100.0).round() / 100.0
    }
}

pub fn apply_dark_titlebar(hwnd: HWND) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(20),
            &dark as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(19),
            &dark as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let caption_color: u32 = 0x0012_0B09;
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(35),
            &caption_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let text_color: u32 = 0x00F0_E8E2;
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(36),
            &text_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let corner_round: i32 = 2;
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(33),
            &corner_round as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

pub fn get_window_refresh_hz(hwnd: HWND) -> u32 {
    unsafe {
        let mut dev_name_buf: Option<[u16; 32]> = None;
        if !hwnd.0.is_null() {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if !hmon.0.is_null() {
                let mut mi: MONITORINFOEXW = std::mem::zeroed();
                mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
                if GetMonitorInfoW(hmon, &mut mi as *mut _ as *mut _).as_bool() {
                    dev_name_buf = Some(mi.szDevice);
                }
            }
        }
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let dev_ptr = dev_name_buf
            .as_ref()
            .map(|b| PCWSTR(b.as_ptr()))
            .unwrap_or(PCWSTR::null());
        if EnumDisplaySettingsW(dev_ptr, ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            let hz = dm.dmDisplayFrequency;
            if (24..=500).contains(&hz) {
                return hz;
            }
        }
    }
    60
}

pub fn clamp_to_virtual_screen(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw <= 0 || vh <= 0 {
            return (x, y);
        }
        let nx = x.clamp(vx - w / 3, vx + vw - (w * 2) / 3);
        let ny = y.clamp(vy - h / 4, vy + vh - (h * 3) / 4);
        (nx, ny)
    }
}

pub struct UiFonts {
    pub dwrite: IDWriteFactory,
    pub h2: IDWriteTextFormat,
    pub body_b: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub small_b: IDWriteTextFormat,
    pub tiny: IDWriteTextFormat,
    pub num_md: IDWriteTextFormat,
    pub mono_sm: IDWriteTextFormat,
    pub scale: f32,
}

impl UiFonts {
    pub fn new(dwrite: IDWriteFactory, scale: f32) -> windows::core::Result<Self> {
        let s = |px: f32| (px * scale).max(9.0);
        let make = |family: PCWSTR,
                    size: f32,
                    weight,
                    h_align,
                    v_align,
                    wrap|
         -> windows::core::Result<IDWriteTextFormat> {
            unsafe {
                let fmt = dwrite.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )?;
                fmt.SetTextAlignment(h_align)?;
                fmt.SetParagraphAlignment(v_align)?;
                fmt.SetWordWrapping(wrap)?;
                Ok(fmt)
            }
        };

        let ui = w!("Microsoft YaHei UI");
        let num = w!("Bahnschrift");
        let mono = w!("Consolas");

        Ok(Self {
            h2: make(ui, s(13.0), DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            body_b: make(ui, s(12.2), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            small: make(ui, s(11.2), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            small_b: make(ui, s(11.2), DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            tiny: make(ui, s(10.2), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            num_md: make(num, s(13.2), DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP)?,
            mono_sm: make(mono, s(11.0), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_WORD_WRAPPING_WRAP)?,
            dwrite,
            scale,
        })
    }

    pub fn measure_width(&self, fmt: &IDWriteTextFormat, text: &str) -> f32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            if let Ok(layout) = self.dwrite.CreateTextLayout(&wide, fmt, 2000.0, 100.0) {
                let mut m = std::mem::zeroed();
                if layout.GetMetrics(&mut m).is_ok() {
                    return m.widthIncludingTrailingWhitespace;
                }
            }
        }
        (text.chars().count() as f32) * 8.0 * self.scale
    }
}

pub fn create_d2d_factory() -> windows::core::Result<ID2D1Factory> {
    unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
}

pub fn create_dwrite_factory() -> windows::core::Result<IDWriteFactory> {
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
}

pub fn create_round_stroke(factory: &ID2D1Factory) -> windows::core::Result<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        ..Default::default()
    };
    unsafe { factory.CreateStrokeStyle(&props, None) }
}

pub fn create_hwnd_rt(
    factory: &ID2D1Factory,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> windows::core::Result<ID2D1HwndRenderTarget> {
    let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    // 使用 PRESENT_OPTIONS_IMMEDIATELY：由外部 DwmFlush 节拍控制帧率，绝不在 UI 主线程 EndDraw 里阻塞等待 VSync！
    let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U {
            width: width.max(1),
            height: height.max(1),
        },
        presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    };
    unsafe { factory.CreateHwndRenderTarget(&rt_props, &hwnd_props) }
}

pub fn create_dc_rt(factory: &ID2D1Factory) -> windows::core::Result<ID2D1DCRenderTarget> {
    let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    unsafe { factory.CreateDCRenderTarget(&rt_props) }
}

#[inline]
pub fn use_brush<'a>(brush: &'a ID2D1SolidColorBrush, color: D2D1_COLOR_F) -> &'a ID2D1SolidColorBrush {
    unsafe {
        brush.SetColor(&color);
    }
    brush
}

pub fn draw_text_aligned(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
    text: &str,
    rect: RectF,
    color: D2D1_COLOR_F,
    align: DWRITE_TEXT_ALIGNMENT,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        brush.SetColor(&color);
        let _ = fmt.SetTextAlignment(align);
        rt.DrawText(
            &wide,
            fmt,
            &rect.to_d2d(),
            brush,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

pub fn draw_card(rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rect: RectF, radius: f32) {
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.inset(0.5).to_d2d(),
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        rt.FillRoundedRectangle(&rr, use_brush(brush, col_hex(BG_CARD, 1.0)));
        rt.DrawRoundedRectangle(&rr, use_brush(brush, col_hex(BORDER, 1.0)), 1.0, None);
        let r_off = radius.max(14.0);
        if rect.w > r_off * 2.0 + 4.0 {
            rt.DrawLine(
                D2D_POINT_2F { x: rect.x + r_off, y: rect.y + 1.2 },
                D2D_POINT_2F { x: rect.x + rect.w - r_off, y: rect.y + 1.2 },
                use_brush(brush, col_hex(RIM_TOP, 0.85)),
                1.0,
                None,
            );
        }
    }
}

pub fn draw_status_pill(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &UiFonts,
    rect: RectF,
    text: &str,
    dot_hex: u32,
    hover: bool,
) {
    let s = fonts.scale;
    let rad = (rect.h - 2.0) * 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.inset(0.5).to_d2d(),
        radiusX: rad,
        radiusY: rad,
    };
    unsafe {
        rt.FillRoundedRectangle(
            &rr,
            use_brush(brush, col_hex(if hover { BG_CARD_HI } else { BG_INSET }, 1.0)),
        );
        rt.DrawRoundedRectangle(
            &rr,
            use_brush(brush, col_hex(if hover { BORDER_HI } else { BORDER }, 0.92)),
            1.0,
            None,
        );
        let dcx = rect.x + 12.0 * s;
        let dcy = rect.y + rect.h * 0.5;
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dcx, y: dcy },
                radiusX: 5.2 * s,
                radiusY: 5.2 * s,
            },
            use_brush(brush, col_hex(dot_hex, 0.24)),
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dcx, y: dcy },
                radiusX: 2.9 * s,
                radiusY: 2.9 * s,
            },
            use_brush(brush, col_hex(dot_hex, 1.0)),
        );
    }
    let tx_rect = RectF::new(rect.x + 21.0 * s, rect.y, (rect.w - 27.0 * s).max(10.0), rect.h);
    draw_text_aligned(
        rt,
        brush,
        &fonts.tiny,
        text,
        tx_rect,
        col_hex(if hover { TEXT_MAIN } else { TEXT_SUB }, 1.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
}

pub fn draw_apple_switch(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rect: RectF,
    pos: f32,
    accent_hex: u32,
    hover: bool,
    scale: f32,
) {
    let t = clamp01(pos);
    let off_col = if hover {
        (34.0 / 255.0, 43.0 / 255.0, 64.0 / 255.0)
    } else {
        (25.0 / 255.0, 32.0 / 255.0, 48.0 / 255.0)
    };
    let on_base = hex_rgb(accent_hex);
    let on_col = lerp_rgb_f(on_base, (1.0, 1.0, 1.0), if hover { 0.10 } else { 0.0 });
    let track = lerp_rgb_f(off_col, on_col, t);
    let brd_off = if hover {
        (52.0 / 255.0, 65.0 / 255.0, 96.0 / 255.0)
    } else {
        (38.0 / 255.0, 48.0 / 255.0, 72.0 / 255.0)
    };
    let brd_on = lerp_rgb_f(on_col, (1.0, 1.0, 1.0), 0.25);
    let brd = lerp_rgb_f(brd_off, brd_on, t);

    let inner = rect.inset(0.8);
    let rad = inner.h * 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect: inner.to_d2d(),
        radiusX: rad,
        radiusY: rad,
    };

    let margin = 2.8 * scale;
    let kr = ((rect.h - margin * 2.0) * 0.5).max(3.0);
    let x_l = rect.x + margin + kr;
    let x_r = rect.x + rect.w - margin - kr;
    let kcx = x_l + (x_r - x_l) * t;
    let kcy = rect.y + rect.h * 0.5;
    let knob_col = lerp_rgb_f(
        (210.0 / 255.0, 218.0 / 255.0, 234.0 / 255.0),
        (1.0, 1.0, 1.0),
        0.35 + 0.65 * t,
    );

    unsafe {
        rt.FillRoundedRectangle(&rr, use_brush(brush, col_rgb(track.0, track.1, track.2, 1.0)));
        rt.DrawRoundedRectangle(&rr, use_brush(brush, col_rgb(brd.0, brd.1, brd.2, 0.86)), 1.0, None);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: kcx, y: kcy + 0.9 * scale },
                radiusX: kr,
                radiusY: kr,
            },
            use_brush(brush, col_rgb(0.02, 0.04, 0.07, 0.38)),
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: kcx, y: kcy },
                radiusX: kr,
                radiusY: kr,
            },
            use_brush(brush, col_rgb(knob_col.0, knob_col.1, knob_col.2, 1.0)),
        );
    }
}

pub fn draw_mode_card(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &UiFonts,
    rect: RectF,
    meta: ModeCardMeta,
    active: bool,
    hover: bool,
    link_glow: f32,
) {
    let s = fonts.scale;
    let (fill, stroke, title_col, sub_col, bar_col, bar_ratio) = if active {
        (
            blend_hex_col(BG_INSET, meta.accent, if hover { 0.16 } else { 0.11 }, 1.0),
            if hover {
                blend_hex_col(meta.accent, 0xffffff, 0.22, 1.0)
            } else {
                col_hex(meta.accent, 1.0)
            },
            col_hex(TEXT_MAIN, 1.0),
            blend_hex_col(TEXT_SUB, meta.accent, 0.35, 1.0),
            col_hex(meta.accent, 1.0),
            0.42_f32,
        )
    } else {
        let base_bar = if hover {
            lerp_rgb_f(hex_rgb(BG_INSET), hex_rgb(meta.accent), 0.35)
        } else {
            hex_rgb(0x1e263b)
        };
        let bc = if link_glow > 0.0 {
            lerp_rgb_f(base_bar, hex_rgb(meta.accent), 0.85 * clamp01(link_glow))
        } else {
            base_bar
        };
        (
            col_hex(if hover { BG_CARD_HI } else { BG_INSET }, 1.0),
            col_hex(if hover { BORDER_HI } else { BORDER }, 1.0),
            col_hex(if hover { TEXT_MAIN } else { TEXT_SUB }, 1.0),
            col_hex(TEXT_MUTED, 1.0),
            col_rgb(bc.0, bc.1, bc.2, 1.0),
            0.22 + 0.10 * clamp01(link_glow),
        )
    };

    let rr = D2D1_ROUNDED_RECT {
        rect: rect.inset(0.5).to_d2d(),
        radiusX: 12.0 * s,
        radiusY: 12.0 * s,
    };
    let bar_w = rect.w * bar_ratio;
    let bx1 = rect.x + (rect.w - bar_w) * 0.5;
    let bar_rr = D2D1_ROUNDED_RECT {
        rect: RectF::new(bx1, rect.y + 6.0 * s, bar_w, 3.0 * s).to_d2d(),
        radiusX: 1.5 * s,
        radiusY: 1.5 * s,
    };

    unsafe {
        rt.FillRoundedRectangle(&rr, use_brush(brush, fill));
        rt.DrawRoundedRectangle(&rr, use_brush(brush, stroke), 1.0, None);
        rt.FillRoundedRectangle(&bar_rr, use_brush(brush, bar_col));
    }

    draw_text_aligned(
        rt,
        brush,
        &fonts.small_b,
        meta.name,
        RectF::new(rect.x, rect.y + 14.0 * s, rect.w, 22.0 * s),
        title_col,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    );
    draw_text_aligned(
        rt,
        brush,
        &fonts.tiny,
        meta.subtitle,
        RectF::new(rect.x, rect.y + 34.0 * s, rect.w, 18.0 * s),
        sub_col,
        DWRITE_TEXT_ALIGNMENT_CENTER,
    );
}

pub fn draw_modern_slider(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &UiFonts,
    rect: RectF,
    label: &str,
    val_text: &str,
    ratio: f32,
    accent_hex: u32,
    active_or_hover: bool,
) -> RectF {
    let s = fonts.scale;
    let ratio = clamp01(ratio);

    let hdr_h = 19.0 * s;
    draw_text_aligned(
        rt,
        brush,
        &fonts.body_b,
        label,
        RectF::new(rect.x, rect.y, rect.w * 0.65, hdr_h),
        col_hex(TEXT_MAIN, 1.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
    draw_text_aligned(
        rt,
        brush,
        &fonts.num_md,
        val_text,
        RectF::new(rect.x + rect.w * 0.5, rect.y, rect.w * 0.5, hdr_h),
        col_hex(TEXT_MAIN, 1.0),
        DWRITE_TEXT_ALIGNMENT_TRAILING,
    );

    let track_y = rect.y + hdr_h + 2.0 * s;
    let track_h = 22.0 * s;
    let track_rect = RectF::new(rect.x, track_y, rect.w, track_h);
    let pad = 10.0 * s;
    let cy = track_y + track_h * 0.5;
    let bar_h = 5.0 * s;
    let span = (rect.w - pad * 2.0).max(1.0);
    let fill_x = rect.x + pad + ratio * span;

    let bg_rr = D2D1_ROUNDED_RECT {
        rect: RectF::new(rect.x + pad, cy - bar_h * 0.5, span, bar_h).to_d2d(),
        radiusX: bar_h * 0.5,
        radiusY: bar_h * 0.5,
    };

    unsafe {
        rt.FillRoundedRectangle(&bg_rr, use_brush(brush, col_hex(BG_INSET, 1.0)));
        rt.DrawRoundedRectangle(&bg_rr, use_brush(brush, col_hex(BORDER, 1.0)), 1.0, None);
        if fill_x > rect.x + pad + 2.0 {
            let fg_rr = D2D1_ROUNDED_RECT {
                rect: RectF::new(rect.x + pad, cy - bar_h * 0.5, fill_x - (rect.x + pad), bar_h).to_d2d(),
                radiusX: bar_h * 0.5,
                radiusY: bar_h * 0.5,
            };
            rt.FillRoundedRectangle(&fg_rr, use_brush(brush, col_hex(accent_hex, 1.0)));
        }

        if active_or_hover {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: fill_x, y: cy },
                    radiusX: 9.8 * s,
                    radiusY: 9.8 * s,
                },
                use_brush(brush, col_hex(accent_hex, 0.27)),
            );
        }
        let r_knob = (if active_or_hover { 6.8 } else { 6.0 }) * s;
        let ell = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: fill_x, y: cy },
            radiusX: r_knob,
            radiusY: r_knob,
        };
        rt.FillEllipse(&ell, use_brush(brush, col_rgb(248.0 / 255.0, 250.0 / 255.0, 252.0 / 255.0, 1.0)));
        rt.DrawEllipse(&ell, use_brush(brush, col_hex(accent_hex, 1.0)), 2.0 * s, None);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: fill_x, y: cy },
                radiusX: 2.1 * s,
                radiusY: 2.1 * s,
            },
            use_brush(brush, col_hex(BG_INSET, 1.0)),
        );
    }

    track_rect
}

pub fn draw_action_button(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &UiFonts,
    rect: RectF,
    text: &str,
    primary: bool,
    hover: bool,
    enabled: bool,
) {
    let s = fonts.scale;
    let (fill, stroke, fg) = if !enabled {
        (col_hex(BG_INSET, 1.0), col_hex(BORDER, 1.0), col_hex(TEXT_MUTED, 1.0))
    } else if primary {
        (
            blend_hex_col(BLUE_BG, CYAN, if hover { 0.34 } else { 0.20 }, 1.0),
            col_hex(if hover { CYAN_HI } else { CYAN }, 1.0),
            col_hex(TEXT_MAIN, 1.0),
        )
    } else {
        (
            col_hex(if hover { BG_BTN_HOVER } else { BG_BTN }, 1.0),
            col_hex(if hover { BORDER_HI } else { BORDER }, 1.0),
            col_hex(TEXT_MAIN, 1.0),
        )
    };

    let rr = D2D1_ROUNDED_RECT {
        rect: rect.inset(0.5).to_d2d(),
        radiusX: 10.0 * s,
        radiusY: 10.0 * s,
    };
    unsafe {
        rt.FillRoundedRectangle(&rr, use_brush(brush, fill));
        rt.DrawRoundedRectangle(&rr, use_brush(brush, stroke), 1.0, None);
        if enabled {
            let top_col = col_rgb(
                stroke.r + (1.0 - stroke.r) * 0.20,
                stroke.g + (1.0 - stroke.g) * 0.20,
                stroke.b + (1.0 - stroke.b) * 0.20,
                0.85,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: rect.x + 10.0 * s, y: rect.y + 1.3 },
                D2D_POINT_2F { x: rect.x + rect.w - 10.0 * s, y: rect.y + 1.3 },
                use_brush(brush, top_col),
                1.0,
                None,
            );
        }
    }
    draw_text_aligned(rt, brush, &fonts.small_b, text, rect, fg, DWRITE_TEXT_ALIGNMENT_CENTER);
}

pub fn draw_pad_slot_selector(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &UiFonts,
    rect: RectF,
    active_idx: u32,
    hover_idx: Option<u32>,
) {
    let s = fonts.scale;
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.inset(0.5).to_d2d(),
        radiusX: 10.0 * s,
        radiusY: 10.0 * s,
    };
    unsafe {
        rt.FillRoundedRectangle(&rr, use_brush(brush, col_hex(BG_INSET, 1.0)));
        rt.DrawRoundedRectangle(&rr, use_brush(brush, col_hex(BORDER, 1.0)), 1.0, None);
    }
    let pad = 3.0 * s;
    let seg_w = (rect.w - pad * 2.0) / 4.0;
    for i in 0..4u32 {
        let sx = rect.x + pad + (i as f32) * seg_w;
        let seg_rect = RectF::new(sx + 1.0, rect.y + pad, seg_w - 2.0, rect.h - pad * 2.0);
        let seg_rr = D2D1_ROUNDED_RECT {
            rect: seg_rect.to_d2d(),
            radiusX: 7.0 * s,
            radiusY: 7.0 * s,
        };
        let fg = if i == active_idx {
            unsafe {
                rt.FillRoundedRectangle(
                    &seg_rr,
                    use_brush(brush, blend_hex_col(BG_BTN_HOVER, CYAN, 0.16, 1.0)),
                );
                rt.DrawRoundedRectangle(&seg_rr, use_brush(brush, col_hex(CYAN_HI, 1.0)), 1.0, None);
            }
            col_hex(TEXT_MAIN, 1.0)
        } else if hover_idx == Some(i) {
            unsafe {
                rt.FillRoundedRectangle(&seg_rr, use_brush(brush, col_hex(BG_CARD_HI, 1.0)));
            }
            col_hex(TEXT_MAIN, 1.0)
        } else {
            col_hex(TEXT_MUTED, 1.0)
        };
        let num_str = (i + 1).to_string();
        draw_text_aligned(
            rt,
            brush,
            &fonts.small_b,
            &num_str,
            RectF::new(sx, rect.y, seg_w, rect.h),
            fg,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        );
    }
}

pub fn draw_checkbox(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &UiFonts,
    rect: RectF,
    label: &str,
    checked: bool,
    hover: bool,
) {
    let s = fonts.scale;
    let box_sz = 15.0 * s;
    let bx = rect.x;
    let by = rect.y + (rect.h - box_sz) * 0.5;
    let box_rr = D2D1_ROUNDED_RECT {
        rect: RectF::new(bx, by, box_sz, box_sz).to_d2d(),
        radiusX: 4.0 * s,
        radiusY: 4.0 * s,
    };
    unsafe {
        let fill = if checked {
            blend_hex_col(BG_INSET, CYAN, 0.25, 1.0)
        } else if hover {
            col_hex(BG_CARD_HI, 1.0)
        } else {
            col_hex(BG_INSET, 1.0)
        };
        let stroke = if checked {
            col_hex(CYAN_HI, 1.0)
        } else if hover {
            col_hex(BORDER_HI, 1.0)
        } else {
            col_hex(BORDER, 1.0)
        };
        rt.FillRoundedRectangle(&box_rr, use_brush(brush, fill));
        rt.DrawRoundedRectangle(&box_rr, use_brush(brush, stroke), 1.2, None);
        if checked {
            let p1 = D2D_POINT_2F { x: bx + box_sz * 0.24, y: by + box_sz * 0.52 };
            let p2 = D2D_POINT_2F { x: bx + box_sz * 0.44, y: by + box_sz * 0.72 };
            let p3 = D2D_POINT_2F { x: bx + box_sz * 0.78, y: by + box_sz * 0.30 };
            let b = use_brush(brush, col_hex(CYAN_HI, 1.0));
            rt.DrawLine(p1, p2, b, 1.8 * s, None);
            rt.DrawLine(p2, p3, b, 1.8 * s, None);
        }
    }
    draw_text_aligned(
        rt,
        brush,
        &fonts.small,
        label,
        RectF::new(bx + box_sz + 7.0 * s, rect.y, (rect.w - box_sz - 7.0 * s).max(10.0), rect.h),
        col_hex(if hover || checked { TEXT_MAIN } else { TEXT_SUB }, 1.0),
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
}
