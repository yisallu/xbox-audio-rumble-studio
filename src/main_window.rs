use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    ID2D1BitmapRenderTarget, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, IsIconic, IsWindow,
    IsWindowVisible, KillTimer, LoadCursorW, LoadImageW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HCURSOR,
    HICON, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTSIZE,
    LR_SHARED, MINMAXINFO, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOW, WM_CLOSE, WM_DESTROY, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION,
    WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_SIZEBOX, WS_SYSMENU,
};

use crate::advanced_window::{close_advanced_window, open_or_focus_advanced_window};
use crate::d2d_ui::{
    apply_dark_titlebar, col_hex, create_d2d_factory, create_dwrite_factory, create_hwnd_rt,
    create_round_stroke, detect_dpi_scale, draw_action_button, draw_apple_switch, draw_card,
    draw_mode_card, draw_modern_slider, draw_pad_slot_selector, draw_status_pill,
    draw_text_aligned, get_window_refresh_hz, use_brush, RectF, UiFonts,
};
use crate::haptics::spawn_test_vibration;
use crate::hud::{
    HudController, WM_APP_HUD_CLOSE, WM_APP_HUD_MOVED, WM_APP_HUD_RESTORE, WM_APP_HUD_SPACE,
};
use crate::stage::{StageAmbientBrushes, StageCluster, StageGeoCache};
use crate::state::{
    clamp01, clamp_f32, AppContext, AMBER, APP_TITLE, BG_WINDOW, CYAN, CYAN_HI, GREEN, GREEN_HI,
    MODE_CARDS, MODE_NAMES, PURPLE_HI, RED, TEXT_MAIN, TEXT_MUTED, TEXT_SUB,
};

const TIMER_UI_POLL: usize = 101;
const TIMER_UNTOPMOST: usize = 102;
const WM_APP_VSYNC: u32 = 0x8000 + 50;
const WM_MOUSELEAVE: u32 = 0x02A3;

const LOGIC_CLIENT_W: f32 = 706.0;
const LOGIC_CLIENT_H: f32 = 622.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MainHit {
    None,
    PadPill,
    AudioPill,
    VisSwitch,
    PowerSwitch,
    CenterSphere,
    ModeCard(usize),
    FeelSlider(usize),
    Slot(u32),
    BtnReset,
    BtnTest,
    BtnCalibrate,
    BtnAdvanced,
}

#[derive(Default)]
struct LayoutRects {
    pad_pill: RectF,
    audio_pill: RectF,
    vis_switch: RectF,
    power_switch: RectF,
    stage_origin: (f32, f32),
    mode_cards: [RectF; 5],
    feel_tracks: [RectF; 3],
    slot_selector: RectF,
    btn_reset: RectF,
    btn_test: RectF,
    btn_cal: RectF,
    btn_adv: RectF,
}

struct MainWinState {
    ctx: Arc<AppContext>,
    stage: Arc<Mutex<StageCluster>>,
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    fonts: UiFonts,
    round_stroke: Option<ID2D1StrokeStyle>,
    geo_cache: StageGeoCache,
    hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    ambient: Option<StageAmbientBrushes>,
    static_layer_rt: Option<ID2D1BitmapRenderTarget>,
    static_layer_brush: Option<ID2D1SolidColorBrush>,
    static_layer_size: (u32, u32),
    static_ui_dirty: bool,
    last_static_sig: u64,
    adv_hwnd: Option<HWND>,
    hud: Option<HudController>,

    vsync_pending: Arc<AtomicBool>,
    vsync_active: Arc<AtomicBool>,
    in_size_move: Arc<AtomicBool>,
    vsync_thread: Option<std::thread::JoinHandle<()>>,

    width: f32,
    height: f32,
    scale: f32,
    min_track_w: i32,
    min_track_h: i32,
    cur_arrow: HCURSOR,
    cur_hand: HCURSOR,
    tracking_mouse: bool,

    hover: MainHit,
    dragging_slider: Option<usize>,
    rects: LayoutRects,

    vis_switch_pos: f32,
    power_switch_pos: f32,
    mode_link_glows: [f32; 5],
    last_frame_t: Instant,
    dirty_since: Option<Instant>,
    seen_hotkey_seq: u64,
    seen_cal_seq: u64,
    last_enabled: bool,
    closing: bool,
    last_center_click_t: Instant,
    last_center_click_pt: (f32, f32),
    cached_pad_key: String,
    cached_pad_w: f32,
    cached_dev_key: String,
    cached_dev_w: f32,
}

impl MainWinState {
    fn toggle_enabled(&mut self) {
        let now = Instant::now();
        let new_enabled = {
            let mut d = self.ctx.shared.lock().unwrap();
            let ne = !d.enabled;
            d.enabled = ne;
            d.settings_dirty = true;
            if ne {
                d.override_left = 0.25;
                d.override_right = 0.25;
                d.override_until = Some(now + Duration::from_millis(80));
                d.launch_burst_start = now;
                d.launch_burst_duration = 0.42;
            } else {
                d.override_until = None;
                d.audio_left = 0.0;
                d.audio_right = 0.0;
            }
            ne
        };
        self.last_enabled = new_enabled;
        self.ctx
            .push_log(format!("震动输出已{}。", if new_enabled { "开启" } else { "关闭" }));
        self.mark_dirty_save();
        self.wake_render();
    }

    fn toggle_visualizer(&mut self) {
        let now = Instant::now();
        let (new_vis, en) = {
            let mut d = self.ctx.shared.lock().unwrap();
            let nv = !d.visualizer_enabled;
            d.visualizer_enabled = nv;
            d.settings_dirty = true;
            if nv && d.enabled {
                d.launch_burst_start = now;
                d.launch_burst_duration = 0.38;
            }
            (nv, d.enabled)
        };
        if !new_vis || !en {
            self.stage.lock().unwrap().reset_idle();
        }
        self.ctx.push_log(format!(
            "实时丝滑律动画面已{}。",
            if new_vis { "开启" } else { "关闭" }
        ));
        self.mark_dirty_save();
        self.wake_render();
    }

