use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

pub const APP_TITLE: &str = "Xbox Audio Rumble Studio";
pub const LOG_LINE_LIMIT: usize = 200;
pub const MAX_RMS_DISPLAY: f32 = 5500.0;

// ---------------------------------------------------------------------------
// 主题配色（午夜丝绒声学暗夜 · Acoustic Halo Studio）
// ---------------------------------------------------------------------------

pub const BG_WINDOW: u32 = 0x090b12;
pub const BG_CARD: u32 = 0x111420;
pub const BG_CARD_HI: u32 = 0x191e30;
pub const BG_INSET: u32 = 0x0a0d16;
pub const BG_BTN: u32 = 0x171d2e;
pub const BG_BTN_HOVER: u32 = 0x212a42;

pub const BORDER: u32 = 0x1e253a;
pub const BORDER_HI: u32 = 0x334061;
pub const RIM_TOP: u32 = 0x2b3552;

pub const TEXT_MAIN: u32 = 0xf4f6fc;
pub const TEXT_SUB: u32 = 0x9aa6c2;
pub const TEXT_MUTED: u32 = 0x606d8a;

pub const GREEN: u32 = 0x10b981;
pub const GREEN_HI: u32 = 0x34d399;
pub const BLUE_BG: u32 = 0x122242;
pub const CYAN: u32 = 0x06b6d4;
pub const CYAN_HI: u32 = 0x38bdf8;
pub const TEAL: u32 = 0x2dd4bf;
pub const AMBER: u32 = 0xf59e0b;
pub const ORANGE: u32 = 0xfb923c;
pub const PURPLE_HI: u32 = 0xc084fc;
pub const RED: u32 = 0xef4444;

pub const MODE_NAMES: [&str; 5] = ["智能自动", "人声清晰", "低频沉浸", "轻柔细腻", "全频强劲"];

#[derive(Clone, Copy)]
pub struct ModeCardMeta {
    pub name: &'static str,
    pub subtitle: &'static str,
    pub accent: u32,
}

pub const MODE_CARDS: [ModeCardMeta; 5] = [
    ModeCardMeta { name: "智能自动", subtitle: "自动适配场景", accent: CYAN_HI },
    ModeCardMeta { name: "人声清晰", subtitle: "对白 · 播客", accent: TEAL },
    ModeCardMeta { name: "低频沉浸", subtitle: "音乐 · 鼓点", accent: GREEN_HI },
    ModeCardMeta { name: "轻柔细腻", subtitle: "ASMR · 助眠", accent: PURPLE_HI },
    ModeCardMeta { name: "全频强劲", subtitle: "游戏 · 影院", accent: ORANGE },
];

pub fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    v.clamp(lo, hi)
}

pub fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

pub fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64 {
    v.clamp(lo, hi)
}

// ---------------------------------------------------------------------------
// 模式参数与持久化数据结构（100% 兼容旧版 schema_version = 2 JSON）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModeProfile {
    pub auto_profile: bool,
    pub intensity: f32,
    pub rhythm_punch: f32,
    pub texture_amount: f32,
    pub dual_motor_mode: bool,
    pub vocal_only_mode: bool,
    pub adaptive_threshold: bool,
    pub vibration_threshold: f32,
    pub dead_zone: f32,
    pub attack_rate: f32,
    pub release_rate: f32,
    pub map_in_max: f32,
    pub gamma_correction: f32,
    pub vocal_low: i32,
    pub vocal_high: i32,
    pub bass_high: i32,
}

