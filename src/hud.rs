use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Ime::ImmAssociateContext;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessagePos,
    GetWindowLongPtrW, IsWindow, LoadCursorW, LoadImageW, MsgWaitForMultipleObjects,
    PeekMessageW, PostMessageW, RegisterClassExW, SetCursor, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_DBLCLKS, GWLP_USERDATA, HCURSOR, HICON, HTCLIENT,
    HTTRANSPARENT, HWND_TOPMOST, IDC_HAND, IDC_SIZEALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED,
    MSG, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNA,
    ULW_ALPHA, UpdateLayeredWindow, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_QUIT, WM_SETCURSOR, WNDCLASSEXW, WS_EX_APPWINDOW,
    WS_EX_LAYERED, WS_EX_TOPMOST, WS_POPUP,
};

use crate::d2d_ui::{
    clamp_to_virtual_screen, col_rgb, create_d2d_factory, create_dc_rt, create_round_stroke,
    get_window_refresh_hz,
};
use crate::stage::{StageCluster, StageGeoCache};
use crate::state::{clamp_f32, AppContext, APP_TITLE};

pub const WM_APP_HUD_RESTORE: u32 = 0x8000 + 101;
pub const WM_APP_HUD_MOVED: u32 = 0x8000 + 102;
pub const WM_APP_HUD_SPACE: u32 = 0x8000 + 103;
pub const WM_APP_HUD_CLOSE: u32 = 0x8000 + 104;

struct HudCmd {
    want_visible: bool,
    show_seq: u64,
    target_pos: (i32, i32),
}

pub struct HudController {
    cmd: Arc<Mutex<HudCmd>>,
    main_hwnd_raw: isize,
    thread: Option<std::thread::JoinHandle<()>>,
    stop_local: Arc<AtomicBool>,
}

impl HudController {
    pub fn spawn(
        ctx: Arc<AppContext>,
        stage: Arc<Mutex<StageCluster>>,
        main_hwnd: HWND,
        scale: f32,
    ) -> Self {
        let cmd = Arc::new(Mutex::new(HudCmd {
            want_visible: false,
            show_seq: 0,
            target_pos: (220, 180),
        }));
        let stop_local = Arc::new(AtomicBool::new(false));
        let cmd_bg = Arc::clone(&cmd);
        let stop_bg = Arc::clone(&stop_local);
        let main_raw = main_hwnd.0 as isize;

        let handle = std::thread::spawn(move || {
            hud_thread_main(ctx, stage, main_raw, cmd_bg, stop_bg, scale);
        });

        Self {
            cmd,
            main_hwnd_raw: main_raw,
            thread: Some(handle),
            stop_local,
        }
    }

    pub fn request_show(&self, x: i32, y: i32, ctx: &AppContext) {
        if let Ok(mut c) = self.cmd.lock() {
            c.want_visible = true;
            c.target_pos = (x, y);
            c.show_seq = c.show_seq.wrapping_add(1);
        }
        ctx.vis_wake.wake();
    }

    pub fn request_hide(&self, ctx: &AppContext) {
        if let Ok(mut c) = self.cmd.lock() {
            c.want_visible = false;
        }
        ctx.vis_wake.wake();
    }

    pub fn shutdown(&mut self, ctx: &AppContext) {
        self.stop_local.store(true, Ordering::Release);
        self.request_hide(ctx);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
        let _ = self.main_hwnd_raw;
    }
}

struct HudWinState {
    hwnd: HWND,
    main_hwnd: HWND,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    scale: f32,
    visible: bool,
    hit_discs_r2: [(f32, f32, f32); 3],

    pressing: bool,
    dragging: bool,
    pos_dirty: bool,
    drag_pt0: (i32, i32),
    win_pt0: (i32, i32),
    last_down_t: Instant,
    last_down_pt: (i32, i32),
    last_click_dragged: bool,

