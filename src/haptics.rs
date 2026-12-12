use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{s, w};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XINPUT_VIBRATION};

use crate::state::{clamp01, AppContext};

const XINPUT_SUCCESS: u32 = 0;
const LB_RB_MASK: u16 = 0x0100 | 0x0200;

type FnXInputGetState = unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32;
type FnXInputSetState = unsafe extern "system" fn(u32, *const XINPUT_VIBRATION) -> u32;

pub struct XInputApi {
    get_state: Option<FnXInputGetState>,
    set_state: Option<FnXInputSetState>,
}

impl XInputApi {
    pub fn load() -> Self {
        unsafe {
            let dlls = [w!("xinput1_4.dll"), w!("xinput1_3.dll"), w!("xinput9_1_0.dll")];
            for name in dlls {
                if let Ok(module) = LoadLibraryW(name) {
                    let g = GetProcAddress(module, s!("XInputGetState"));
                    let s_fn = GetProcAddress(module, s!("XInputSetState"));
                    if let (Some(g), Some(s_fn)) = (g, s_fn) {
                        let get_state: FnXInputGetState = std::mem::transmute(g);
                        let set_state: FnXInputSetState = std::mem::transmute(s_fn);
                        return Self {
                            get_state: Some(get_state),
                            set_state: Some(set_state),
                        };
                    }
                }
            }
        }
        Self {
            get_state: None,
            set_state: None,
        }
    }

    pub fn get_state(&self, index: u32) -> Option<XINPUT_STATE> {
        let f = self.get_state?;
        let mut st = XINPUT_STATE::default();
        let rc = unsafe { f(index, &mut st) };
        if rc == XINPUT_SUCCESS {
            Some(st)
        } else {
            None
        }
    }

    pub fn set_vibration(&self, index: u32, left: f32, right: f32) {
        if let Some(f) = self.set_state {
            let vib = XINPUT_VIBRATION {
                wLeftMotorSpeed: (clamp01(left) * 65535.0) as u16,
                wRightMotorSpeed: (clamp01(right) * 65535.0) as u16,
            };
            unsafe {
                let _ = f(index, &vib);
            }
        }
    }
}