impl ModeProfile {
    pub fn factory(mode: &str) -> Self {
        match mode {
            "人声清晰" => Self {
                auto_profile: false,
                dual_motor_mode: false,
                vocal_only_mode: true,
                adaptive_threshold: true,
                intensity: 0.72,
                rhythm_punch: 0.18,
                texture_amount: 0.68,
                vibration_threshold: 145.0,
                map_in_max: 3200.0,
                gamma_correction: 1.05,
                attack_rate: 0.68,
                release_rate: 0.46,
                dead_zone: 0.012,
                vocal_low: 180,
                vocal_high: 4600,
                bass_high: 165,
            },
            "低频沉浸" => Self {
                auto_profile: false,
                dual_motor_mode: true,
                vocal_only_mode: false,
                adaptive_threshold: true,
                intensity: 0.86,
                rhythm_punch: 0.92,
                texture_amount: 0.22,
                vibration_threshold: 175.0,
                map_in_max: 4600.0,
                gamma_correction: 1.38,
                attack_rate: 0.80,
                release_rate: 0.46,
                dead_zone: 0.013,
                vocal_low: 550,
                vocal_high: 5200,
                bass_high: 215,
            },
            "轻柔细腻" => Self {
                auto_profile: false,
                dual_motor_mode: false,
                vocal_only_mode: true,
                adaptive_threshold: true,
                intensity: 0.40,
                rhythm_punch: 0.10,
                texture_amount: 0.84,
                vibration_threshold: 65.0,
                map_in_max: 2300.0,
                gamma_correction: 0.82,
                attack_rate: 0.56,
                release_rate: 0.42,
                dead_zone: 0.010,
                vocal_low: 280,
                vocal_high: 8000,
                bass_high: 175,
            },
            "全频强劲" => Self {
                auto_profile: false,
                dual_motor_mode: true,
                vocal_only_mode: false,
                adaptive_threshold: true,
                intensity: 0.96,
                rhythm_punch: 0.95,
                texture_amount: 0.72,
                vibration_threshold: 155.0,
                map_in_max: 3900.0,
                gamma_correction: 0.92,
                attack_rate: 0.88,
                release_rate: 0.44,
                dead_zone: 0.013,
                vocal_low: 320,
                vocal_high: 7200,
                bass_high: 280,
            },
            _ => Self {
                // "智能自动"
                auto_profile: true,
                dual_motor_mode: true,
                vocal_only_mode: false,
                adaptive_threshold: true,
                intensity: 0.76,
                rhythm_punch: 0.72,
                texture_amount: 0.56,
                vibration_threshold: 165.0,
                map_in_max: 4200.0,
                gamma_correction: 1.28,
                attack_rate: 0.72,
                release_rate: 0.44,
                dead_zone: 0.012,
                vocal_low: 180,
                vocal_high: 5400,
                bass_high: 210,
            },
        }
    }

    pub fn sanitize(&mut self, mode_name: &str) {
        self.auto_profile = mode_name == "智能自动";
        self.intensity = self.intensity.clamp(0.10, 1.0);
        self.rhythm_punch = self.rhythm_punch.clamp(0.0, 1.0);
        self.texture_amount = self.texture_amount.clamp(0.0, 1.0);
        self.vibration_threshold = self.vibration_threshold.clamp(40.0, 8000.0);
        self.dead_zone = self.dead_zone.clamp(0.0, 0.30);
        self.attack_rate = self.attack_rate.clamp(0.02, 1.0);
        self.release_rate = self.release_rate.clamp(0.02, 1.0);
        self.map_in_max = self.map_in_max.clamp(600.0, 14000.0);
        self.gamma_correction = self.gamma_correction.clamp(0.3, 2.8);
        self.vocal_low = self.vocal_low.clamp(80, 4800);
        self.vocal_high = self.vocal_high.clamp(300, 9600);
        self.bass_high = self.bass_high.clamp(60, 1800);
        if self.vocal_low >= self.vocal_high {
            self.vocal_high = (self.vocal_low + 200).min(9600);
        }
    }