    cur_hand: HCURSOR,
    cur_move: HCURSOR,

    mem_dc: HDC,
    dib_hbmp: HBITMAP,
    old_bmp: HGDIOBJ,
    dc_rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
}

impl HudWinState {
    unsafe fn create(
        factory: &ID2D1Factory,
        main_hwnd: HWND,
        w: i32,
        h: i32,
        scale: f32,
        hit_discs_r2: [(f32, f32, f32); 3],
    ) -> windows::core::Result<Box<Self>> {
        let hinst = GetModuleHandleW(None)?;
        let cur_hand = LoadCursorW(None, IDC_HAND).unwrap_or_default();
        let cur_move = LoadCursorW(None, IDC_SIZEALL).unwrap_or_default();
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

        let cls_name = w!("XboxAudioRumbleStudioHudCls");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(hud_wnd_proc),
            hInstance: hinst.into(),
            hIcon: hicon,
            hCursor: cur_hand,
            lpszClassName: cls_name,
            hIconSm: hicon,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let title_w: Vec<u16> = APP_TITLE.encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_APPWINDOW,
            cls_name,
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            120,
            120,
            w,
            h,
            None,
            None,
            hinst,
            None,
        )?;
        let _ = ImmAssociateContext(hwnd, windows::Win32::UI::Input::Ime::HIMC::default());