pub fn controller_io_thread(ctx: Arc<AppContext>) {
    let api = XInputApi::load();
    let mut combo_latched = false;
    let mut last_toggle_at = Instant::now() - Duration::from_secs(1);
    let mut watched_index: Option<u32> = None;
    let mut connected = false;
    let mut next_disconnected_poll = Instant::now();
    let mut last_sent: Option<(u32, u16, u16)> = None;
    let mut last_sent_at = Instant::now();

    while !ctx.is_stopping() {
        let now = Instant::now();
        let controller_index = {
            let d = ctx.shared.lock().unwrap();
            d.controller_index.min(3)
        };

        if watched_index != Some(controller_index) {
            if let Some(old_idx) = watched_index {
                api.set_vibration(old_idx, 0.0, 0.0);
            }
            watched_index = Some(controller_index);
            connected = false;
            combo_latched = false;
            next_disconnected_poll = now;
            last_sent = None;
        }

        if connected || now >= next_disconnected_poll {
            if let Some(st) = api.get_state(controller_index) {
                connected = true;
                let buttons = st.Gamepad.wButtons.0;
                let both_pressed = (buttons & LB_RB_MASK) == LB_RB_MASK;

                if both_pressed {
                    if !combo_latched && now.duration_since(last_toggle_at) >= Duration::from_millis(250) {
                        combo_latched = true;
                        last_toggle_at = now;
                        let new_enabled = {
                            let mut d = ctx.shared.lock().unwrap();
                            let ne = !d.enabled;
                            d.enabled = ne;
                            d.hotkey_notice_at = Some(now);
                            d.hotkey_notice_enabled = ne;
                            d.hotkey_seq = d.hotkey_seq.wrapping_add(1);
                            d.settings_dirty = true;
                            if ne {
                                d.override_left = 0.28;
                                d.override_right = 0.28;
                                d.override_until = Some(now + Duration::from_millis(90));
                                d.launch_burst_start = now;
                                d.launch_burst_duration = 0.42;
                            } else {
                                d.override_left = 0.0;
                                d.override_right = 0.0;
                                d.override_until = None;
                                d.audio_left = 0.0;
                                d.audio_right = 0.0;
                            }
                            ne
                        };
                        ctx.vis_wake.wake();
                        ctx.push_log(format!(
                            "手柄 LB + RB 快捷键: 震动已{}",
                            if new_enabled { "开启" } else { "关闭" }
                        ));
                    }
                } else if (buttons & LB_RB_MASK) == 0 {
                    combo_latched = false;
                }
            } else {
                connected = false;
                combo_latched = false;
                next_disconnected_poll = now + Duration::from_millis(450);
                last_sent = None;
            }
        }

        let (out_left, out_right, should_wake) = {
            let mut d = ctx.shared.lock().unwrap();
            let is_ovr = d.override_until.map(|u| now < u).unwrap_or(false);
            let (ol, or) = if is_ovr {
                (d.override_left, d.override_right)
            } else if d.enabled {
                (d.audio_left, d.audio_right)
            } else {
                (0.0, 0.0)
            };

            d.stats.controller_connected = connected;
            d.stats.manual_override = is_ovr;
            d.stats.left_output = if connected { ol } else { 0.0 };
            d.stats.right_output = if connected { or } else { 0.0 };
            d.stats.peak_left = (d.stats.peak_left * 0.96).max(d.stats.left_output);
            d.stats.peak_right = (d.stats.peak_right * 0.96).max(d.stats.right_output);
            let wake = d.visualizer_enabled || d.hud_mode;
            (ol, or, wake)
        };

        if connected {
            let lv = (clamp01(out_left) * 65535.0) as u16;
            let rv = (clamp01(out_right) * 65535.0) as u16;
            let key = (controller_index, lv, rv);
            let active_rumble = lv > 0 || rv > 0;
            if active_rumble && should_wake {
                ctx.vis_wake.wake();
            }
            if last_sent != Some(key)
                || (active_rumble && now.duration_since(last_sent_at) >= Duration::from_millis(48))
            {
                api.set_vibration(controller_index, out_left, out_right);
                last_sent = Some(key);
                last_sent_at = now;
            }
        }

        std::thread::sleep(Duration::from_millis(16));
    }

    if let Some(idx) = watched_index {
        api.set_vibration(idx, 0.0, 0.0);
    }
}

pub fn spawn_test_vibration(ctx: Arc<AppContext>) {
    {
        let mut d = ctx.shared.lock().unwrap();
        if d.testing_vibration {
            return;
        }
        d.testing_vibration = true;
    }

    std::thread::spawn(move || {
        let api = XInputApi::load();
        let idx = {
            let d = ctx.shared.lock().unwrap();
            d.controller_index.min(3)
        };

        if api.get_state(idx).is_none() {
            ctx.push_log(format!("测试未执行: 手柄 {} 当前未连接。", idx + 1));
            ctx.shared.lock().unwrap().testing_vibration = false;
            return;
        }

        ctx.push_log("开始测试震动（左低频 → 右高频 → 双马达齐震）...");
        let steps = [(0.55_f32, 0.0_f32, 220_u64), (0.0, 0.55, 220), (0.85, 0.85, 280)];
        for (l, r, ms) in steps {
            if ctx.is_stopping() {
                break;
            }
            {
                let mut d = ctx.shared.lock().unwrap();
                d.override_left = l;
                d.override_right = r;
                d.override_until = Some(Instant::now() + Duration::from_millis(ms + 50));
            }
            ctx.vis_wake.wake();
            std::thread::sleep(Duration::from_millis(ms));
        }

        {
            let mut d = ctx.shared.lock().unwrap();
            d.override_left = 0.0;
            d.override_right = 0.0;
            d.override_until = None;
            d.testing_vibration = false;
        }
        ctx.push_log("测试震动完成。");
    });
}