    pub fn reset_advanced_from(&mut self, factory: &ModeProfile) {
        self.dual_motor_mode = factory.dual_motor_mode;
        self.vocal_only_mode = factory.vocal_only_mode;
        self.adaptive_threshold = factory.adaptive_threshold;
        self.vibration_threshold = factory.vibration_threshold;
        self.dead_zone = factory.dead_zone;
        self.attack_rate = factory.attack_rate;
        self.release_rate = factory.release_rate;
        self.map_in_max = factory.map_in_max;
        self.gamma_correction = factory.gamma_correction;
        self.vocal_low = factory.vocal_low;
        self.vocal_high = factory.vocal_high;
        self.bass_high = factory.bass_high;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    controller_index: u32,
    #[serde(default = "default_mode_name")]
    selected_mode: String,
    #[serde(default = "default_true")]
    auto_profile: bool,
    #[serde(default = "default_rhythm_punch")]
    rhythm_punch: f32,
    #[serde(default = "default_texture_amount")]
    texture_amount: f32,
    #[serde(default = "default_true")]
    dual_motor_mode: bool,
    #[serde(default)]
    vocal_only_mode: bool,
    #[serde(default = "default_true")]
    adaptive_threshold: bool,
    #[serde(default = "default_intensity")]
    intensity: f32,
    #[serde(default = "default_threshold")]
    vibration_threshold: f32,
    #[serde(default = "default_dead_zone")]
    dead_zone: f32,
    #[serde(default = "default_attack")]
    attack_rate: f32,
    #[serde(default = "default_release")]
    release_rate: f32,
    #[serde(default = "default_map_max")]
    map_in_max: f32,
    #[serde(default = "default_gamma")]
    gamma_correction: f32,
    #[serde(default = "default_vocal_low")]
    vocal_low: i32,
    #[serde(default = "default_vocal_high")]
    vocal_high: i32,
    #[serde(default = "default_bass_high")]
    bass_high: i32,
    #[serde(default = "default_true")]
    visualizer_enabled: bool,
    #[serde(default)]
    mode_profiles: HashMap<String, serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hud_x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hud_y: Option<i32>,
}

fn default_schema_version() -> u32 { 2 }
fn default_true() -> bool { true }
fn default_mode_name() -> String { "智能自动".to_string() }
fn default_rhythm_punch() -> f32 { 0.72 }
fn default_texture_amount() -> f32 { 0.56 }
fn default_intensity() -> f32 { 0.76 }
fn default_threshold() -> f32 { 165.0 }
fn default_dead_zone() -> f32 { 0.012 }
fn default_attack() -> f32 { 0.72 }
fn default_release() -> f32 { 0.44 }
fn default_map_max() -> f32 { 4200.0 }
fn default_gamma() -> f32 { 1.28 }
fn default_vocal_low() -> i32 { 180 }
fn default_vocal_high() -> i32 { 5400 }
fn default_bass_high() -> i32 { 210 }

// ---------------------------------------------------------------------------
// 运行时统计与共享状态
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RuntimeStats {
    pub total_rms: f32,
    pub vocal_rms: f32,
    pub bass_rms: f32,
    pub left_output: f32,
    pub right_output: f32,
    pub peak_left: f32,
    pub peak_right: f32,
    pub peak_rms: f32,
    pub noise_floor: f32,
    pub effective_threshold: f32,
    pub device_name: String,
    pub controller_connected: bool,
    pub detected_mode: String,
    pub calibrating_left: f32,
    pub beat_pulse: f32,
    pub spectrum: [f32; 24],
    pub spectrum_l: [f32; 24],
    pub spectrum_r: [f32; 24],
    pub manual_override: bool,
}

impl Default for RuntimeStats {
    fn default() -> Self {
        Self {
            total_rms: 0.0,
            vocal_rms: 0.0,
            bass_rms: 0.0,
            left_output: 0.0,
            right_output: 0.0,
            peak_left: 0.0,
            peak_right: 0.0,
            peak_rms: 0.0,
            noise_floor: 0.0,
            effective_threshold: 165.0,
            device_name: "正在连接音频设备...".to_string(),
            controller_connected: false,
            detected_mode: "识别中".to_string(),
            calibrating_left: 0.0,
            beat_pulse: 0.0,
            spectrum: [0.0; 24],
            spectrum_l: [0.0; 24],
            spectrum_r: [0.0; 24],
            manual_override: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SharedData {
    pub enabled: bool,
    pub visualizer_enabled: bool,
    pub controller_index: u32,
    pub selected_mode: String,
    pub active: ModeProfile,
    pub mode_profiles: HashMap<String, ModeProfile>,
    pub hud_pos: Option<(i32, i32)>,

    // 运行时协调字段
    pub hud_mode: bool,
    pub auto_calibrating: bool,
    pub reconnect_requested: bool,
    pub audio_left: f32,
    pub audio_right: f32,
    pub override_until: Option<Instant>,
    pub override_left: f32,
    pub override_right: f32,
    pub hotkey_notice_at: Option<Instant>,
    pub hotkey_notice_enabled: bool,
    pub hotkey_seq: u64,
    pub testing_vibration: bool,
    pub launch_burst_start: Instant,
    pub launch_burst_duration: f32,
    pub settings_dirty: bool,
    pub calibration_done_seq: u64,

    pub stats: RuntimeStats,
}

impl SharedData {
    pub fn new() -> Self {
        let mut profiles = HashMap::new();
        for m in MODE_NAMES {
            profiles.insert(m.to_string(), ModeProfile::factory(m));
        }
        let active = ModeProfile::factory("智能自动");
        Self {
            enabled: true,
            visualizer_enabled: true,
            controller_index: 0,
            selected_mode: "智能自动".to_string(),
            active,
            mode_profiles: profiles,
            hud_pos: None,
            hud_mode: false,
            auto_calibrating: false,
            reconnect_requested: false,
            audio_left: 0.0,
            audio_right: 0.0,
            override_until: None,
            override_left: 0.0,
            override_right: 0.0,
            hotkey_notice_at: None,
            hotkey_notice_enabled: true,
            hotkey_seq: 0,
            testing_vibration: false,
            launch_burst_start: Instant::now(),
            launch_burst_duration: 0.55,
            settings_dirty: false,
            calibration_done_seq: 0,
            stats: RuntimeStats::default(),
        }
    }

    pub fn capture_active_profile(&mut self) {
        let mode = if MODE_NAMES.contains(&self.selected_mode.as_str()) {
            self.selected_mode.clone()
        } else {
            "智能自动".to_string()
        };
        let mut p = self.active.clone();
        p.sanitize(&mode);
        self.active = p.clone();
        self.mode_profiles.insert(mode, p);
    }

    pub fn select_mode(&mut self, mode: &str) -> bool {
        if !MODE_NAMES.contains(&mode) {
            return false;
        }
        self.capture_active_profile();
        let mut p = self
            .mode_profiles
            .get(mode)
            .cloned()
            .unwrap_or_else(|| ModeProfile::factory(mode));
        p.sanitize(mode);
        self.selected_mode = mode.to_string();
        self.active = p;
        self.settings_dirty = true;
        true
    }

    pub fn reset_current_mode(&mut self) -> String {
        let mode = if MODE_NAMES.contains(&self.selected_mode.as_str()) {
            self.selected_mode.clone()
        } else {
            "智能自动".to_string()
        };
        let factory = ModeProfile::factory(&mode);
        self.mode_profiles.insert(mode.clone(), factory.clone());
        self.active = factory;
        self.settings_dirty = true;
        mode
    }

    pub fn reset_current_advanced(&mut self) -> String {
        let mode = if MODE_NAMES.contains(&self.selected_mode.as_str()) {
            self.selected_mode.clone()
        } else {
            "智能自动".to_string()
        };
        let factory = ModeProfile::factory(&mode);
        self.active.reset_advanced_from(&factory);
        self.capture_active_profile();
        self.settings_dirty = true;
        mode
    }
}

pub struct WakeSignal {
    flag: Mutex<bool>,
    cvar: Condvar,
}

impl WakeSignal {
    pub fn new() -> Self {
        Self {
            flag: Mutex::new(false),
            cvar: Condvar::new(),
        }
    }

    pub fn wake(&self) {
        if let Ok(mut guard) = self.flag.lock() {
            *guard = true;
            self.cvar.notify_all();
        }
    }

    pub fn wait_timeout(&self, dur: std::time::Duration) -> bool {
        if let Ok(mut guard) = self.flag.lock() {
            if *guard {
                *guard = false;
                return true;
            }
            let (mut g, _) = self.cvar.wait_timeout(guard, dur).unwrap_or_else(|e| e.into_inner());
            let was = *g;
            *g = false;
            was
        } else {
            std::thread::sleep(dur);
            false
        }
    }
}

pub struct AppContext {
    pub shared: Mutex<SharedData>,
    pub stop: AtomicBool,
    pub vis_wake: WakeSignal,
    pub logs: Mutex<VecDeque<String>>,
    pub log_seq: Mutex<u64>,
    pub config_path: PathBuf,
    pub log_path: PathBuf,
    log_flushed_count: Mutex<usize>,
}

impl AppContext {
    pub fn new(config_path: PathBuf) -> Arc<Self> {
        let log_path = if let Ok(exe) = std::env::current_exe() {
            exe.with_extension("log")
        } else {
            Path::new("XboxAudioRumbleStudio.log").to_path_buf()
        };
        let _ = std::fs::write(&log_path, "");
        Arc::new(Self {
            shared: Mutex::new(SharedData::new()),
            stop: AtomicBool::new(false),
            vis_wake: WakeSignal::new(),
            logs: Mutex::new(VecDeque::with_capacity(LOG_LINE_LIMIT + 4)),
            log_seq: Mutex::new(0),
            config_path,
            log_path,
            log_flushed_count: Mutex::new(0),
        })
    }

    pub fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.vis_wake.wake();
    }

    pub fn push_log(&self, msg: impl AsRef<str>) {
        let now = local_hms();
        let line = format!("[{now}] {}", msg.as_ref());
        if let Ok(mut q) = self.logs.lock() {
            q.push_back(line);
            while q.len() > LOG_LINE_LIMIT {
                q.pop_front();
            }
        }
        if let Ok(mut seq) = self.log_seq.lock() {
            *seq = seq.wrapping_add(1);
        }
    }

    pub fn flush_logs_to_disk(&self) {
        let (seq, lines) = self.get_logs();
        let mut last = self.log_flushed_count.lock().unwrap();
        if *last == seq as usize {
            return;
        }
        *last = seq as usize;
        drop(last);
        if let Ok(mut f) = std::fs::File::create(&self.log_path) {
            for line in lines {
                let _ = writeln!(f, "{line}");
            }
        }
    }

    pub fn get_logs(&self) -> (u64, Vec<String>) {
        let seq = self.log_seq.lock().map(|g| *g).unwrap_or(0);
        let lines = self
            .logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
        (seq, lines)
    }

    pub fn load_settings(&self) {
        let path = &self.config_path;
        if !path.exists() {
            return;
        }
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.push_log(format!("读取配置文件失败，已使用默认设置: {e}"));
                return;
            }
        };
        let raw_val: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                self.push_log(format!("解析配置文件失败，已使用默认设置: {e}"));
                return;
            }
        };
        let parsed: SettingsFile = match serde_json::from_value(raw_val.clone()) {
            Ok(s) => s,
            Err(e) => {
                self.push_log(format!("配置文件格式兼容降级: {e}"));
                return;
            }
        };