    fn cycle_controller(&mut self) {
        let next = {
            let d = self.ctx.shared.lock().unwrap();
            (d.controller_index + 1) % 4
        };
        self.set_controller_index(next);
    }

    fn set_controller_index(&mut self, idx: u32) {
        let idx = idx.min(3);
        let changed = {
            let mut d = self.ctx.shared.lock().unwrap();
            let old = d.controller_index;
            d.controller_index = idx;
            d.override_until = None;
            d.settings_dirty = true;
            old != idx
        };
        if changed {
            self.ctx.push_log(format!("已切换到手柄 {} 号槽位。", idx + 1));
            self.mark_dirty_save();
            self.wake_render();
        }
    }

    fn request_audio_reconnect(&mut self) {
        self.ctx.shared.lock().unwrap().reconnect_requested = true;
        self.ctx.push_log("正在重新刷新默认音频输出设备...");
        self.wake_render();
    }

    fn select_mode(&mut self, idx: usize) {
        let name = MODE_NAMES[idx];
        let ok = self.ctx.shared.lock().unwrap().select_mode(name);
        if ok {
            if name == "智能自动" {
                self.ctx
                    .push_log("已切换至「智能自动」（自动识别 音乐 / 人声 / ASMR / 游戏影院）。");
            } else {
                self.ctx
                    .push_log(format!("已切换至「{name}」（已加载该模式专属保存参数）。"));
            }
            self.ctx.save_settings();
            self.dirty_since = None;
            self.refresh_adv_window();
            self.wake_render();
        }
    }

    fn reset_feel(&mut self) {
        let mode = self.ctx.shared.lock().unwrap().reset_current_mode();
        self.ctx.push_log(format!("「{mode}」已恢复为原始默认参数。"));
        self.ctx.save_settings();
        self.dirty_since = None;
        self.refresh_adv_window();
        self.wake_render();
    }

    fn start_calibration(&mut self) {
        let mut d = self.ctx.shared.lock().unwrap();
        if !d.auto_calibrating {
            d.auto_calibrating = true;
        }
        drop(d);
        self.wake_render();
    }

    fn get_feel_val(&self, idx: usize) -> f32 {
        let d = self.ctx.shared.lock().unwrap();
        match idx {
            0 => d.active.intensity,
            1 => d.active.rhythm_punch,
            _ => d.active.texture_amount,
        }
    }

    fn set_feel_val(&mut self, idx: usize, val: f32) {
        let (lo, hi) = if idx == 0 { (0.10_f32, 1.0_f32) } else { (0.0_f32, 1.0_f32) };
        let v = clamp_f32(val, lo, hi);
        {
            let mut d = self.ctx.shared.lock().unwrap();
            match idx {
                0 => d.active.intensity = v,
                1 => d.active.rhythm_punch = v,
                _ => d.active.texture_amount = v,
            }
            d.capture_active_profile();
            d.settings_dirty = true;
        }
        self.mark_dirty_save();
        self.wake_render();
    }

    fn x_to_feel_val(&self, idx: usize, x: f32) -> f32 {
        let (lo, hi) = if idx == 0 { (0.10_f32, 1.0_f32) } else { (0.0_f32, 1.0_f32) };
        let r = self.rects.feel_tracks[idx];
        let pad = 10.0 * self.scale;
        let span = (r.w - pad * 2.0).max(1.0);
        let ratio = clamp01((x - (r.x + pad)) / span);
        lo + ratio * (hi - lo)
    }

    fn enter_hud_mode(&mut self) {
        if self.closing {
            return;
        }
        if self.ctx.shared.lock().unwrap().hud_mode {
            return;
        }

        let mut pt = POINT {
            x: self.rects.stage_origin.0.round() as i32,
            y: self.rects.stage_origin.1.round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut pt);
        }
        let target_pos = {
            let d = self.ctx.shared.lock().unwrap();
            d.hud_pos.unwrap_or((pt.x, pt.y))
        };

        close_advanced_window(&mut self.adv_hwnd);

        self.ctx.shared.lock().unwrap().hud_mode = true;
        self.vsync_active.store(false, Ordering::Release);

        if let Some(hud) = &self.hud {
            hud.request_show(target_pos.0, target_pos.1, &self.ctx);
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.ctx
            .push_log("已进入透明悬浮律动模式（可自由拖动圆环，再次双击恢复主界面）。");
    }

