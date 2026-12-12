use std::sync::Arc;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
    GetWindowRect, IsWindow, KillTimer, LoadCursorW, LoadImageW, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HCURSOR, HICON, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED,
    SW_SHOW, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION,
    WS_EX_WINDOWEDGE, WS_MINIMIZEBOX, WS_SIZEBOX, WS_SYSMENU,
};

use crate::d2d_ui::{
    apply_dark_titlebar, col_hex, create_hwnd_rt, draw_action_button, draw_card, draw_checkbox,
    draw_modern_slider, draw_text_aligned, use_brush, RectF, UiFonts,
};
use crate::state::{
    clamp01, clamp_f32, AppContext, AMBER, BG_INSET, BG_WINDOW, BORDER, CYAN, TEXT_MAIN, TEXT_SUB,
};

const ADV_TIMER_ID: usize = 201;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Copy)]
struct AdvSliderSpec {
    label: &'static str,
    key: &'static str,
    lo: f32,
    hi: f32,
}

const ADV_SLIDERS: [AdvSliderSpec; 9] = [
    AdvSliderSpec { label: "触发门限", key: "vibration_threshold", lo: 40.0, hi: 3000.0 },
    AdvSliderSpec { label: "映射上限", key: "map_in_max", lo: 1000.0, hi: 10000.0 },
    AdvSliderSpec { label: "启动速度", key: "attack_rate", lo: 0.05, hi: 0.95 },
    AdvSliderSpec { label: "释放速度", key: "release_rate", lo: 0.02, hi: 0.65 },
    AdvSliderSpec { label: "曲线伽马", key: "gamma_correction", lo: 0.50, hi: 2.40 },
    AdvSliderSpec { label: "马达死区", key: "dead_zone", lo: 0.0, hi: 0.15 },
    AdvSliderSpec { label: "低频上限", key: "bass_high", lo: 80.0, hi: 1200.0 },
    AdvSliderSpec { label: "人声下限", key: "vocal_low", lo: 150.0, hi: 2000.0 },
    AdvSliderSpec { label: "人声上限", key: "vocal_high", lo: 1500.0, hi: 8500.0 },
];