        let mut d = self.shared.lock().unwrap();
        d.enabled = parsed.enabled;
        d.visualizer_enabled = parsed.visualizer_enabled;
        d.controller_index = parsed.controller_index.min(3);

        let sel_mode = if MODE_NAMES.contains(&parsed.selected_mode.as_str()) {
            parsed.selected_mode.clone()
        } else if parsed.auto_profile {
            "智能自动".to_string()
        } else {
            "智能自动".to_string()
        };

        for m in MODE_NAMES {
            let mut p = ModeProfile::factory(m);
            if let Some(m_val) = parsed.mode_profiles.get(m) {
                apply_profile_json(&mut p, m_val);
            } else if m == sel_mode {
                // 兼容 schema v1 顶层参数
                apply_profile_json(&mut p, &raw_val);
            }
            p.sanitize(m);
            d.mode_profiles.insert(m.to_string(), p);
        }

        if let (Some(hx), Some(hy)) = (parsed.hud_x, parsed.hud_y) {
            d.hud_pos = Some((hx, hy));
        }

        let active = d
            .mode_profiles
            .get(&sel_mode)
            .cloned()
            .unwrap_or_else(|| ModeProfile::factory(&sel_mode));
        d.selected_mode = sel_mode;
        d.active = active;
        d.stats.effective_threshold = d.active.vibration_threshold;
    }

    pub fn save_settings(&self) {
        let payload = {
            let mut d = self.shared.lock().unwrap();
            d.capture_active_profile();
            d.settings_dirty = false;
            let mut mp = HashMap::new();
            for m in MODE_NAMES {
                let p = d
                    .mode_profiles
                    .get(m)
                    .cloned()
                    .unwrap_or_else(|| ModeProfile::factory(m));
                if let Ok(val) = serde_json::to_value(p) {
                    mp.insert(m.to_string(), val);
                }
            }
            SettingsFile {
                schema_version: 2,
                enabled: d.enabled,
                controller_index: d.controller_index,
                selected_mode: d.selected_mode.clone(),
                auto_profile: d.active.auto_profile,
                rhythm_punch: d.active.rhythm_punch,
                texture_amount: d.active.texture_amount,
                dual_motor_mode: d.active.dual_motor_mode,
                vocal_only_mode: d.active.vocal_only_mode,
                adaptive_threshold: d.active.adaptive_threshold,
                intensity: d.active.intensity,
                vibration_threshold: d.active.vibration_threshold,
                dead_zone: d.active.dead_zone,
                attack_rate: d.active.attack_rate,
                release_rate: d.active.release_rate,
                map_in_max: d.active.map_in_max,
                gamma_correction: d.active.gamma_correction,
                vocal_low: d.active.vocal_low,
                vocal_high: d.active.vocal_high,
                bass_high: d.active.bass_high,
                visualizer_enabled: d.visualizer_enabled,
                mode_profiles: mp,
                hud_x: d.hud_pos.map(|(x, _)| x),
                hud_y: d.hud_pos.map(|(_, y)| y),
            }
        };
        if let Ok(json) = serde_json::to_string_pretty(&payload) {
            if let Err(e) = std::fs::write(&self.config_path, json) {
                self.push_log(format!("保存配置失败: {e}"));
            }
        }
    }
}