        let mem_dc = CreateCompatibleDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let dib_hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)?;
        let old_bmp = SelectObject(mem_dc, dib_hbmp);
        if !bits_ptr.is_null() {
            std::ptr::write_bytes(bits_ptr as *mut u8, 0, (w * h * 4) as usize);
        }

        let dc_rt = create_dc_rt(factory)?;
        let rt_tmp: ID2D1RenderTarget = dc_rt.cast()?;
        let brush = rt_tmp.CreateSolidColorBrush(&col_rgb(1.0, 1.0, 1.0, 1.0), None)?;

        let mut boxed = Box::new(Self {
            hwnd,
            main_hwnd,
            w,
            h,
            x: 120,
            y: 120,
            scale,
            visible: false,
            hit_discs_r2,
            pressing: false,
            dragging: false,
            pos_dirty: false,
            drag_pt0: (0, 0),
            win_pt0: (0, 0),
            last_down_t: Instant::now() - Duration::from_secs(10),
            last_down_pt: (-9999, -9999),
            last_click_dragged: false,
            cur_hand,
            cur_move,
            mem_dc,
            dib_hbmp,
            old_bmp,
            dc_rt,
            brush,
        });

        let ptr = &mut *boxed as *mut Self as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        Ok(boxed)
    }

    fn is_interacting(&self) -> bool {
        self.pressing || self.dragging
    }

    unsafe fn render_frame(
        &self,
        geo_cache: &StageGeoCache,
        round_stroke: Option<&ID2D1StrokeStyle>,
        stage: &StageCluster,
    ) {
        let rc = RECT {
            left: 0,
            top: 0,
            right: self.w,
            bottom: self.h,
        };
        if self.dc_rt.BindDC(self.mem_dc, &rc).is_err() {
            return;
        }
        let rt: ID2D1RenderTarget = match self.dc_rt.cast() {
            Ok(r) => r,
            Err(_) => return,
        };
        rt.BeginDraw();
        rt.Clear(Some(&col_rgb(0.0, 0.0, 0.0, 0.0)));
        stage.draw(&rt, &self.brush, geo_cache, None, round_stroke, 0.0, 0.0, true, false);
        let _ = rt.EndDraw(None, None);
    }

    unsafe fn present(&mut self) {
        if !self.visible || self.hwnd.0.is_null() || !IsWindow(self.hwnd).as_bool() {
            return;
        }
        let sz = SIZE { cx: self.w, cy: self.h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if self.pos_dirty {
            self.pos_dirty = false;
            let pt_dst = POINT { x: self.x, y: self.y };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        } else {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                Some(&sz),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    unsafe fn show_at(&mut self, x: i32, y: i32) {
        if self.hwnd.0.is_null() || !IsWindow(self.hwnd).as_bool() {
            return;
        }
        let (nx, ny) = clamp_to_virtual_screen(x, y, self.w, self.h);
        self.x = nx;
        self.y = ny;
        self.pressing = false;
        self.dragging = false;
        self.pos_dirty = false;
        self.last_down_t = Instant::now() - Duration::from_secs(10);

        let pt_dst = POINT { x: nx, y: ny };
        let sz = SIZE { cx: self.w, cy: self.h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            self.hwnd,
            None,
            Some(&pt_dst),
            Some(&sz),
            self.mem_dc,
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = SetWindowPos(
            self.hwnd,
            HWND_TOPMOST,
            nx,
            ny,
            self.w,
            self.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(self.hwnd, SW_SHOWNA);
        self.visible = true;
    }

    unsafe fn hide(&mut self) {
        if self.pressing {
            let _ = ReleaseCapture();
        }
        if !self.hwnd.0.is_null() && IsWindow(self.hwnd).as_bool() {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
        self.pressing = false;
        self.dragging = false;
        self.pos_dirty = false;
    }

    unsafe fn pump_messages(&mut self) {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if self.pos_dirty && self.visible && !self.hwnd.0.is_null() && IsWindow(self.hwnd).as_bool() {
            self.pos_dirty = false;
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                self.x,
                self.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    unsafe fn trigger_restore(&mut self) {
        if !self.visible {
            return;
        }
        self.last_down_t = Instant::now() - Duration::from_secs(10);
        self.hide();
        let _ = PostMessageW(self.main_hwnd, WM_APP_HUD_RESTORE, WPARAM(0), LPARAM(0));
    }

    unsafe fn destroy(&mut self) {
        self.visible = false;
        if !self.hwnd.0.is_null() && IsWindow(self.hwnd).as_bool() {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
        self.hwnd = HWND(std::ptr::null_mut());
        if !self.mem_dc.0.is_null() {
            if !self.old_bmp.0.is_null() {
                SelectObject(self.mem_dc, self.old_bmp);
                self.old_bmp = HGDIOBJ::default();
            }
            if !self.dib_hbmp.0.is_null() {
                let _ = DeleteObject(self.dib_hbmp);
                self.dib_hbmp = HBITMAP::default();
            }
            let _ = DeleteDC(self.mem_dc);
            self.mem_dc = HDC::default();
        }
    }
}

impl Drop for HudWinState {
    fn drop(&mut self) {
        unsafe {
            self.destroy();
        }
    }
}

unsafe fn msg_screen_pt() -> (i32, i32) {
    let mp = GetMessagePos();
    let x = (mp & 0xFFFF) as i16 as i32;
    let y = ((mp >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn hud_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HudWinState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as f32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let lx = sx - st.x as f32;
            let ly = sy - st.y as f32;
            for (dcx, dcy, dr2) in st.hit_discs_r2 {
                let dx = lx - dcx;
                let dy = ly - dcy;
                if dx * dx + dy * dy <= dr2 {
                    return LRESULT(HTCLIENT as isize);
                }
            }
            return LRESULT(HTTRANSPARENT as isize);
        }
        WM_SETCURSOR => {
            SetCursor(if st.dragging { st.cur_move } else { st.cur_hand });
            return LRESULT(1);
        }
        WM_LBUTTONDOWN => {
            let (mx, my) = msg_screen_pt();
            let now = Instant::now();
            let dbl_ms = (GetDoubleClickTime() as u64).clamp(280, 750);
            let dbl_slop = (14.0 * st.scale).max(12.0);
            let dist = ((mx - st.last_down_pt.0) as f32).hypot((my - st.last_down_pt.1) as f32);
            if !st.last_click_dragged
                && now.duration_since(st.last_down_t) <= Duration::from_millis(dbl_ms)
                && dist <= dbl_slop
            {
                st.trigger_restore();
                return LRESULT(0);
            }
            st.last_down_t = now;
            st.last_down_pt = (mx, my);
            st.last_click_dragged = false;
            st.pressing = true;
            st.dragging = false;
            st.drag_pt0 = (mx, my);
            st.win_pt0 = (st.x, st.y);
            SetCapture(hwnd);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if st.pressing {
                let (mx, my) = msg_screen_pt();
                let dx = mx - st.drag_pt0.0;
                let dy = my - st.drag_pt0.1;
                if st.dragging || dx * dx + dy * dy >= 25 {
                    st.dragging = true;
                    st.last_click_dragged = true;
                    SetCursor(st.cur_move);
                    st.x = st.win_pt0.0 + dx;
                    st.y = st.win_pt0.1 + dy;
                    st.pos_dirty = true;
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if st.pressing {
                let was_drag = st.dragging;
                st.pressing = false;
                st.dragging = false;
                let _ = ReleaseCapture();
                if was_drag {
                    let _ = PostMessageW(
                        st.main_hwnd,
                        WM_APP_HUD_MOVED,
                        WPARAM(st.x as usize),
                        LPARAM(st.y as isize),
                    );
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            st.trigger_restore();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            if vk == 0x1B {
                st.trigger_restore();
                return LRESULT(0);
            } else if vk == 0x20 {
                let _ = PostMessageW(st.main_hwnd, WM_APP_HUD_SPACE, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            let _ = PostMessageW(st.main_hwnd, WM_APP_HUD_CLOSE, WPARAM(0), LPARAM(0));
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn hud_thread_main(
    ctx: Arc<AppContext>,
    stage: Arc<Mutex<StageCluster>>,
    main_hwnd_raw: isize,
    cmd: Arc<Mutex<HudCmd>>,
    stop_local: Arc<AtomicBool>,
    scale: f32,
) {
    let com_ok = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
        .is_ok()
    };
    let Ok(factory) = create_d2d_factory() else {
        ctx.push_log("悬浮窗 Direct2D 工厂初始化失败。");
        if com_ok {
            unsafe { windows::Win32::System::Com::CoUninitialize(); }
        }
        return;
    };
    let main_hwnd = HWND(main_hwnd_raw as *mut c_void);
    let round_stroke = create_round_stroke(&factory).ok();
    let r_core_motor = stage.lock().unwrap().disc_left.r_core;
    let geo_cache = StageGeoCache::build(&factory, r_core_motor);

    let mut hud_win: Option<Box<HudWinState>> = None;
    let mut applied_seq = 0u64;
    let mut last_hz_check = Instant::now() - Duration::from_secs(10);
    let mut mon_hz = 60u32;
    let mut fast_stride = 1u32;
    let mut dwm_ok = true;
    let mut short_flushes = 0u32;
    let mut last_t = Instant::now();

    while !ctx.is_stopping() && !stop_local.load(Ordering::Acquire) {
        let (want, seq, (tx, ty)) = {
            let c = cmd.lock().unwrap();
            (c.want_visible, c.show_seq, c.target_pos)
        };

        if !want {
            if let Some(hw) = hud_win.as_mut() {
                if hw.visible {
                    unsafe { hw.hide(); }
                }
                unsafe { hw.pump_messages(); }
            }
            ctx.vis_wake.wait_timeout(Duration::from_millis(60));
            last_t = Instant::now();
            continue;
        }

        // 确保悬浮窗存在
        if hud_win.is_none() {
            let (sw, sh, hits) = {
                let st = stage.lock().unwrap();
                (st.sw as i32, st.sh as i32, st.hit_discs_r2())
            };
            match unsafe { HudWinState::create(&factory, main_hwnd, sw, sh, scale, hits) } {
                Ok(w) => {
                    hud_win = Some(w);
                    applied_seq = 0;
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(80));
                    continue;
                }
            }
        }

        let hw = hud_win.as_mut().unwrap();
        if applied_seq != seq {
            applied_seq = seq;
            {
                let st = stage.lock().unwrap();
                unsafe { hw.render_frame(&geo_cache, round_stroke.as_ref(), &st); }
            }
            unsafe { hw.show_at(tx, ty); }
            last_t = Instant::now();
        }

        unsafe { hw.pump_messages(); }
        if !hw.visible {
            // 用户刚刚双击还原了主界面
            if let Ok(mut c) = cmd.lock() {
                c.want_visible = false;
            }
            continue;
        }

        let (total_rms, beat, l_out, r_out, spec_l, spec_r, man_ovr, launch_prog) = {
            let d = ctx.shared.lock().unwrap();
            let lp = {
                let el = d.launch_burst_start.elapsed().as_secs_f32();
                if el >= 0.0 && el < d.launch_burst_duration {
                    Some(el / d.launch_burst_duration)
                } else {
                    None
                }
            };
            (
                d.stats.total_rms,
                d.stats.beat_pulse,
                d.stats.left_output,
                d.stats.right_output,
                d.stats.spectrum_l,
                d.stats.spectrum_r,
                d.stats.manual_override,
                lp,
            )
        };

        let audio_active = clamp_f32((total_rms - 25.0) / 110.0, 0.0, 1.0);
        let has_signal = launch_prog.is_some() || audio_active > 0.005 || l_out > 0.002 || r_out > 0.002;
        let settled = stage.lock().unwrap().is_settled();

        if !has_signal && settled && !hw.is_interacting() {
            unsafe {
                let _ = MsgWaitForMultipleObjects(None, false, 25, QS_ALLINPUT);
                hw.pump_messages();
            }
            last_t = Instant::now();
            continue;
        }

        // 每 2 秒自动检测当前显示器刷新率
        if last_hz_check.elapsed() >= Duration::from_secs(2) {
            last_hz_check = Instant::now();
            mon_hz = get_window_refresh_hz(hw.hwnd);
            fast_stride = if mon_hz <= 144 {
                1
            } else {
                ((mon_hz as f32 / 120.0).round() as u32).max(2)
            };
        }

        let peak_motion = stage.lock().unwrap().peak_motion();
        let interacting = hw.is_interacting();
        let need_full_hz = interacting
            || launch_prog.is_some()
            || beat > 0.12
            || peak_motion > 0.14
            || l_out > 0.08
            || r_out > 0.08;
        let stride = if interacting {
            1
        } else if need_full_hz {
            fast_stride
        } else if mon_hz >= 90 {
            fast_stride * 2
        } else {
            fast_stride
        };

        if dwm_ok {
            for _ in 0..stride {
                let t0 = Instant::now();
                let res = unsafe { DwmFlush() };
                unsafe { hw.pump_messages(); }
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
            let ms = ((stride as f32 / mon_hz.max(30) as f32) * 1000.0).max(4.0) as u64;
            std::thread::sleep(Duration::from_millis(ms));
            unsafe { hw.pump_messages(); }
        }

        if !hw.visible {
            continue;
        }

        let t_now = Instant::now();
        let dt = clamp_f32(t_now.duration_since(last_t).as_secs_f32(), 0.003, 0.050);
        last_t = t_now;

        {
            let mut st = stage.lock().unwrap();
            st.step(dt, total_rms, beat, l_out, r_out, &spec_l, &spec_r, man_ovr, launch_prog);
            unsafe { hw.render_frame(&geo_cache, round_stroke.as_ref(), &st); }
        }
        unsafe { hw.present(); }
    }

    drop(hud_win);
    drop(geo_cache);
    drop(round_stroke);
    drop(factory);
    if com_ok {
        unsafe { windows::Win32::System::Com::CoUninitialize(); }
    }
}