    fn exit_hud_mode(&mut self) {
        if self.closing {
            return;
        }
        {
            let mut d = self.ctx.shared.lock().unwrap();
            if !d.hud_mode {
                return;
            }
            d.hud_mode = false;
        }
        if let Some(hud) = &self.hud {
            hud.request_hide(&self.ctx);
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            apply_dark_titlebar(self.hwnd);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.last_frame_t = Instant::now();
        self.wake_render();
        self.ctx.push_log("已退出悬浮模式并恢复主界面。");
    }

    fn mark_dirty_save(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    fn refresh_adv_window(&self) {
        if let Some(h) = self.adv_hwnd {
            unsafe {
                if !h.0.is_null() && IsWindow(h).as_bool() {
                    let _ = InvalidateRect(h, None, false);
                }
            }
        }
    }

    fn wake_render(&mut self) {
        self.static_ui_dirty = true;
        self.vsync_active.store(true, Ordering::Release);
        self.ctx.vis_wake.wake();
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> MainHit {
        let r = &self.rects;
        if r.pad_pill.contains(x, y) {
            return MainHit::PadPill;
        }
        if r.audio_pill.contains(x, y) {
            return MainHit::AudioPill;
        }
        if r.vis_switch.contains(x, y) {
            return MainHit::VisSwitch;
        }
        if r.power_switch.contains(x, y) {
            return MainHit::PowerSwitch;
        }
        {
            let st = self.stage.lock().unwrap();
            if st.is_in_center_sphere(x - r.stage_origin.0, y - r.stage_origin.1) {
                return MainHit::CenterSphere;
            }
        }
        for (i, mr) in r.mode_cards.iter().enumerate() {
            if mr.contains(x, y) {
                return MainHit::ModeCard(i);
            }
        }
        for (i, tr) in r.feel_tracks.iter().enumerate() {
            if tr.contains(x, y) {
                return MainHit::FeelSlider(i);
            }
        }
        if r.slot_selector.contains(x, y) {
            let pad = 3.0 * self.scale;
            let seg_w = ((r.slot_selector.w - pad * 2.0) / 4.0).max(1.0);
            let idx = (((x - r.slot_selector.x - pad) / seg_w).floor() as i32).clamp(0, 3) as u32;
            return MainHit::Slot(idx);
        }
        if r.btn_reset.contains(x, y) {
            return MainHit::BtnReset;
        }
        if r.btn_test.contains(x, y) {
            return MainHit::BtnTest;
        }
        if r.btn_cal.contains(x, y) {
            return MainHit::BtnCalibrate;
        }
        if r.btn_adv.contains(x, y) {
            return MainHit::BtnAdvanced;
        }
        MainHit::None
    }

    fn ensure_rt(&mut self) -> Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        if let (Some(rt), Some(br)) = (&self.rt, &self.brush) {
            return Some((rt.clone(), br.clone()));
        }
        if let Ok(rt) = create_hwnd_rt(
            &self.factory,
            self.hwnd,
            self.width.max(1.0) as u32,
            self.height.max(1.0) as u32,
        ) {
            let Ok(rt_base): windows::core::Result<ID2D1RenderTarget> = rt.cast() else {
                return None;
            };
            if let Ok(br) = unsafe { rt_base.CreateSolidColorBrush(&col_hex(TEXT_MAIN, 1.0), None) } {
                let amb = {
                    let st = self.stage.lock().unwrap();
                    StageAmbientBrushes::build(&rt_base, &st)
                };
                self.rt = Some(rt.clone());
                self.brush = Some(br.clone());
                self.ambient = Some(amb);
                self.static_layer_rt = None;
                self.static_layer_brush = None;
                self.static_ui_dirty = true;
                return Some((rt, br));
            }
        }
        None
    }

    fn step_and_render(&mut self) {
        let Some((hwnd_rt, brush)) = self.ensure_rt() else { return; };
        let Ok(rt): windows::core::Result<ID2D1RenderTarget> = hwnd_rt.cast() else { return; };

        let now = Instant::now();
        let dt = clamp_f32(now.duration_since(self.last_frame_t).as_secs_f32(), 0.003, 0.050);
        self.last_frame_t = now;

        let (
            enabled,
            vis_on,
            hud_mode,
            controller_index,
            selected_mode,
            intensity,
            rhythm_punch,
            texture_amount,
            auto_calibrating,
            testing,
            hotkey_notice_at,
            hotkey_notice_enabled,
            launch_prog,
            stats,
        ) = {
            let d = self.ctx.shared.lock().unwrap();
            let lp = {
                let el = d.launch_burst_start.elapsed().as_secs_f32();
                if el >= 0.0 && el < d.launch_burst_duration {
                    Some(el / d.launch_burst_duration)
                } else {
                    None
                }
            };
            (
                d.enabled,
                d.visualizer_enabled,
                d.hud_mode,
                d.controller_index,
                d.selected_mode.clone(),
                d.active.intensity,
                d.active.rhythm_punch,
                d.active.texture_amount,
                d.auto_calibrating,
                d.testing_vibration,
                d.hotkey_notice_at,
                d.hotkey_notice_enabled,
                lp,
                d.stats.clone(),
            )
        };

        let sw_k = 1.0 - (-dt / 0.055).exp();
        let vis_tgt = if vis_on { 1.0 } else { 0.0 };
        let pow_tgt = if enabled { 1.0 } else { 0.0 };
        self.vis_switch_pos += (vis_tgt - self.vis_switch_pos) * sw_k;
        if (self.vis_switch_pos - vis_tgt).abs() < 0.005 {
            self.vis_switch_pos = vis_tgt;
        }
        self.power_switch_pos += (pow_tgt - self.power_switch_pos) * sw_k;
        if (self.power_switch_pos - pow_tgt).abs() < 0.005 {
            self.power_switch_pos = pow_tgt;
        }
        let switch_anim = (self.vis_switch_pos - vis_tgt).abs() > 0.004
            || (self.power_switch_pos - pow_tgt).abs() > 0.004;

        let linked_name = if selected_mode == "智能自动" && enabled {
            match stats.detected_mode.as_str() {
                "音乐" => Some("低频沉浸"),
                "人声" => Some("人声清晰"),
                "ASMR" => Some("轻柔细腻"),
                "影院" => Some("全频强劲"),
                _ => None,
            }
        } else {
            None
        };
        let mut glow_anim = false;
        let glow_rate = dt * 3.8;
        for (i, card) in MODE_CARDS.iter().enumerate() {
            let tgt = if card.name != "智能自动" && linked_name == Some(card.name) {
                1.0_f32
            } else {
                0.0_f32
            };
            let diff = tgt - self.mode_link_glows[i];
            if diff.abs() <= glow_rate {
                self.mode_link_glows[i] = tgt;
            } else {
                self.mode_link_glows[i] = clamp01(self.mode_link_glows[i] + diff.signum() * glow_rate);
                glow_anim = true;
            }
        }

        let show_active = enabled && vis_on;
        let audio_active = clamp01((stats.total_rms - 25.0) / 110.0);
        let has_signal =
            launch_prog.is_some() || audio_active > 0.005 || stats.left_output > 0.002 || stats.right_output > 0.002;

        let stage_settled = if !hud_mode {
            let mut st = self.stage.lock().unwrap();
            if show_active {
                if has_signal || !st.is_settled() {
                    st.step(
                        dt,
                        stats.total_rms,
                        stats.beat_pulse,
                        stats.left_output,
                        stats.right_output,
                        &stats.spectrum_l,
                        &stats.spectrum_r,
                        stats.manual_override,
                        launch_prog,
                    );
                }
                st.is_settled()
            } else {
                st.reset_idle();
                true
            }
        } else {
            true
        };

        let keep_vsync = !hud_mode
            && (switch_anim || glow_anim || (show_active && (has_signal || !stage_settled)));
        self.vsync_active.store(keep_vsync, Ordering::Release);

        let s = self.scale;
        let pad_x = 16.0 * s;
        let pad_y = 12.0 * s;
        let gap = 10.0 * s;
        let cw = (self.width - pad_x * 2.0).max(200.0);
        let hero_h = 44.0 * s;
        let (stage_w, stage_h) = {
            let st = self.stage.lock().unwrap();
            (st.sw, st.sh)
        };
        let pulse_y = pad_y + hero_h + gap;
        let pulse_h = stage_h + 20.0 * s;
        let pulse_rect = RectF::new(pad_x, pulse_y, cw, pulse_h);
        let stage_ox = pad_x + (cw - stage_w) * 0.5;
        let stage_oy = pulse_y + 10.0 * s;
        self.rects.stage_origin = (stage_ox, stage_oy);

        // 计算静态界面状态指纹：仅在卡片/文字/滑块/按钮/悬停状态变化时才重绘离屏缓存！
        let hint_code: u8 = if let Some(t) = hotkey_notice_at {
            if now.duration_since(t) < Duration::from_millis(2800) {
                if hotkey_notice_enabled { 1 } else { 2 }
            } else {
                0
            }
        } else {
            0
        };
        let cal_sec = if auto_calibrating {
            (stats.calibrating_left.ceil() as u32).max(1)
        } else {
            0
        };
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (self.width as u32).hash(&mut h);
            (self.height as u32).hash(&mut h);
            enabled.hash(&mut h);
            vis_on.hash(&mut h);
            controller_index.hash(&mut h);
            stats.controller_connected.hash(&mut h);
            stats.device_name.hash(&mut h);
            selected_mode.hash(&mut h);
            (intensity * 1000.0).round().to_bits().hash(&mut h);
            (rhythm_punch * 1000.0).round().to_bits().hash(&mut h);
            (texture_amount * 1000.0).round().to_bits().hash(&mut h);
            cal_sec.hash(&mut h);
            testing.hash(&mut h);
            hint_code.hash(&mut h);
            ((self.vis_switch_pos * 200.0).round() as i32).hash(&mut h);
            ((self.power_switch_pos * 200.0).round() as i32).hash(&mut h);
            for g in self.mode_link_glows {
                ((g * 100.0).round() as i32).hash(&mut h);
            }
            std::mem::discriminant(&self.hover).hash(&mut h);
            if let MainHit::ModeCard(i) | MainHit::FeelSlider(i) = self.hover {
                i.hash(&mut h);
            } else if let MainHit::Slot(i) = self.hover {
                i.hash(&mut h);
            }
            self.dragging_slider.hash(&mut h);
            h.finish()
        };

        let cur_sz = (self.width.max(1.0) as u32, self.height.max(1.0) as u32);
        if self.static_layer_rt.is_none() || self.static_layer_size != cur_sz {
            let desired = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                width: cur_sz.0,
                height: cur_sz.1,
            };
            if let Ok(srt) = unsafe {
                rt.CreateCompatibleRenderTarget(
                    None,
                    Some(&desired),
                    None,
                    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                )
            } {
                if let Ok(srt_base) = srt.cast::<ID2D1RenderTarget>() {
                    if let Ok(sbr) = unsafe { srt_base.CreateSolidColorBrush(&col_hex(TEXT_MAIN, 1.0), None) } {
                        self.static_layer_rt = Some(srt);
                        self.static_layer_brush = Some(sbr);
                        self.static_layer_size = cur_sz;
                        self.static_ui_dirty = true;
                    }
                }
            }
        }

        if sig != self.last_static_sig {
            self.last_static_sig = sig;
            self.static_ui_dirty = true;
        }

        // 仅在静态界面有变化时重绘离屏缓存（平时 130Hz 律动时 0 次文字排版！）
        if self.static_ui_dirty {
            if let (Some(srt), Some(sbr)) = (&self.static_layer_rt, &self.static_layer_brush) {
                if let Ok(srt_base) = srt.cast::<ID2D1RenderTarget>() {
                    unsafe {
                        srt_base.BeginDraw();
                        srt_base.Clear(Some(&col_hex(BG_WINDOW, 1.0)));

                        // 1. 顶栏状态卡片
                        let hero_rect = RectF::new(pad_x, pad_y, cw, hero_h);
                        draw_card(&srt_base, sbr, hero_rect, 14.0 * s);

                        let hx = pad_x + 14.0 * s;
                        let hy_mid = pad_y + hero_h * 0.5;
                        let pill_h = 26.0 * s;
                        let pill_y = hy_mid - pill_h * 0.5;

                        let pad_num = controller_index + 1;
                        let (pad_text, pad_dot) = if stats.controller_connected {
                            (format!("手柄 {pad_num}"), GREEN_HI)
                        } else {
                            (format!("手柄 {pad_num} · 未连接"), RED)
                        };
                        if self.cached_pad_key != pad_text {
                            self.cached_pad_w =
                                (self.fonts.measure_width(&self.fonts.tiny, &pad_text) + 30.0 * s).max(66.0 * s);
                            self.cached_pad_key = pad_text.clone();
                        }
                        let pad_w = self.cached_pad_w;
                        self.rects.pad_pill = RectF::new(hx, pill_y, pad_w, pill_h);
                        draw_status_pill(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.pad_pill,
                            &pad_text,
                            pad_dot,
                            self.hover == MainHit::PadPill,
                        );

                        let sw_w = 40.0 * s;
                        let sw_h = 22.0 * s;
                        let sw_y = hy_mid - sw_h * 0.5;
                        let rx_end = pad_x + cw - 14.0 * s;

                        self.rects.power_switch = RectF::new(rx_end - sw_w, sw_y, sw_w, sw_h);
                        let pow_lbl_w = 28.0 * s;
                        let pow_lbl_x = self.rects.power_switch.x - 6.0 * s - pow_lbl_w;

                        let sep_x = pow_lbl_x - 13.0 * s;
                        self.rects.vis_switch = RectF::new(sep_x - 13.0 * s - sw_w, sw_y, sw_w, sw_h);
                        let vis_lbl_w = 28.0 * s;
                        let vis_lbl_x = self.rects.vis_switch.x - 6.0 * s - vis_lbl_w;

                        let dev_clean = stats.device_name.replace(" [Loopback]", "");
                        let dev_trimmed = dev_clean.trim();
                        let short_dev = truncate_chars(dev_trimmed, 28);
                        let dev_ok = !dev_trimmed.contains("未检测")
                            && !dev_trimmed.contains("重连")
                            && !dev_trimmed.contains("切换");
                        let audio_x = self.rects.pad_pill.x + self.rects.pad_pill.w + 8.0 * s;
                        let max_audio_w = (vis_lbl_x - audio_x - 10.0 * s).max(80.0 * s);
                        if self.cached_dev_key != short_dev {
                            self.cached_dev_w =
                                self.fonts.measure_width(&self.fonts.tiny, &short_dev) + 30.0 * s;
                            self.cached_dev_key = short_dev.clone();
                        }
                        let audio_w = self.cached_dev_w.max(76.0 * s).min(max_audio_w);
                        self.rects.audio_pill = RectF::new(audio_x, pill_y, audio_w, pill_h);
                        draw_status_pill(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.audio_pill,
                            &short_dev,
                            if dev_ok { CYAN_HI } else { AMBER },
                            self.hover == MainHit::AudioPill,
                        );

                        draw_text_aligned(
                            &srt_base,
                            sbr,
                            &self.fonts.small,
                            "动效",
                            RectF::new(vis_lbl_x, pad_y, vis_lbl_w, hero_h),
                            col_hex(TEXT_SUB, 1.0),
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                        );
                        draw_apple_switch(
                            &srt_base,
                            sbr,
                            self.rects.vis_switch,
                            self.vis_switch_pos,
                            CYAN,
                            self.hover == MainHit::VisSwitch,
                            s,
                        );
                        srt_base.DrawLine(
                            windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                                x: sep_x,
                                y: hy_mid - 7.5 * s,
                            },
                            windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
                                x: sep_x,
                                y: hy_mid + 7.5 * s,
                            },
                            use_brush(sbr, col_hex(0x242e47, 1.0)),
                            1.0,
                            None,
                        );
                        draw_text_aligned(
                            &srt_base,
                            sbr,
                            &self.fonts.small,
                            "震动",
                            RectF::new(pow_lbl_x, pad_y, pow_lbl_w, hero_h),
                            col_hex(TEXT_SUB, 1.0),
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                        );
                        draw_apple_switch(
                            &srt_base,
                            sbr,
                            self.rects.power_switch,
                            self.power_switch_pos,
                            GREEN,
                            self.hover == MainHit::PowerSwitch,
                            s,
                        );

                        // 2. 舞台卡片底框（三联圆盘本身动态叠加在前面）
                        draw_card(&srt_base, sbr, pulse_rect, 16.0 * s);

                        // 3. 五档场景模式卡片组
                        let mode_y = pulse_y + pulse_h + gap;
                        let mode_card_h = 58.0 * s;
                        let mode_wrap_h = mode_card_h + 20.0 * s;
                        draw_card(&srt_base, sbr, RectF::new(pad_x, mode_y, cw, mode_wrap_h), 15.0 * s);

                        let m_pad_x = 12.0 * s;
                        let m_gap = 7.0 * s;
                        let m_inner_w = cw - m_pad_x * 2.0;
                        let m_each_w = (m_inner_w - m_gap * 4.0) / 5.0;
                        for (i, meta) in MODE_CARDS.iter().enumerate() {
                            let mx = pad_x + m_pad_x + (i as f32) * (m_each_w + m_gap);
                            let mr = RectF::new(mx, mode_y + 10.0 * s, m_each_w, mode_card_h);
                            self.rects.mode_cards[i] = mr;
                            draw_mode_card(
                                &srt_base,
                                sbr,
                                &self.fonts,
                                mr,
                                *meta,
                                selected_mode == meta.name,
                                self.hover == MainHit::ModeCard(i),
                                self.mode_link_glows[i],
                            );
                        }

                        // 4. 三路精密推子卡片
                        let feel_y = mode_y + mode_wrap_h + gap;
                        let slider_row_h = 43.0 * s;
                        let slider_gap = 4.0 * s;
                        let feel_h = 11.0 * s + slider_row_h * 3.0 + slider_gap * 2.0 + 10.0 * s;
                        draw_card(&srt_base, sbr, RectF::new(pad_x, feel_y, cw, feel_h), 15.0 * s);

                        let f_pad_x = 16.0 * s;
                        let f_w = cw - f_pad_x * 2.0;
                        let feel_specs = [
                            ("震动强度", intensity, 0.10_f32, 1.0_f32, GREEN_HI),
                            ("节奏冲击", rhythm_punch, 0.0_f32, 1.0_f32, AMBER),
                            ("细节微颤", texture_amount, 0.0_f32, 1.0_f32, PURPLE_HI),
                        ];
                        for (i, (label, val, lo, hi, accent)) in feel_specs.iter().enumerate() {
                            let sy = feel_y + 11.0 * s + (i as f32) * (slider_row_h + slider_gap);
                            let ratio = (val - lo) / (hi - lo);
                            let val_txt = format!("{}%", (val * 100.0).round() as i32);
                            let active = self.hover == MainHit::FeelSlider(i) || self.dragging_slider == Some(i);
                            let tr = draw_modern_slider(
                                &srt_base,
                                sbr,
                                &self.fonts,
                                RectF::new(pad_x + f_pad_x, sy, f_w, slider_row_h),
                                label,
                                &val_txt,
                                ratio,
                                *accent,
                                active,
                            );
                            self.rects.feel_tracks[i] = tr;
                        }

                        // 5. 底部工具栏
                        let foot_y = feel_y + feel_h + gap + 1.0 * s;
                        let slot_w = (30.0 * 4.0 + 6.0) * s;
                        let slot_h = 30.0 * s;
                        self.rects.slot_selector = RectF::new(pad_x, foot_y, slot_w, slot_h);
                        let hover_slot = match self.hover {
                            MainHit::Slot(idx) => Some(idx),
                            _ => None,
                        };
                        draw_pad_slot_selector(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.slot_selector,
                            controller_index,
                            hover_slot,
                        );

                        let (hint_text, hint_col) = match hint_code {
                            1 => ("✓ 已按 LB+RB 开启", GREEN_HI),
                            2 => ("⏸ 已按 LB+RB 关闭", AMBER),
                            _ => ("LB+RB 快捷开关", TEXT_MUTED),
                        };
                        draw_text_aligned(
                            &srt_base,
                            sbr,
                            &self.fonts.tiny,
                            hint_text,
                            RectF::new(pad_x + slot_w + 10.0 * s, foot_y, 175.0 * s, slot_h),
                            col_hex(hint_col, 1.0),
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                        );

                        let btn_h = 28.0 * s;
                        let btn_y = foot_y + (slot_h - btn_h) * 0.5;
                        let btn_gap = 7.0 * s;
                        let mut bx = pad_x + cw;

                        let bw_adv = 84.0 * s;
                        bx -= bw_adv;
                        self.rects.btn_adv = RectF::new(bx, btn_y, bw_adv, btn_h);
                        draw_action_button(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.btn_adv,
                            "高级设置",
                            false,
                            self.hover == MainHit::BtnAdvanced,
                            true,
                        );

                        let bw_cal = 84.0 * s;
                        bx -= btn_gap + bw_cal;
                        self.rects.btn_cal = RectF::new(bx, btn_y, bw_cal, btn_h);
                        let cal_text = if cal_sec > 0 {
                            format!("校准 {cal_sec}s…")
                        } else {
                            "环境校准".to_string()
                        };
                        draw_action_button(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.btn_cal,
                            &cal_text,
                            true,
                            self.hover == MainHit::BtnCalibrate,
                            !auto_calibrating,
                        );

                        let bw_test = 84.0 * s;
                        bx -= btn_gap + bw_test;
                        self.rects.btn_test = RectF::new(bx, btn_y, bw_test, btn_h);
                        draw_action_button(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.btn_test,
                            if testing { "测试中…" } else { "测试震动" },
                            false,
                            self.hover == MainHit::BtnTest,
                            !testing,
                        );

                        let bw_rst = 80.0 * s;
                        bx -= btn_gap + bw_rst;
                        self.rects.btn_reset = RectF::new(bx, btn_y, bw_rst, btn_h);
                        draw_action_button(
                            &srt_base,
                            sbr,
                            &self.fonts,
                            self.rects.btn_reset,
                            "恢复默认",
                            false,
                            self.hover == MainHit::BtnReset,
                            true,
                        );

                        let _ = srt_base.EndDraw(None, None);
                    }
                    self.static_ui_dirty = false;
                }
            }
        }

        // 最终屏幕合成：1 次 GPU 贴图 + 仅动态绘制三联圆盘（0 次文字排版，极速 < 0.3ms！）
        unsafe {
            rt.BeginDraw();
            if let Some(srt) = &self.static_layer_rt {
                if let Ok(bmp) = srt.GetBitmap() {
                    let dst = RectF::new(0.0, 0.0, self.width, self.height).to_d2d();
                    rt.DrawBitmap(
                        &bmp,
                        Some(&dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        None,
                    );
                } else {
                    rt.Clear(Some(&col_hex(BG_WINDOW, 1.0)));
                }
            } else {
                rt.Clear(Some(&col_hex(BG_WINDOW, 1.0)));
            }

            let clip_r = pulse_rect.inset(2.0).to_d2d();
            rt.PushAxisAlignedClip(
                &clip_r,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            {
                let st = self.stage.lock().unwrap();
                st.draw(
                    &rt,
                    &brush,
                    &self.geo_cache,
                    self.ambient.as_ref(),
                    self.round_stroke.as_ref(),
                    stage_ox,
                    stage_oy,
                    false,
                    !show_active,
                );
            }
            rt.PopAxisAlignedClip();

            if rt.EndDraw(None, None).is_err() {
                self.rt = None;
                self.brush = None;
                self.ambient = None;
                self.static_layer_rt = None;
                self.static_layer_brush = None;
                self.static_ui_dirty = true;
            }
        }
    }

    fn on_poll_timer(&mut self) {
        if self.closing {
            return;
        }
        let (dirty, hseq, cseq, enabled, vis_on, hud_mode, has_audio) = {
            let d = self.ctx.shared.lock().unwrap();
            let lp = d.launch_burst_start.elapsed().as_secs_f32() < d.launch_burst_duration;
            let ha = lp || d.stats.total_rms > 26.0 || d.stats.left_output > 0.002 || d.stats.right_output > 0.002;
            (
                d.settings_dirty,
                d.hotkey_seq,
                d.calibration_done_seq,
                d.enabled,
                d.visualizer_enabled,
                d.hud_mode,
                ha,
            )
        };

        if hseq != self.seen_hotkey_seq {
            self.seen_hotkey_seq = hseq;
            self.mark_dirty_save();
            self.wake_render();
        }
        if cseq != self.seen_cal_seq {
            self.seen_cal_seq = cseq;
            self.mark_dirty_save();
            self.refresh_adv_window();
            self.wake_render();
        }
        if dirty && self.dirty_since.is_none() {
            self.dirty_since = Some(Instant::now());
        }
        if let Some(t) = self.dirty_since {
            if t.elapsed() >= Duration::from_millis(320) {
                self.dirty_since = None;
                self.ctx.save_settings();
            }
        }
        self.ctx.flush_logs_to_disk();

        if self.last_enabled != enabled {
            self.last_enabled = enabled;
            self.wake_render();
        }

        if !hud_mode {
            let iconic = unsafe { IsIconic(self.hwnd).as_bool() || !IsWindowVisible(self.hwnd).as_bool() };
            if !iconic {
                if has_audio && enabled && vis_on {
                    self.vsync_active.store(true, Ordering::Release);
                    self.ctx.vis_wake.wake();
                }
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
            } else {
                self.vsync_active.store(false, Ordering::Release);
            }
        }
    }

    fn on_close(&mut self) {
        if self.closing {
            return;
        }
        self.closing = true;
        close_advanced_window(&mut self.adv_hwnd);
        self.ctx.save_settings();
        self.ctx.flush_logs_to_disk();
        self.ctx.request_stop();
        {
            let mut d = self.ctx.shared.lock().unwrap();
            d.enabled = false;
            d.audio_left = 0.0;
            d.audio_right = 0.0;
            d.override_until = None;
        }
        if let Some(hud) = &mut self.hud {
            hud.shutdown(&self.ctx);
        }
        if let Some(h) = self.vsync_thread.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn spawn_vsync_pacer(
    ctx: Arc<AppContext>,
    hwnd: HWND,
    pending: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        let mut last_hz_check = Instant::now() - Duration::from_secs(10);
        let mut mon_hz = 60u32;
        let mut stride = 1u32;
        let mut dwm_ok = true;
        let mut short_flushes = 0u32;

        while !ctx.is_stopping() {
            if !active.load(Ordering::Acquire) {
                let woken = ctx.vis_wake.wait_timeout(Duration::from_millis(80));
                if !woken || ctx.is_stopping() {
                    continue;
                }
                let can_wake_main = {
                    let d = ctx.shared.lock().unwrap();
                    !d.hud_mode && ((d.enabled && d.visualizer_enabled) || d.stats.manual_override)
                };
                let visible = unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
                if !can_wake_main || !visible {
                    continue;
                }
                active.store(true, Ordering::Release);
            }

            if last_hz_check.elapsed() >= Duration::from_secs(2) {
                last_hz_check = Instant::now();
                mon_hz = get_window_refresh_hz(hwnd);
                stride = if mon_hz <= 144 {
                    1
                } else {
                    ((mon_hz as f32 / 120.0).round() as u32).max(2)
                };
            }

            if dwm_ok {
                for _ in 0..stride {
                    let t0 = Instant::now();
                    let res = unsafe { DwmFlush() };
                    if res.is_err() || t0.elapsed() < Duration::from_micros(800) {
                        short_flushes += 1;
                        if short_flushes > 6 {
                            dwm_ok = false;
                            break;
                        }
                    } else {
                        short_flushes = 0;
                    }
                }
            }
            if !dwm_ok {
                let ms = ((stride as f32 / mon_hz.max(30) as f32) * 1000.0).max(6.0) as u64;
                std::thread::sleep(Duration::from_millis(ms));
            }

            if ctx.is_stopping() {
                break;
            }
            // 仅当上一帧 WM_PAINT 已经完成绘制时，才通知重绘下一帧，绝不堆积消息队列！
            if !pending.swap(true, Ordering::AcqRel) {
                unsafe {
                    let _ = PostMessageW(hwnd, WM_APP_VSYNC, WPARAM(0), LPARAM(0));
                }
            }
        }
    })
}