fn apply_profile_json(p: &mut ModeProfile, v: &serde_json::Value) {
    let Some(obj) = v.as_object() else { return; };
    if let Some(b) = obj.get("dual_motor_mode").and_then(|x| x.as_bool()) { p.dual_motor_mode = b; }
    if let Some(b) = obj.get("vocal_only_mode").and_then(|x| x.as_bool()) { p.vocal_only_mode = b; }
    if let Some(b) = obj.get("adaptive_threshold").and_then(|x| x.as_bool()) { p.adaptive_threshold = b; }
    if let Some(f) = obj.get("intensity").and_then(|x| x.as_f64()) { p.intensity = f as f32; }
    if let Some(f) = obj.get("rhythm_punch").and_then(|x| x.as_f64()) { p.rhythm_punch = f as f32; }
    if let Some(f) = obj.get("texture_amount").and_then(|x| x.as_f64()) { p.texture_amount = f as f32; }
    if let Some(f) = obj.get("vibration_threshold").and_then(|x| x.as_f64()) { p.vibration_threshold = f as f32; }
    if let Some(f) = obj.get("dead_zone").and_then(|x| x.as_f64()) { p.dead_zone = f as f32; }
    if let Some(f) = obj.get("attack_rate").and_then(|x| x.as_f64()) { p.attack_rate = f as f32; }
    if let Some(f) = obj.get("release_rate").and_then(|x| x.as_f64()) { p.release_rate = f as f32; }
    if let Some(f) = obj.get("map_in_max").and_then(|x| x.as_f64()) { p.map_in_max = f as f32; }
    if let Some(f) = obj.get("gamma_correction").and_then(|x| x.as_f64()) { p.gamma_correction = f as f32; }
    if let Some(i) = obj.get("vocal_low").and_then(|x| x.as_f64()) { p.vocal_low = i.round() as i32; }
    if let Some(i) = obj.get("vocal_high").and_then(|x| x.as_f64()) { p.vocal_high = i.round() as i32; }
    if let Some(i) = obj.get("bass_high").and_then(|x| x.as_f64()) { p.bass_high = i.round() as i32; }
}

pub fn default_config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        return exe.with_extension("settings.json");
    }
    Path::new("XboxAudioRumbleStudio.settings.json").to_path_buf()
}

fn local_hms() -> String {
    unsafe {
        let st = windows::Win32::System::SystemInformation::GetLocalTime();
        format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
    }
}