fn format_slider_val(key: &str, v: f32) -> String {
    match key {
        "vibration_threshold" | "map_in_max" => format!("{}", v.round() as i32),
        "dead_zone" => format!("{}%", (v * 100.0).round() as i32),
        "bass_high" | "vocal_low" | "vocal_high" => format!("{} Hz", v.round() as i32),
        _ => format!("{:.2}", v),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AdvHit {
    None,
    Chk(usize),
    ResetBtn,
    Slider(usize),
    LogBox,
}

struct AdvState {
    ctx: Arc<AppContext>,
    factory: ID2D1Factory,
    fonts: UiFonts,
    hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    width: f32,
    height: f32,
    scale: f32,
    cur_arrow: HCURSOR,
    cur_hand: HCURSOR,
    tracking_mouse: bool,

    hover: AdvHit,
    dragging_slider: Option<usize>,

    chk_rects: [RectF; 3],
    reset_rect: RectF,
    slider_track_rects: [RectF; 9],
    log_rect: RectF,

    last_log_seq: u64,
    cached_logs: Vec<String>,
    log_scroll_from_bottom: i32,
}

impl AdvState {
    fn get_slider_val(&self, key: &str) -> f32 {
        let d = self.ctx.shared.lock().unwrap();
        match key {
            "vibration_threshold" => d.active.vibration_threshold,
            "map_in_max" => d.active.map_in_max,
            "attack_rate" => d.active.attack_rate,
            "release_rate" => d.active.release_rate,
            "gamma_correction" => d.active.gamma_correction,
            "dead_zone" => d.active.dead_zone,
            "bass_high" => d.active.bass_high as f32,
            "vocal_low" => d.active.vocal_low as f32,
            "vocal_high" => d.active.vocal_high as f32,
            _ => 0.0,
        }
    }

    fn set_slider_val(&self, idx: usize, raw_val: f32) {
        let spec = ADV_SLIDERS[idx];
        let v = clamp_f32(raw_val, spec.lo, spec.hi);
        let mut d = self.ctx.shared.lock().unwrap();
        match spec.key {
            "vibration_threshold" => d.active.vibration_threshold = v.round(),
            "map_in_max" => d.active.map_in_max = v.round(),
            "attack_rate" => d.active.attack_rate = v,
            "release_rate" => d.active.release_rate = v,
            "gamma_correction" => d.active.gamma_correction = v,
            "dead_zone" => d.active.dead_zone = v,
            "bass_high" => d.active.bass_high = v.round() as i32,
            "vocal_low" => {
                let iv = v.round() as i32;
                d.active.vocal_low = iv;
                if iv >= d.active.vocal_high {
                    d.active.vocal_high = (iv + 200).min(9600);
                }
            }
            "vocal_high" => {
                let iv = v.round() as i32;
                d.active.vocal_high = iv;
                if iv <= d.active.vocal_low {
                    d.active.vocal_low = (iv - 200).max(80);
                }
            }
            _ => {}
        }
        d.capture_active_profile();
        d.settings_dirty = true;
    }

    fn x_to_slider_val(&self, idx: usize, x: f32) -> f32 {
        let spec = ADV_SLIDERS[idx];
        let r = self.slider_track_rects[idx];
        let pad = 10.0 * self.scale;
        let span = (r.w - pad * 2.0).max(1.0);
        let ratio = clamp01((x - (r.x + pad)) / span);
        spec.lo + ratio * (spec.hi - spec.lo)
    }

    fn hit_test(&self, x: f32, y: f32) -> AdvHit {
        if self.reset_rect.contains(x, y) {
            return AdvHit::ResetBtn;
        }
        for (i, r) in self.chk_rects.iter().enumerate() {
            if r.contains(x, y) {
                return AdvHit::Chk(i);
            }
        }
        for (i, r) in self.slider_track_rects.iter().enumerate() {
            if r.contains(x, y) {
                return AdvHit::Slider(i);
            }
        }
        if self.log_rect.contains(x, y) {
            return AdvHit::LogBox;
        }
        AdvHit::None
    }

    fn ensure_rt(&mut self) -> Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        if let (Some(rt), Some(br)) = (&self.rt, &self.brush) {
            return Some((rt.clone(), br.clone()));
        }
        let w = (self.width.max(1.0)) as u32;
        let h = (self.height.max(1.0)) as u32;
        if let Ok(rt) = create_hwnd_rt(&self.factory, self.hwnd, w, h) {
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&col_hex(TEXT_MAIN, 1.0), None) } {
                self.rt = Some(rt.clone());
                self.brush = Some(br.clone());
                return Some((rt, br));
            }
        }
        None
    }

    fn render(&mut self) {
        let Some((hwnd_rt, brush)) = self.ensure_rt() else { return; };
        let Ok(rt): windows::core::Result<ID2D1RenderTarget> = hwnd_rt.cast() else { return; };

        let (seq, logs) = self.ctx.get_logs();
        if seq != self.last_log_seq {
            self.last_log_seq = seq;
            self.cached_logs = logs;
        }

        let (auto_profile, selected_mode, dual, vocal, adapt) = {
            let d = self.ctx.shared.lock().unwrap();
            (
                d.active.auto_profile,
                d.selected_mode.clone(),
                d.active.dual_motor_mode,
                d.active.vocal_only_mode,
                d.active.adaptive_threshold,
            )
        };

        let s = self.scale;
        let pad_x = 16.0 * s;
        let pad_y = 14.0 * s;
        let gap = 10.0 * s;
        let cw = (self.width - pad_x * 2.0).max(200.0);

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&col_hex(BG_WINDOW, 1.0)));

            // 1. 手动模式选项卡片
            let sw_h = 74.0 * s;
            let sw_card = RectF::new(pad_x, pad_y, cw, sw_h);
            draw_card(&rt, &brush, sw_card, 14.0 * s);

            let ix = pad_x + 14.0 * s;
            let iw = cw - 28.0 * s;
            let iy = pad_y + 11.0 * s;
            draw_text_aligned(
                &rt,
                &brush,
                &self.fonts.h2,
                "手动模式选项",
                RectF::new(ix, iy, iw * 0.45, 20.0 * s),
                col_hex(TEXT_MAIN, 1.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
            let hint_txt = if auto_profile {
                "当前为「智能自动」，已自动托管场景曲线".to_string()
            } else {
                format!("当前模式：{}（修改自动保存）", selected_mode)
            };
            draw_text_aligned(
                &rt,
                &brush,
                &self.fonts.tiny,
                &hint_txt,
                RectF::new(ix + iw * 0.35, iy, iw * 0.65, 20.0 * s),
                col_hex(AMBER, 1.0),
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            );

            let chk_y = iy + 28.0 * s;
            let chk_h = 24.0 * s;
            let chk_labels = ["双马达分工（左低频 / 右人声）", "仅聚焦人声频段", "自适应底噪门限"];
            let chk_vals = [dual, vocal, adapt];
            let mut cx_chk = ix;
            for i in 0..3 {
                let tw = self.fonts.measure_width(&self.fonts.small, chk_labels[i]);
                let cw_i = tw + 26.0 * s;
                self.chk_rects[i] = RectF::new(cx_chk, chk_y, cw_i, chk_h);
                draw_checkbox(
                    &rt,
                    &brush,
                    &self.fonts,
                    self.chk_rects[i],
                    chk_labels[i],
                    chk_vals[i],
                    self.hover == AdvHit::Chk(i),
                );
                cx_chk += cw_i + 16.0 * s;
            }

            // 2. 响应曲线与频段划分卡片
            let p_y = pad_y + sw_h + gap;
            let row_h = 46.0 * s;
            let p_h = 44.0 * s + row_h * 5.0 + 10.0 * s;
            let p_card = RectF::new(pad_x, p_y, cw, p_h);
            draw_card(&rt, &brush, p_card, 14.0 * s);

            let py_hdr = p_y + 11.0 * s;
            draw_text_aligned(
                &rt,
                &brush,
                &self.fonts.h2,
                "响应曲线与频段划分",
                RectF::new(ix, py_hdr, iw * 0.6, 24.0 * s),
                col_hex(TEXT_MAIN, 1.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
            let btn_w = 106.0 * s;
            let btn_h = 26.0 * s;
            self.reset_rect = RectF::new(ix + iw - btn_w, py_hdr - 1.0 * s, btn_w, btn_h);
            draw_action_button(
                &rt,
                &brush,
                &self.fonts,
                self.reset_rect,
                "恢复默认参数",
                false,
                self.hover == AdvHit::ResetBtn,
                true,
            );

            let col_gap = 20.0 * s;
            let col_w = (iw - col_gap) * 0.5;
            let sliders_y0 = py_hdr + 34.0 * s;
            for (idx, spec) in ADV_SLIDERS.iter().enumerate() {
                let row = idx / 2;
                let col = idx % 2;
                let sx = ix + (col as f32) * (col_w + col_gap);
                let sy = sliders_y0 + (row as f32) * row_h;
                let val = self.get_slider_val(spec.key);
                let ratio = (val - spec.lo) / (spec.hi - spec.lo).max(1e-6);
                let active = self.hover == AdvHit::Slider(idx) || self.dragging_slider == Some(idx);
                let tr = draw_modern_slider(
                    &rt,
                    &brush,
                    &self.fonts,
                    RectF::new(sx, sy, col_w, row_h),
                    spec.label,
                    &format_slider_val(spec.key, val),
                    ratio,
                    CYAN,
                    active,
                );
                self.slider_track_rects[idx] = tr;
            }

            // 3. 运行日志卡片
            let log_y = p_y + p_h + gap;
            let log_h = (self.height - log_y - pad_y).max(120.0 * s);
            let log_card = RectF::new(pad_x, log_y, cw, log_h);
            draw_card(&rt, &brush, log_card, 14.0 * s);

            draw_text_aligned(
                &rt,
                &brush,
                &self.fonts.h2,
                "运行日志",
                RectF::new(ix, log_y + 10.0 * s, iw, 20.0 * s),
                col_hex(TEXT_MAIN, 1.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );

            let box_rect = RectF::new(ix, log_y + 34.0 * s, iw, (log_h - 46.0 * s).max(40.0));
            self.log_rect = box_rect;
            let box_rr = windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
                rect: box_rect.to_d2d(),
                radiusX: 8.0 * s,
                radiusY: 8.0 * s,
            };
            rt.FillRoundedRectangle(&box_rr, use_brush(&brush, col_hex(BG_INSET, 1.0)));
            rt.DrawRoundedRectangle(&box_rr, use_brush(&brush, col_hex(BORDER, 1.0)), 1.0, None);

            // 绘制可见日志行
            let line_h = 16.5 * s;
            let inner_pad = 8.0 * s;
            let max_vis = (((box_rect.h - inner_pad * 2.0) / line_h).floor() as i32).max(1);
            let total = self.cached_logs.len() as i32;
            let max_scroll = (total - max_vis).max(0);
            self.log_scroll_from_bottom = self.log_scroll_from_bottom.clamp(0, max_scroll);
            let end_idx = (total - self.log_scroll_from_bottom).max(0) as usize;
            let start_idx = end_idx.saturating_sub(max_vis as usize);

            let clip_rect = box_rect.inset(4.0 * s).to_d2d();
            rt.PushAxisAlignedClip(
                &clip_rect,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            for (row_i, line) in self.cached_logs[start_idx..end_idx].iter().enumerate() {
                let ly = box_rect.y + inner_pad + (row_i as f32) * line_h;
                draw_text_aligned(
                    &rt,
                    &brush,
                    &self.fonts.mono_sm,
                    line,
                    RectF::new(box_rect.x + inner_pad, ly, box_rect.w - inner_pad * 2.0, line_h + 2.0),
                    col_hex(TEXT_SUB, 1.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
            }
            rt.PopAxisAlignedClip();

            if rt.EndDraw(None, None).is_err() {
                self.rt = None;
                self.brush = None;
            }
        }
    }
}

pub fn open_or_focus_advanced_window(
    existing: &mut Option<HWND>,
    parent_hwnd: HWND,
    ctx: Arc<AppContext>,
    factory: ID2D1Factory,
    dwrite: windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    scale: f32,
) {
    if let Some(h) = *existing {
        unsafe {
            if !h.0.is_null() && IsWindow(h).as_bool() {
                let _ = ShowWindow(h, SW_SHOW);
                let _ = SetForegroundWindow(h);
                return;
            }
        }
    }

    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return; };
        let cur_arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let cur_hand = LoadCursorW(None, IDC_HAND).unwrap_or_default();
        let hicon = LoadImageW(
            hinst,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default();

        let cls = w!("XboxAudioRumbleStudioAdvCls");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(adv_wnd_proc),
            hInstance: hinst.into(),
            hIcon: hicon,
            hCursor: cur_arrow,
            lpszClassName: cls,
            hIconSm: hicon,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let w_px = (590.0 * scale).round() as i32;
        let h_px = (615.0 * scale).round() as i32;
        let mut prc = RECT::default();
        let (px, py) = if GetWindowRect(parent_hwnd, &mut prc).is_ok() {
            let x = prc.left + ((prc.right - prc.left) - w_px) / 2;
            let y = prc.top + (18.0 * scale).round() as i32;
            (x.max(0), y.max(0))
        } else {
            (220, 120)
        };

        let title: Vec<u16> = "高级调音与运行日志".encode_utf16().chain(std::iter::once(0)).collect();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_WINDOWEDGE,
            cls,
            PCWSTR(title.as_ptr()),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_SIZEBOX,
            px,
            py,
            w_px,
            h_px,
            parent_hwnd,
            None,
            hinst,
            None,
        ) else {
            return;
        };

        let Ok(fonts) = UiFonts::new(dwrite, scale) else {
            let _ = DestroyWindow(hwnd);
            return;
        };

        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let state = Box::new(AdvState {
            ctx,
            factory,
            fonts,
            hwnd,
            rt: None,
            brush: None,
            width: (rc.right - rc.left).max(1) as f32,
            height: (rc.bottom - rc.top).max(1) as f32,
            scale,
            cur_arrow,
            cur_hand,
            tracking_mouse: false,
            hover: AdvHit::None,
            dragging_slider: None,
            chk_rects: [RectF::default(); 3],
            reset_rect: RectF::default(),
            slider_track_rects: [RectF::default(); 9],
            log_rect: RectF::default(),
            last_log_seq: u64::MAX,
            cached_logs: Vec::new(),
            log_scroll_from_bottom: 0,
        });

        let ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        apply_dark_titlebar(hwnd);
        SetTimer(hwnd, ADV_TIMER_ID, 150, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, None, false);
        *existing = Some(hwnd);
    }
}

pub fn close_advanced_window(existing: &mut Option<HWND>) {
    if let Some(h) = existing.take() {
        unsafe {
            if !h.0.is_null() && IsWindow(h).as_bool() {
                let _ = DestroyWindow(h);
            }
        }
    }
}

unsafe extern "system" fn adv_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AdvState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            st.width = w.max(1) as f32;
            st.height = h.max(1) as f32;
            if let Some(rt) = &st.rt {
                let _ = rt.Resize(&windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: w.max(1),
                    height: h.max(1),
                });
            }
            let _ = InvalidateRect(hwnd, None, false);
            return LRESULT(0);
        }
        WM_PAINT => {
            st.render();
            let _ = ValidateRect(hwnd, None);
            return LRESULT(0);
        }
        WM_TIMER => {
            let (seq, _) = st.ctx.get_logs();
            if seq != st.last_log_seq {
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let hand = matches!(st.hover, AdvHit::Chk(_) | AdvHit::ResetBtn | AdvHit::Slider(_))
                || st.dragging_slider.is_some();
            SetCursor(if hand { st.cur_hand } else { st.cur_arrow });
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            if !st.tracking_mouse {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                st.tracking_mouse = true;
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Some(idx) = st.dragging_slider {
                let val = st.x_to_slider_val(idx, x);
                st.set_slider_val(idx, val);
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            let nh = st.hit_test(x, y);
            if nh != st.hover {
                st.hover = nh;
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            st.tracking_mouse = false;
            if st.hover != AdvHit::None {
                st.hover = AdvHit::None;
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            match st.hit_test(x, y) {
                AdvHit::Slider(idx) => {
                    st.dragging_slider = Some(idx);
                    SetCapture(hwnd);
                    let val = st.x_to_slider_val(idx, x);
                    st.set_slider_val(idx, val);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                AdvHit::Chk(idx) => {
                    let mut d = st.ctx.shared.lock().unwrap();
                    match idx {
                        0 => d.active.dual_motor_mode = !d.active.dual_motor_mode,
                        1 => d.active.vocal_only_mode = !d.active.vocal_only_mode,
                        2 => d.active.adaptive_threshold = !d.active.adaptive_threshold,
                        _ => {}
                    }
                    d.capture_active_profile();
                    d.settings_dirty = true;
                    drop(d);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                AdvHit::ResetBtn => {
                    let mode = st.ctx.shared.lock().unwrap().reset_current_advanced();
                    st.ctx.push_log(format!("「{mode}」高级调音参数已恢复默认。"));
                    st.ctx.save_settings();
                    let _ = InvalidateRect(hwnd, None, false);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if st.dragging_slider.is_some() {
                st.dragging_slider = None;
                let _ = ReleaseCapture();
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
            match st.hover {
                AdvHit::Slider(idx) => {
                    let spec = ADV_SLIDERS[idx];
                    let step = (spec.hi - spec.lo) * 0.02 * if delta > 0 { 1.0 } else { -1.0 };
                    let cur = st.get_slider_val(spec.key);
                    st.set_slider_val(idx, cur + step);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                AdvHit::LogBox => {
                    st.log_scroll_from_bottom += if delta > 0 { 3 } else { -3 };
                    let _ = InvalidateRect(hwnd, None, false);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, ADV_TIMER_ID);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}