pub fn run_main_window(ctx: Arc<AppContext>) -> windows::core::Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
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

        let cls = w!("XboxAudioRumbleStudioMainCls");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinst.into(),
            hIcon: hicon,
            hCursor: cur_arrow,
            lpszClassName: cls,
            hIconSm: hicon,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_SIZEBOX;
        let ex_style = WS_EX_APPWINDOW;
        let title_w: Vec<u16> = APP_TITLE.encode_utf16().chain(std::iter::once(0)).collect();

        let hwnd = CreateWindowExW(
            ex_style,
            cls,
            PCWSTR(title_w.as_ptr()),
            style,
            0,
            0,
            720,
            660,
            None,
            None,
            hinst,
            None,
        )?;

        let scale = detect_dpi_scale(hwnd);
        let client_w = (LOGIC_CLIENT_W * scale).round() as i32;
        let client_h = (LOGIC_CLIENT_H * scale).round() as i32;
        let mut adj = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        let _ = AdjustWindowRectEx(&mut adj, style, false, ex_style);
        let win_w = adj.right - adj.left;
        let win_h = adj.bottom - adj.top;

        let mut min_adj = RECT {
            left: 0,
            top: 0,
            right: (676.0 * scale).round() as i32,
            bottom: client_h,
        };
        let _ = AdjustWindowRectEx(&mut min_adj, style, false, ex_style);
        let min_track_w = min_adj.right - min_adj.left;
        let min_track_h = min_adj.bottom - min_adj.top;

        let scr_w = GetSystemMetrics(SM_CXSCREEN);
        let scr_h = GetSystemMetrics(SM_CYSCREEN);
        let pos_x = ((scr_w - win_w) / 2).max(0);
        let pos_y = ((scr_h - win_h) / 2 - (14.0 * scale).round() as i32).max(0);

        let _ = SetWindowPos(hwnd, HWND_TOPMOST, pos_x, pos_y, win_w, win_h, Default::default());
        apply_dark_titlebar(hwnd);

        let factory = create_d2d_factory()?;
        let dwrite = create_dwrite_factory()?;
        let fonts = UiFonts::new(dwrite.clone(), scale)?;
        let round_stroke = create_round_stroke(&factory).ok();

        let stage_val = StageCluster::new(scale);
        let geo_cache = StageGeoCache::build(&factory, stage_val.disc_left.r_core);
        let stage = Arc::new(Mutex::new(stage_val));
        let hud = HudController::spawn(
            Arc::clone(&ctx),
            Arc::clone(&stage),
            hwnd,
            scale,
        );

        let vsync_pending = Arc::new(AtomicBool::new(false));
        let vsync_active = Arc::new(AtomicBool::new(true));
        let in_size_move = Arc::new(AtomicBool::new(false));
        let vsync_thread = spawn_vsync_pacer(
            Arc::clone(&ctx),
            hwnd,
            Arc::clone(&vsync_pending),
            Arc::clone(&vsync_active),
        );

        let (init_en, init_vis) = {
            let d = ctx.shared.lock().unwrap();
            (d.enabled, d.visualizer_enabled)
        };

        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let state = Box::new(MainWinState {
            ctx: Arc::clone(&ctx),
            stage,
            factory,
            dwrite,
            fonts,
            round_stroke,
            geo_cache,
            hwnd,
            rt: None,
            brush: None,
            ambient: None,
            static_layer_rt: None,
            static_layer_brush: None,
            static_layer_size: (0, 0),
            static_ui_dirty: true,
            last_static_sig: 0,
            adv_hwnd: None,
            hud: Some(hud),
            vsync_pending,
            vsync_active,
            in_size_move,
            vsync_thread: Some(vsync_thread),
            width: (rc.right - rc.left).max(1) as f32,
            height: (rc.bottom - rc.top).max(1) as f32,
            scale,
            min_track_w,
            min_track_h,
            cur_arrow,
            cur_hand,
            tracking_mouse: false,
            hover: MainHit::None,
            dragging_slider: None,
            rects: LayoutRects::default(),
            vis_switch_pos: if init_vis { 1.0 } else { 0.0 },
            power_switch_pos: if init_en { 1.0 } else { 0.0 },
            mode_link_glows: [0.0; 5],
            last_frame_t: Instant::now(),
            dirty_since: None,
            seen_hotkey_seq: 0,
            seen_cal_seq: 0,
            last_enabled: init_en,
            closing: false,
            last_center_click_t: Instant::now() - Duration::from_secs(10),
            last_center_click_pt: (-9999.0, -9999.0),
            cached_pad_key: String::new(),
            cached_pad_w: 66.0 * scale,
            cached_dev_key: String::new(),
            cached_dev_w: 140.0 * scale,
        });

        let ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

        SetTimer(hwnd, TIMER_UI_POLL, 100, None);
        SetTimer(hwnd, TIMER_UNTOPMOST, 280, None);

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MainWinState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_ENTERSIZEMOVE => {
            st.in_size_move.store(true, Ordering::Release);
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            st.in_size_move.store(false, Ordering::Release);
            st.wake_render();
            return LRESULT(0);
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = st.min_track_w;
            mmi.ptMinTrackSize.y = st.min_track_h;
            return LRESULT(0);
        }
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
        WM_APP_VSYNC => {
            if !st.closing && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                if st.in_size_move.load(Ordering::Acquire) {
                    // 拖动/缩放窗口期间 Windows 的 Modal Move Loop 会频繁派发 WM_MOUSEMOVE 压制低优先级 WM_PAINT；
                    // 此时每帧仅 <0.3ms，直接渲染并提交即可保证拖动窗口时律动照样满帧丝滑！
                    st.step_and_render();
                    let _ = ValidateRect(hwnd, None);
                    st.vsync_pending.store(false, Ordering::Release);
                } else {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            } else {
                st.vsync_pending.store(false, Ordering::Release);
            }
            return LRESULT(0);
        }
        WM_PAINT => {
            st.step_and_render();
            let _ = ValidateRect(hwnd, None);
            st.vsync_pending.store(false, Ordering::Release);
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0 == TIMER_UI_POLL {
                st.on_poll_timer();
            } else if wparam.0 == TIMER_UNTOPMOST {
                let _ = KillTimer(hwnd, TIMER_UNTOPMOST);
                let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            }
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let hand = st.hover != MainHit::None || st.dragging_slider.is_some();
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
                let val = st.x_to_feel_val(idx, x);
                st.set_feel_val(idx, val);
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
            if st.hover != MainHit::None {
                st.hover = MainHit::None;
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            match st.hit_test(x, y) {
                MainHit::FeelSlider(idx) => {
                    st.dragging_slider = Some(idx);
                    SetCapture(hwnd);
                    let val = st.x_to_feel_val(idx, x);
                    st.set_feel_val(idx, val);
                }
                MainHit::CenterSphere => {
                    let now = Instant::now();
                    let dbl_ms = (GetDoubleClickTime() as u64).clamp(280, 750);
                    let dist = (x - st.last_center_click_pt.0).hypot(y - st.last_center_click_pt.1);
                    if now.duration_since(st.last_center_click_t) <= Duration::from_millis(dbl_ms)
                        && dist <= (14.0 * st.scale).max(12.0)
                    {
                        st.last_center_click_t = now - Duration::from_secs(10);
                        st.enter_hud_mode();
                    } else {
                        st.last_center_click_t = now;
                        st.last_center_click_pt = (x, y);
                    }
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
                return LRESULT(0);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            match st.hit_test(x, y) {
                MainHit::PadPill => st.cycle_controller(),
                MainHit::AudioPill => st.request_audio_reconnect(),
                MainHit::VisSwitch => st.toggle_visualizer(),
                MainHit::PowerSwitch => st.toggle_enabled(),
                MainHit::ModeCard(idx) => st.select_mode(idx),
                MainHit::Slot(idx) => st.set_controller_index(idx),
                MainHit::BtnReset => st.reset_feel(),
                MainHit::BtnTest => {
                    spawn_test_vibration(Arc::clone(&st.ctx));
                    st.wake_render();
                }
                MainHit::BtnCalibrate => st.start_calibration(),
                MainHit::BtnAdvanced => {
                    open_or_focus_advanced_window(
                        &mut st.adv_hwnd,
                        hwnd,
                        Arc::clone(&st.ctx),
                        st.factory.clone(),
                        st.dwrite.clone(),
                        st.scale,
                    );
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if st.hit_test(x, y) == MainHit::CenterSphere {
                st.enter_hud_mode();
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
            if let MainHit::FeelSlider(idx) = st.hover {
                let (lo, hi) = if idx == 0 { (0.10_f32, 1.0_f32) } else { (0.0_f32, 1.0_f32) };
                let step = (hi - lo) * 0.02 * if delta > 0 { 1.0 } else { -1.0 };
                let cur = st.get_feel_val(idx);
                st.set_feel_val(idx, cur + step);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wparam.0 == 0x20 {
                st.toggle_enabled();
                return LRESULT(0);
            }
        }
        WM_APP_HUD_RESTORE => {
            st.exit_hud_mode();
            return LRESULT(0);
        }
        WM_APP_HUD_MOVED => {
            let hx = wparam.0 as i32;
            let hy = lparam.0 as i32;
            {
                let mut d = st.ctx.shared.lock().unwrap();
                d.hud_pos = Some((hx, hy));
                d.settings_dirty = true;
            }
            st.mark_dirty_save();
            return LRESULT(0);
        }
        WM_APP_HUD_SPACE => {
            st.toggle_enabled();
            return LRESULT(0);
        }
        WM_APP_HUD_CLOSE | WM_CLOSE => {
            st.on_close();
            return LRESULT(0);
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_UI_POLL);
            let _ = KillTimer(hwnd, TIMER_UNTOPMOST);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}
