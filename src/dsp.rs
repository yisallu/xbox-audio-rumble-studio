use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;
use std::time::Instant;

use crate::state::{clamp01, clamp_f32, clamp_f64, AppContext, ModeProfile};

pub fn smooth_signal(current: f32, target: f32, attack: f32, release: f32) -> f32 {
    let rate = if target > current { attack } else { release };
    current + (target - current) * clamp01(rate)
}

pub fn map_value_gamma(value: f32, threshold: f32, in_max: f32, gamma: f32) -> f32 {
    if value <= threshold {
        return 0.0;
    }
    let span = (in_max - threshold).max(1.0);
    let normalized = clamp01((value - threshold) / span);
    normalized.powf(gamma.max(0.1))
}

pub fn apply_motor_deadzone(value: f32, dead_zone: f32) -> f32 {
    if value <= dead_zone {
        0.0
    } else {
        clamp01(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroScene {
    Music,
    Vocal,
    Asmr,
    Cinema,
}

impl MacroScene {
    pub fn as_mode_str(self) -> &'static str {
        match self {
            MacroScene::Music => "音乐",
            MacroScene::Vocal => "人声",
            MacroScene::Asmr => "ASMR",
            MacroScene::Cinema => "影院",
        }
    }

    pub fn to_preset_name(self) -> &'static str {
        match self {
            MacroScene::Music => "低频沉浸",
            MacroScene::Vocal => "人声清晰",
            MacroScene::Asmr => "轻柔细腻",
            MacroScene::Cinema => "全频强劲",
        }
    }

    pub fn from_mode_str(s: &str) -> Option<Self> {
        match s {
            "音乐" => Some(MacroScene::Music),
            "人声" => Some(MacroScene::Vocal),
            "ASMR" => Some(MacroScene::Asmr),
            "影院" => Some(MacroScene::Cinema),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MacroScores {
    pub music: f64,
    pub vocal: f64,
    pub asmr: f64,
    pub cinema: f64,
}

impl MacroScores {
    pub fn get(&self, scene: MacroScene) -> f64 {
        match scene {
            MacroScene::Music => self.music,
            MacroScene::Vocal => self.vocal,
            MacroScene::Asmr => self.asmr,
            MacroScene::Cinema => self.cinema,
        }
    }

    pub fn best(&self) -> (MacroScene, f64) {
        let candidates = [
            (MacroScene::Music, self.music),
            (MacroScene::Vocal, self.vocal),
            (MacroScene::Asmr, self.asmr),
            (MacroScene::Cinema, self.cinema),
        ];
        let mut best = candidates[0];
        for c in candidates.iter().skip(1) {
            if c.1 > best.1 {
                best = *c;
            }
        }
        best
    }
}

pub fn compute_macro_scene_scores(
    raw_rms_long: f64,
    r_sub_avg: f64,
    r_bass_avg: f64,
    r_voice_avg: f64,
    r_tingle_avg: f64,
    beat_long: f64,
    blast_long: f64,
    sustain_long: f64,
    valley_ratio: f64,
    pause_frac: f64,
) -> MacroScores {
    let quiet_bonus = clamp_f64((235.0 - raw_rms_long) / 95.0, 0.0, 1.0);
    let music_cont = (clamp_f64((sustain_long - 0.62) * 1.8, 0.0, 0.42)
        + clamp_f64((valley_ratio - 0.28) * 1.35, 0.0, 0.55))
        * clamp_f64(1.0 - pause_frac * 3.8, 0.0, 1.0);

    let vocal = r_voice_avg * 1.62
        + clamp_f64(pause_frac * 1.4, 0.0, 0.36)
        + clamp_f64((0.24 - valley_ratio) * 1.1, 0.0, 0.26)
        - r_sub_avg * 1.80
        - beat_long * 1.25
        - music_cont * 0.65
        - (r_tingle_avg - 0.30).max(0.0) * 1.90
        - quiet_bonus * 1.25;

    let music = r_sub_avg * 1.72
        + r_bass_avg * 0.76
        + beat_long * 1.48
        + music_cont
        - r_tingle_avg * 0.35
        - blast_long * 0.55
        - quiet_bonus * 0.85;

    let asmr = quiet_bonus * 1.95 + r_tingle_avg * 2.10 - r_sub_avg * 1.65 - beat_long * 0.95;

    let cinema = if r_sub_avg < 0.24 || r_voice_avg > 0.70 || blast_long < 0.36 || quiet_bonus > 0.25 {
        -1.0
    } else {
        blast_long * 2.50 + r_sub_avg * 0.85 + r_tingle_avg * 0.65
    };

    MacroScores {
        music,
        vocal,
        asmr,
        cinema,
    }
}

fn searchsorted_left(arr: &[f64], target: f64) -> usize {
    arr.partition_point(|&x| x < target)
}

fn searchsorted_right(arr: &[f64], target: f64) -> usize {
    arr.partition_point(|&x| x <= target)
}

fn make_hanning(n: usize) -> Vec<f32> {
    if n <= 1 {
        return vec![1.0; n];
    }
    let denom = (n - 1) as f64;
    (0..n)
        .map(|i| {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * (i as f64) / denom).cos();
            (w * 1.633) as f32
        })
        .collect()
}

fn make_rfft_freqs(n: usize, rate: u32) -> Vec<f64> {
    let bins = n / 2 + 1;
    let scale = (rate as f64) / (n as f64);
    (0..bins).map(|i| (i as f64) * scale).collect()
}

fn make_rfft_weights(n: usize) -> Vec<f64> {
    let bins = n / 2 + 1;
    let mut w = vec![2.0; bins];
    if bins > 0 {
        w[0] = 1.0;
    }
    if n % 2 == 0 && bins > 1 {
        w[bins - 1] = 1.0;
    }
    w
}

#[derive(Default)]
struct OnsetTracker {
    fast: f32,
    bg: f32,
}

impl OnsetTracker {
    fn update(&mut self, val: f32, adapt_up: f32, adapt_dn: f32, margin: f32) -> f32 {
        let fe = if val > self.fast {
            val
        } else {
            self.fast * 0.52 + val * 0.48
        };
        self.fast = fe;
        let bg = self.bg;
        let onset = (fe - bg * margin).max(0.0);
        self.bg = bg + (val - bg) * if val > bg { adapt_up } else { adapt_dn };
        onset
    }

    fn decay_silence(&mut self) {
        self.bg *= 0.75;
        self.fast *= 0.65;
    }
}

fn sharpen_stereo(el: f32, er: f32, exp_k: f32) -> (f32, f32) {
    let hi = el.max(er).max(1e-6);
    if hi <= 1e-5 {
        return (0.0, 0.0);
    }
    (el * (el / hi).powf(exp_k), er * (er / hi).powf(exp_k))
}

const CLS_N: usize = 2048;

pub struct DspEngine {
    planner: FftPlanner<f32>,
    fft_cache_key: (usize, u32),
    fft_plan: Option<Arc<dyn Fft<f32>>>,
    fft_freqs: Vec<f64>,
    fft_weights: Vec<f64>,
    fft_hann: Vec<f32>,
    fft_buf_l: Vec<Complex<f32>>,
    fft_buf_r: Vec<Complex<f32>>,
    csum_l: Vec<f64>,
    csum_r: Vec<f64>,
    spec_slices: Vec<(usize, usize)>,
    spec_ref: f64,

    band_idx_cache_key: (usize, u32, i32, i32, i32),
    band_idx_slices: (usize, usize, usize, usize, usize, usize, usize, usize),

    cls_plan: Arc<dyn Fft<f32>>,
    cls_ring_l: Vec<f32>,
    cls_ring_r: Vec<f32>,
    cls_buf_l: Vec<Complex<f32>>,
    cls_buf_r: Vec<Complex<f32>>,
    cls_hann: Vec<f32>,
    cls_weights: Vec<f64>,
    cls_rate_cached: u32,
    cls_bins: (usize, usize, usize, usize, usize),
    cls_accum: usize,

    // 实时包络与状态
    left_vib: f32,
    right_vib: f32,
    noise_floor: f32,
    calibration_until: Option<Instant>,
    energy_avg: f32,
    transient_avg: f32,
    kick_avg: f32,
    crisp_avg: f32,
    session_peak: f32,

    // 会话级分类器状态
    detected_mode: String,
    live_auto_scene: MacroScene,
    session_locked: bool,
    r_sub_avg: f64,
    r_bass_avg: f64,
    r_voice_avg: f64,
    r_tingle_avg: f64,
    raw_rms_long: f64,
    floor_rms_long: f64,
    sub85_bg: f64,
    beat_long: f64,
    beat_cd_frames: i32,
    sub_beats_seen: i32,
    blast_long: f64,
    sustain_long: f64,
    pause_frac: f64,
    prev_cls_rms: f64,
    active_cls_frames: i32,
    silent_sec: f64,
    fast_adapt_frames: i32,
    cooldown_frames: i32,
    switch_cand: Option<MacroScene>,
    switch_streak: i32,

    // 8 路通道瞬态跟踪器
    on_kick_l: OnsetTracker,
    on_kick_r: OnsetTracker,
    on_bass_l: OnsetTracker,
    on_bass_r: OnsetTracker,
    on_vocal_l: OnsetTracker,
    on_vocal_r: OnsetTracker,
    on_crisp_l: OnsetTracker,
    on_crisp_r: OnsetTracker,

    // 24 段可视化频谱状态
    vis_spec_l: [f32; 24],
    vis_spec_r: [f32; 24],
    vis_bg_l: [f64; 24],
    vis_bg_r: [f64; 24],
}

impl DspEngine {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let cls_plan = planner.plan_fft_forward(CLS_N);
        Self {
            planner,
            fft_cache_key: (0, 0),
            fft_plan: None,
            fft_freqs: Vec::new(),
            fft_weights: Vec::new(),
            fft_hann: Vec::new(),
            fft_buf_l: Vec::new(),
            fft_buf_r: Vec::new(),
            csum_l: Vec::new(),
            csum_r: Vec::new(),
            spec_slices: Vec::new(),
            spec_ref: 160.0,
            band_idx_cache_key: (0, 0, 0, 0, 0),
            band_idx_slices: (0, 0, 0, 0, 0, 0, 0, 0),
            cls_plan,
            cls_ring_l: vec![0.0; CLS_N],
            cls_ring_r: vec![0.0; CLS_N],
            cls_buf_l: vec![Complex::new(0.0, 0.0); CLS_N],
            cls_buf_r: vec![Complex::new(0.0, 0.0); CLS_N],
            cls_hann: make_hanning(CLS_N),
            cls_weights: make_rfft_weights(CLS_N),
            cls_rate_cached: 0,
            cls_bins: (1, 4, 8, 145, 405),
            cls_accum: 0,
            left_vib: 0.0,
            right_vib: 0.0,
            noise_floor: 0.0,
            calibration_until: None,
            energy_avg: 0.0,
            transient_avg: 0.0,
            kick_avg: 0.0,
            crisp_avg: 0.0,
            session_peak: 950.0,
            detected_mode: "安静".to_string(),
            live_auto_scene: MacroScene::Vocal,
            session_locked: false,
            r_sub_avg: 0.0,
            r_bass_avg: 0.0,
            r_voice_avg: 0.0,
            r_tingle_avg: 0.0,
            raw_rms_long: 350.0,
            floor_rms_long: 60.0,
            sub85_bg: 0.0,
            beat_long: 0.0,
            beat_cd_frames: 0,
            sub_beats_seen: 0,
            blast_long: 0.0,
            sustain_long: 0.55,
            pause_frac: 0.15,
            prev_cls_rms: 0.0,
            active_cls_frames: 0,
            silent_sec: 25.0,
            fast_adapt_frames: 0,
            cooldown_frames: 0,
            switch_cand: None,
            switch_streak: 0,
            on_kick_l: OnsetTracker::default(),
            on_kick_r: OnsetTracker::default(),
            on_bass_l: OnsetTracker::default(),
            on_bass_r: OnsetTracker::default(),
            on_vocal_l: OnsetTracker::default(),
            on_vocal_r: OnsetTracker::default(),
            on_crisp_l: OnsetTracker::default(),
            on_crisp_r: OnsetTracker::default(),
            vis_spec_l: [0.0; 24],
            vis_spec_r: [0.0; 24],
            vis_bg_l: [0.0; 24],
            vis_bg_r: [0.0; 24],
        }
    }

    /// 静音无音频帧推送（40ms 超时）：立即急刹归零马达输出并处理底噪校准倒计时。
    pub fn on_silence_timeout(&mut self, ctx: &AppContext) {
        let now = Instant::now();
        let auto_calibrating = {
            let d = ctx.shared.lock().unwrap();
            d.auto_calibrating
        };

        if auto_calibrating {
            let until = *self
                .calibration_until
                .get_or_insert_with(|| {
                    self.noise_floor = 0.0;
                    ctx.push_log("环境校准开始: 正在采样 3 秒环境底噪...");
                    now + std::time::Duration::from_secs(3)
                });
            if now >= until {
                let calibrated = clamp_f32((self.noise_floor * 1.8).max(120.0), 40.0, 8000.0);
                {
                    let mut d = ctx.shared.lock().unwrap();
                    d.active.vibration_threshold = calibrated;
                    d.capture_active_profile();
                    d.auto_calibrating = false;
                    d.stats.calibrating_left = 0.0;
                    d.stats.effective_threshold = calibrated;
                    d.settings_dirty = true;
                    d.calibration_done_seq = d.calibration_done_seq.wrapping_add(1);
                }
                self.calibration_until = None;
                ctx.push_log(format!("环境校准完成: 触发门限已设为 {:.0}", calibrated));
            } else {
                let left_sec = until.saturating_duration_since(now).as_secs_f32();
                let mut d = ctx.shared.lock().unwrap();
                d.stats.calibrating_left = left_sec;
            }
        } else {
            self.calibration_until = None;
        }

        self.left_vib = smooth_signal(self.left_vib, 0.0, 0.60, 0.58);
        self.right_vib = smooth_signal(self.right_vib, 0.0, 0.60, 0.62);
        if self.left_vib < 0.012 {
            self.left_vib = 0.0;
        }
        if self.right_vib < 0.012 {
            self.right_vib = 0.0;
        }

        self.silent_sec += 0.04;
        self.on_kick_l.decay_silence();
        self.on_kick_r.decay_silence();
        self.on_bass_l.decay_silence();
        self.on_bass_r.decay_silence();
        self.on_vocal_l.decay_silence();
        self.on_vocal_r.decay_silence();
        self.on_crisp_l.decay_silence();
        self.on_crisp_r.decay_silence();
        self.noise_floor *= 0.90;
        if self.noise_floor < 1.0 {
            self.noise_floor = 0.0;
        }

        let mut d = ctx.shared.lock().unwrap();
        if d.enabled {
            d.audio_left = self.left_vib;
            d.audio_right = self.right_vib;
        } else {
            d.audio_left = 0.0;
            d.audio_right = 0.0;
        }
        d.stats.total_rms *= 0.72;
        d.stats.vocal_rms *= 0.72;
        d.stats.bass_rms *= 0.72;
        d.stats.peak_rms *= 0.95;
        d.stats.beat_pulse *= 0.65;
        for i in 0..24 {
            d.stats.spectrum[i] *= 0.60;
            d.stats.spectrum_l[i] *= 0.60;
            d.stats.spectrum_r[i] *= 0.60;
        }
        if d.stats.total_rms < 5.0 {
            d.stats.total_rms = 0.0;
            if self.silent_sec >= 20.0 {
                self.detected_mode = "安静".to_string();
                self.session_locked = false;
                self.active_cls_frames = 0;
            }
            d.stats.detected_mode = self.detected_mode.clone();
        }
    }

    pub fn process_chunk(&mut self, samples_l: &[f32], samples_r: &[f32], rate: u32, ctx: &AppContext) {
        let n = samples_l.len().min(samples_r.len());
        if n == 0 {
            return;
        }

        let (enabled, vis_enabled, hud_mode, auto_calibrating, selected_mode, active_snap) = {
            let d = ctx.shared.lock().unwrap();
            (
                d.enabled,
                d.visualizer_enabled,
                d.hud_mode,
                d.auto_calibrating,
                d.selected_mode.clone(),
                d.active.clone(),
            )
        };

        let now = Instant::now();
        if auto_calibrating && self.calibration_until.is_none() {
            self.calibration_until = Some(now + std::time::Duration::from_secs(3));
            self.noise_floor = 0.0;
            ctx.push_log("环境校准开始: 正在采样 3 秒环境底噪...");
        }

        // 1. FFT 计划与 24 段频谱索引缓存
        if self.fft_cache_key != (n, rate) {
            self.fft_cache_key = (n, rate);
            self.fft_plan = Some(self.planner.plan_fft_forward(n));
            self.fft_freqs = make_rfft_freqs(n, rate);
            self.fft_weights = make_rfft_weights(n);
            self.fft_hann = make_hanning(n);
            self.fft_buf_l = vec![Complex::new(0.0, 0.0); n];
            self.fft_buf_r = vec![Complex::new(0.0, 0.0); n];
            let bins = n / 2 + 1;
            self.csum_l = vec![0.0; bins + 1];
            self.csum_r = vec![0.0; bins + 1];

            let hi_f = (rate as f64 * 0.44).min(14000.0).max(400.0);
            let lo_f = 80.0_f64;
            let ratio = (hi_f / lo_f).powf(1.0 / 24.0);
            let mut edges = [0.0_f64; 25];
            for i in 0..25 {
                edges[i] = lo_f * ratio.powi(i as i32);
            }
            self.spec_slices.clear();
            for bi in 0..24 {
                let a = searchsorted_left(&self.fft_freqs, edges[bi]).min(bins.saturating_sub(1));
                let b = searchsorted_left(&self.fft_freqs, edges[bi + 1])
                    .max(a + 1)
                    .min(bins);
                self.spec_slices.push((a, b));
            }
            self.spec_ref = 160.0;
        }

        // 2. 双通道 Hann 窗 FFT + 前缀和功率谱
        for i in 0..n {
            let w = self.fft_hann[i];
            self.fft_buf_l[i] = Complex::new(samples_l[i] * w, 0.0);
            self.fft_buf_r[i] = Complex::new(samples_r[i] * w, 0.0);
        }
        if let Some(plan) = &self.fft_plan {
            plan.process(&mut self.fft_buf_l);
            plan.process(&mut self.fft_buf_r);
        }

        let bins = n / 2 + 1;
        let mut acc_l = 0.0_f64;
        let mut acc_r = 0.0_f64;
        self.csum_l[0] = 0.0;
        self.csum_r[0] = 0.0;
        for i in 0..bins {
            let cl = self.fft_buf_l[i];
            let cr = self.fft_buf_r[i];
            let w = self.fft_weights[i];
            acc_l += ((cl.re as f64) * (cl.re as f64) + (cl.im as f64) * (cl.im as f64)) * w;
            acc_r += ((cr.re as f64) * (cr.re as f64) + (cr.im as f64) * (cr.im as f64)) * w;
            self.csum_l[i + 1] = acc_l;
            self.csum_r[i + 1] = acc_r;
        }
        let inv_n2 = 1.0 / ((n as f64) * (n as f64));

        // 3. 24 段实时可视化方向频谱
        let (spectrum, spectrum_l, spectrum_r) = if (vis_enabled && enabled) || hud_mode {
            let mut bvals_l = [0.0_f64; 24];
            let mut bvals_r = [0.0_f64; 24];
            let mut cur_peak = 0.0_f64;
            let mut sum_l = 0.0_f64;
            let mut sum_r = 0.0_f64;
            for bi in 0..24 {
                let (a, b) = self.spec_slices[bi];
                let lv = ((self.csum_l[b] - self.csum_l[a]).max(0.0) * inv_n2 + 1e-12).sqrt();
                let rv = ((self.csum_r[b] - self.csum_r[a]).max(0.0) * inv_n2 + 1e-12).sqrt();
                bvals_l[bi] = lv;
                bvals_r[bi] = rv;
                cur_peak = cur_peak.max(lv).max(rv);
                sum_l += lv;
                sum_r += rv;
            }
            self.spec_ref = (self.spec_ref * 0.988).max(cur_peak * 0.92).max(75.0);
            let mean_l = sum_l / 24.0;
            let mean_r = sum_r / 24.0;
            for bi in 0..24 {
                let lv = bvals_l[bi];
                let rv = bvals_r[bi];
                self.vis_bg_l[bi] += (lv - self.vis_bg_l[bi]) * if lv > self.vis_bg_l[bi] { 0.14 } else { 0.25 };
                self.vis_bg_r[bi] += (rv - self.vis_bg_r[bi]) * if rv > self.vis_bg_r[bi] { 0.14 } else { 0.25 };
                let net_l = (lv - (self.vis_bg_l[bi] * 0.62).max(mean_l * 0.52)).max(0.0);
                let net_r = (rv - (self.vis_bg_r[bi] * 0.62).max(mean_r * 0.52)).max(0.0);
                let sv_l = clamp_f64((net_l / (self.spec_ref * 0.68)) - 0.04, 0.0, 1.0).powf(1.32) as f32;
                let sv_r = clamp_f64((net_r / (self.spec_ref * 0.68)) - 0.04, 0.0, 1.0).powf(1.32) as f32;
                self.vis_spec_l[bi] += (sv_l - self.vis_spec_l[bi]) * if sv_l > self.vis_spec_l[bi] { 0.76 } else { 0.48 };
                self.vis_spec_r[bi] += (sv_r - self.vis_spec_r[bi]) * if sv_r > self.vis_spec_r[bi] { 0.76 } else { 0.48 };
            }
            let mut spec = [0.0_f32; 24];
            for i in 0..24 {
                spec[i] = self.vis_spec_l[i].max(self.vis_spec_r[i]);
            }
            (spec, self.vis_spec_l, self.vis_spec_r)
        } else {
            ([0.0; 24], [0.0; 24], [0.0; 24])
        };

        // 4. 4 个独立声学感知频段
        let b_key = (n, rate, active_snap.bass_high, active_snap.vocal_low, active_snap.vocal_high);
        if self.band_idx_cache_key != b_key {
            self.band_idx_cache_key = b_key;
            let k_lo = searchsorted_left(&self.fft_freqs, 20.0).min(bins);
            let k_hi = searchsorted_right(&self.fft_freqs, 155.0).min(bins);
            let b_hi = searchsorted_right(&self.fft_freqs, active_snap.bass_high as f64).min(bins);
            let v_lo = searchsorted_left(&self.fft_freqs, active_snap.vocal_low as f64).min(bins);
            let v_hi = searchsorted_right(&self.fft_freqs, active_snap.vocal_high as f64).min(bins);
            let c_lo = searchsorted_left(&self.fft_freqs, 2200.0).min(bins);
            let c_hi = searchsorted_right(&self.fft_freqs, 8500.0).min(bins);
            self.band_idx_slices = (k_lo, k_hi, k_lo, b_hi, v_lo, v_hi, c_lo, c_hi);
        }
        let (kl0, kh0, bl0, bh0, vl0, vh0, cl0, ch0) = self.band_idx_slices;

        let seg_rms = |cs: &[f64], a: usize, b: usize, scale: f32| -> f32 {
            if b > a {
                (((cs[b] - cs[a]).max(0.0) * inv_n2 + 1e-12).sqrt() as f32) * scale
            } else {
                0.0
            }
        };

        let rk_l = seg_rms(&self.csum_l, kl0, kh0, 1.18);
        let rk_r = seg_rms(&self.csum_r, kl0, kh0, 1.18);
        let rb_l = seg_rms(&self.csum_l, bl0, bh0, 1.12);
        let rb_r = seg_rms(&self.csum_r, bl0, bh0, 1.12);
        let rv_l = seg_rms(&self.csum_l, vl0, vh0, 1.0);
        let rv_r = seg_rms(&self.csum_r, vl0, vh0, 1.0);
        let rc_l = seg_rms(&self.csum_l, cl0, ch0, 1.0);
        let rc_r = seg_rms(&self.csum_r, cl0, ch0, 1.0);

        let raw_kick_rms = rk_l.max(rk_r);
        let raw_bass_rms = rb_l.max(rb_r);
        let raw_vocal_rms = rv_l.max(rv_r);
        let raw_crisp_rms = rc_l.max(rc_r);

        let mut sq_l = 0.0_f64;
        let mut sq_r = 0.0_f64;
        for i in 0..n {
            let sl = samples_l[i] as f64;
            let sr = samples_r[i] as f64;
            sq_l += sl * sl;
            sq_r += sr * sr;
        }
        let raw_rms_l = (sq_l / (n as f64) + 1e-10).sqrt() as f32;
        let raw_rms_r = (sq_r / (n as f64) + 1e-10).sqrt() as f32;
        let raw_total_rms = raw_rms_l.max(raw_rms_r);

        let silence_gate = 14.0_f32;
        let is_paused_silence = !auto_calibrating && raw_total_rms < silence_gate;
        if !is_paused_silence && ((vis_enabled && enabled) || hud_mode) {
            ctx.vis_wake.wake();
        }

        // 5. 长时会话峰值低音量自适应增益
        let vol_gain = if !auto_calibrating && !is_paused_silence {
            if raw_total_rms > self.session_peak {
                self.session_peak = self.session_peak * 0.30 + raw_total_rms * 0.70;
            } else if raw_total_rms > 130.0 {
                self.session_peak = (self.session_peak * 0.9996).max(340.0);
            }
            let base_gain = clamp_f32(1120.0 / self.session_peak.max(340.0), 1.0, 3.0);
            let quiet_taper = clamp01((raw_total_rms - 18.0) / 80.0);
            (1.0 + (base_gain - 1.0) * quiet_taper) * clamp01((raw_total_rms - 14.0) / 28.0)
        } else if is_paused_silence {
            0.0
        } else {
            1.0
        };

        let kick_rms = raw_kick_rms * vol_gain;
        let bass_rms = raw_bass_rms * vol_gain;
        let vocal_rms = raw_vocal_rms * vol_gain;
        let crisp_rms = raw_crisp_rms * vol_gain;
        let total_rms = raw_total_rms * vol_gain;

        // 6. 自适应背景基线抵消 + 立体声方位锐化
        let on_kick_l = self.on_kick_l.update(rk_l * vol_gain, 0.15, 0.26, 1.12);
        let on_kick_r = self.on_kick_r.update(rk_r * vol_gain, 0.15, 0.26, 1.12);
        let on_bass_l = self.on_bass_l.update(rb_l * vol_gain, 0.15, 0.26, 1.12);
        let on_bass_r = self.on_bass_r.update(rb_r * vol_gain, 0.15, 0.26, 1.12);
        let on_vocal_l = self.on_vocal_l.update(rv_l * vol_gain, 0.17, 0.26, 1.15);
        let on_vocal_r = self.on_vocal_r.update(rv_r * vol_gain, 0.17, 0.26, 1.15);
        let on_crisp_l = self.on_crisp_l.update(rc_l * vol_gain, 0.18, 0.28, 1.15);
        let on_crisp_r = self.on_crisp_r.update(rc_r * vol_gain, 0.18, 0.28, 1.15);

        let (on_kick_l, on_kick_r) = sharpen_stereo(on_kick_l, on_kick_r, 1.55);
        let (on_bass_l, _on_bass_r) = sharpen_stereo(on_bass_l, on_bass_r, 1.55);
        let (on_vocal_l, on_vocal_r) = sharpen_stereo(on_vocal_l, on_vocal_r, 1.85);
        let (on_crisp_l, on_crisp_r) = sharpen_stereo(on_crisp_l, on_crisp_r, 1.95);

        let prev_energy_avg = self.energy_avg;
        self.energy_avg = self.energy_avg * 0.93 + total_rms * 0.07;
        let transient = clamp01((total_rms - prev_energy_avg * 1.08) / (prev_energy_avg * 0.85).max(160.0));
        self.transient_avg = self.transient_avg * 0.65 + transient * 0.35;

        self.kick_avg = self.kick_avg * 0.90 + kick_rms * 0.10;
        let kick_flux = clamp01((kick_rms - self.kick_avg * 1.08) / (self.kick_avg * 0.82).max(160.0));
        self.crisp_avg = self.crisp_avg * 0.88 + crisp_rms * 0.12;
        let _crisp_flux = clamp01((crisp_rms - self.crisp_avg * 1.08) / (self.crisp_avg * 0.80).max(115.0));

        // 7. 环境校准或动态底噪跟踪
        let mut cal_left_sec = 0.0_f32;
        if auto_calibrating {
            self.noise_floor = (self.noise_floor * 0.97).max(raw_total_rms).max(raw_vocal_rms);
            if let Some(until) = self.calibration_until {
                if now >= until {
                    let calibrated = clamp_f32((self.noise_floor * 1.8).max(115.0), 40.0, 8000.0);
                    {
                        let mut d = ctx.shared.lock().unwrap();
                        d.active.vibration_threshold = calibrated;
                        d.capture_active_profile();
                        d.auto_calibrating = false;
                        d.stats.calibrating_left = 0.0;
                        d.settings_dirty = true;
                        d.calibration_done_seq = d.calibration_done_seq.wrapping_add(1);
                    }
                    self.calibration_until = None;
                    ctx.push_log(format!("环境校准完成: 触发门限已设为 {:.0}", calibrated));
                } else {
                    cal_left_sec = until.saturating_duration_since(now).as_secs_f32();
                }
            }
        } else {
            self.calibration_until = None;
            if raw_total_rms < 16.0 {
                let level = raw_total_rms.min(raw_vocal_rms);
                self.noise_floor += (level - self.noise_floor) * 0.05;
            } else {
                self.noise_floor *= 0.995;
            }
        }

        // 8. 会话级 2048 点高分辨率场景识别器
        if n >= CLS_N {
            self.cls_ring_l.copy_from_slice(&samples_l[n - CLS_N..n]);
            self.cls_ring_r.copy_from_slice(&samples_r[n - CLS_N..n]);
        } else {
            self.cls_ring_l.copy_within(n..CLS_N, 0);
            self.cls_ring_l[CLS_N - n..CLS_N].copy_from_slice(&samples_l[..n]);
            self.cls_ring_r.copy_within(n..CLS_N, 0);
            self.cls_ring_r[CLS_N - n..CLS_N].copy_from_slice(&samples_r[..n]);
        }
        self.cls_accum += n;

        if self.cls_rate_cached != rate {
            self.cls_rate_cached = rate;
            let cfreqs = make_rfft_freqs(CLS_N, rate);
            let cbins = CLS_N / 2 + 1;
            let i_22 = searchsorted_left(&cfreqs, 22.0).max(1).min(cbins - 1);
            let i_88 = searchsorted_right(&cfreqs, 88.0).max(i_22 + 1).min(cbins);
            let i_165 = searchsorted_right(&cfreqs, 165.0).max(i_88 + 1).min(cbins);
            let i_3400 = searchsorted_right(&cfreqs, 3400.0).max(i_165 + 1).min(cbins);
            let i_9500 = searchsorted_right(&cfreqs, (rate as f64 * 0.45).min(9500.0))
                .max(i_3400 + 1)
                .min(cbins);
            self.cls_bins = (i_22, i_88, i_165, i_3400, i_9500);
        }

        if self.cls_accum >= CLS_N {
            let frame_dt = (self.cls_accum as f64) / (rate.max(8000) as f64);
            self.cls_accum = 0;

            let mut csq_l = 0.0_f64;
            let mut csq_r = 0.0_f64;
            for i in 0..CLS_N {
                let sl = self.cls_ring_l[i] as f64;
                let sr = self.cls_ring_r[i] as f64;
                csq_l += sl * sl;
                csq_r += sr * sr;
            }
            let frame_raw_rms = (csq_l / (CLS_N as f64) + 1e-10)
                .sqrt()
                .max((csq_r / (CLS_N as f64) + 1e-10).sqrt());

            if frame_raw_rms < 14.0 {
                self.silent_sec += frame_dt;
                self.pause_frac = self.pause_frac * 0.94 + 0.06;
                self.floor_rms_long *= 0.80;
                self.sub85_bg *= 0.85;
                self.beat_long *= 0.945;
                self.blast_long *= 0.955;
                if self.cooldown_frames > 0 {
                    self.cooldown_frames -= 1;
                }
                self.prev_cls_rms = frame_raw_rms;
                if self.silent_sec >= 20.0 {
                    self.detected_mode = "安静".to_string();
                    self.session_locked = false;
                    self.active_cls_frames = 0;
                    self.sub_beats_seen = 0;
                    self.beat_long *= 0.5;
                    self.blast_long *= 0.5;
                    self.switch_streak = 0;
                }
            } else {
                if self.silent_sec >= 0.6 && self.session_locked {
                    self.fast_adapt_frames = 70;
                    self.sub_beats_seen = 0;
                    self.beat_long *= 0.25;
                    self.blast_long *= 0.25;
                    self.r_sub_avg *= 0.35;
                    self.r_bass_avg *= 0.35;
                    self.r_voice_avg *= 0.35;
                    self.r_tingle_avg *= 0.35;
                }
                self.silent_sec = 0.0;
                self.pause_frac *= 0.965;
                self.active_cls_frames += 1;
                if self.fast_adapt_frames > 0 {
                    self.fast_adapt_frames -= 1;
                }
                if self.cooldown_frames > 0 {
                    self.cooldown_frames -= 1;
                }

                for i in 0..CLS_N {
                    let w = self.cls_hann[i];
                    self.cls_buf_l[i] = Complex::new(self.cls_ring_l[i] * w, 0.0);
                    self.cls_buf_r[i] = Complex::new(self.cls_ring_r[i] * w, 0.0);
                }
                self.cls_plan.process(&mut self.cls_buf_l);
                self.cls_plan.process(&mut self.cls_buf_r);

                let inv_cn2 = 1.0 / ((CLS_N as f64) * (CLS_N as f64));
                let (b0, b1, b2, b3, b4) = self.cls_bins;
                let mut e_sub = 0.0_f64;
                let mut e_ubass = 0.0_f64;
                let mut e_voice = 0.0_f64;
                let mut e_tingle = 0.0_f64;

                for i in b0..b4 {
                    let cl = self.cls_buf_l[i];
                    let cr = self.cls_buf_r[i];
                    let pl = (cl.re as f64) * (cl.re as f64) + (cl.im as f64) * (cl.im as f64);
                    let pr = (cr.re as f64) * (cr.re as f64) + (cr.im as f64) * (cr.im as f64);
                    let p = pl.max(pr) * self.cls_weights[i] * inv_cn2;
                    if i < b1 {
                        e_sub += p;
                    } else if i < b2 {
                        e_ubass += p;
                    } else if i < b3 {
                        e_voice += p;
                    } else {
                        e_tingle += p;
                    }
                }
                let e_tot = e_sub + e_ubass + e_voice + e_tingle + 1e-9;

                let sub85_rms = e_sub.sqrt();
                let voice_mid_rms = (e_voice + 0.45 * e_ubass).sqrt();
                let tingle_rms = e_tingle.sqrt();

                let r_sub = (e_sub / e_tot).sqrt();
                let r_bass = ((e_sub + 0.55 * e_ubass) / e_tot).sqrt();
                let r_voice = ((e_voice + 0.45 * e_ubass) / e_tot).sqrt();
                let r_tingle = (e_tingle / e_tot).sqrt();

                let af = if self.active_cls_frames <= 4 {
                    0.55
                } else if !self.session_locked {
                    0.18
                } else if self.fast_adapt_frames > 0 {
                    0.16
                } else {
                    0.115
                };

                let ew_cls = clamp_f64(frame_raw_rms / self.raw_rms_long.max(90.0), 0.12, 1.35);
                let af_spec = clamp_f64(af * ew_cls, 0.008, 0.65);
                self.r_sub_avg = self.r_sub_avg * (1.0 - af_spec) + r_sub * af_spec;
                self.r_bass_avg = self.r_bass_avg * (1.0 - af_spec) + r_bass * af_spec;
                self.r_voice_avg = self.r_voice_avg * (1.0 - af_spec) + r_voice * af_spec;
                self.r_tingle_avg = self.r_tingle_avg * (1.0 - af_spec) + r_tingle * af_spec;
                self.raw_rms_long = self.raw_rms_long * (1.0 - af) + frame_raw_rms * af;

                if frame_raw_rms < self.floor_rms_long {
                    self.floor_rms_long = self.floor_rms_long * 0.72 + frame_raw_rms * 0.28;
                } else {
                    self.floor_rms_long = self.floor_rms_long * 0.94 + frame_raw_rms * 0.06;
                }
                let valley_ratio = clamp_f64(self.floor_rms_long / self.raw_rms_long.max(1.0), 0.0, 1.0);

                let cur_sust = clamp_f64(
                    frame_raw_rms.min(self.prev_cls_rms) / frame_raw_rms.max(self.prev_cls_rms).max(1.0),
                    0.0,
                    1.0,
                );
                self.sustain_long = self.sustain_long * 0.92 + cur_sust * 0.08;
                self.prev_cls_rms = frame_raw_rms;

                if self.beat_cd_frames > 0 {
                    self.beat_cd_frames -= 1;
                }
                let sub_delta = sub85_rms - (self.sub85_bg * 1.30 + 35.0);
                self.sub85_bg += (sub85_rms - self.sub85_bg) * if sub85_rms > self.sub85_bg { 0.20 } else { 0.32 };
                self.beat_long *= 0.948;
                if sub_delta > 0.0
                    && sub85_rms > voice_mid_rms * 0.34
                    && tingle_rms < sub85_rms * 0.48
                    && self.beat_cd_frames == 0
                {
                    let b_str = clamp_f64(sub_delta / (frame_raw_rms * 0.42).max(105.0), 0.0, 1.0);
                    let mult = if self.sub_beats_seen == 0 { 0.34 } else { 0.56 };
                    self.beat_long = clamp_f64(self.beat_long + mult * b_str, 0.0, 1.0);
                    self.sub_beats_seen += 1;
                    self.beat_cd_frames = 4;
                }

                self.blast_long *= 0.972;
                let vg = (vol_gain as f64).max(1.0);
                if sub85_rms * vg > 520.0
                    && tingle_rms * vg > 320.0
                    && r_sub > 0.28
                    && r_tingle > 0.18
                    && frame_raw_rms > (self.raw_rms_long * 1.65).max(480.0)
                {
                    self.blast_long = clamp_f64(self.blast_long + 0.52, 0.0, 1.0);
                }

                let scores = compute_macro_scene_scores(
                    self.raw_rms_long,
                    self.r_sub_avg,
                    self.r_bass_avg,
                    self.r_voice_avg,
                    self.r_tingle_avg,
                    self.beat_long,
                    self.blast_long,
                    self.sustain_long,
                    valley_ratio,
                    self.pause_frac,
                );
                let (best_macro, best_sc) = scores.best();
                self.live_auto_scene = best_macro;

                if !self.session_locked {
                    if self.active_cls_frames >= 15 {
                        self.detected_mode = best_macro.as_mode_str().to_string();
                        self.session_locked = true;
                        self.cooldown_frames = 28;
                        self.switch_streak = 0;
                    } else {
                        self.detected_mode = "识别中".to_string();
                    }
                } else {
                    let cur_scene = MacroScene::from_mode_str(&self.detected_mode);
                    let cur_sc = cur_scene.map(|s| scores.get(s)).unwrap_or(-9.0);
                    let need_margin = if self.fast_adapt_frames > 0 { 0.16 } else { 0.20 };
                    let need_frames = if self.fast_adapt_frames > 0 { 18 } else { 22 };
                    let can_switch = self.fast_adapt_frames > 0 || self.cooldown_frames == 0;

                    if can_switch && Some(best_macro) != cur_scene && best_sc > cur_sc + need_margin {
                        if self.switch_cand == Some(best_macro) {
                            self.switch_streak += 1;
                        } else {
                            self.switch_cand = Some(best_macro);
                            self.switch_streak = 1;
                        }
                        if self.switch_streak >= need_frames {
                            self.detected_mode = best_macro.as_mode_str().to_string();
                            self.cooldown_frames = 25;
                            self.switch_streak = 0;
                            self.fast_adapt_frames = 0;
                        }
                    } else {
                        self.switch_streak = (self.switch_streak - 1).max(0);
                    }
                }
            }
        }

        // 9. 场景映射与有效参数计算
        let is_auto = active_snap.auto_profile || selected_mode == "智能自动";
        let mut effective = active_snap.clone();
        let mut active_engine = selected_mode.as_str();

        if is_auto {
            let auto_base = ModeProfile::factory("智能自动");
            let int_ratio = active_snap.intensity / auto_base.intensity.max(0.10);
            let punch_ratio = active_snap.rhythm_punch / auto_base.rhythm_punch.max(0.05);
            let tex_ratio = active_snap.texture_amount / auto_base.texture_amount.max(0.05);
            let thr_ratio = active_snap.vibration_threshold / auto_base.vibration_threshold.max(40.0);

            let eff_scene = if let Some(sc) = MacroScene::from_mode_str(&self.detected_mode) {
                Some(sc)
            } else if !is_paused_silence && self.detected_mode == "识别中" {
                Some(self.live_auto_scene)
            } else {
                None
            };

            if let Some(scene) = eff_scene {
                let preset_name = scene.to_preset_name();
                let p_cfg = ModeProfile::factory(preset_name);
                let is_music = scene == MacroScene::Music;
                let base_punch = if is_music { 0.78 } else { p_cfg.rhythm_punch };
                let base_tex = if is_music { 0.54 } else { p_cfg.texture_amount };
                let base_int = if is_music { 0.80 } else { p_cfg.intensity };

                effective.dual_motor_mode = p_cfg.dual_motor_mode;
                effective.vocal_only_mode = p_cfg.vocal_only_mode;
                effective.adaptive_threshold = true;
                effective.vibration_threshold = clamp_f32(p_cfg.vibration_threshold * thr_ratio, 40.0, 8000.0);
                effective.map_in_max = p_cfg.map_in_max;
                effective.gamma_correction = if is_music { 1.22 } else { p_cfg.gamma_correction };
                effective.attack_rate = p_cfg.attack_rate;
                effective.release_rate = p_cfg.release_rate;
                effective.dead_zone = active_snap.dead_zone;
                effective.intensity = clamp_f32(base_int * int_ratio, 0.08, 1.0);
                effective.rhythm_punch = clamp01(base_punch * punch_ratio);
                effective.texture_amount = clamp01(base_tex * tex_ratio);
                active_engine = if is_music { "智能音乐" } else { preset_name };
            } else {
                effective.vibration_threshold = (self.noise_floor * 2.0).max(240.0);
                effective.attack_rate = 0.25;
                effective.release_rate = 0.50;
                effective.dead_zone = active_snap.dead_zone.max(0.015);
                effective.intensity = 0.0;
                active_engine = "安静";
            }
        }

        let adaptive_floor = if effective.adaptive_threshold {
            self.noise_floor * 1.55
        } else {
            0.0
        };
        let threshold = effective.vibration_threshold.max(adaptive_floor);
        let onset_thr = (threshold * 0.25).max(22.0);
        let onset_span = (effective.map_in_max * 0.42).max(300.0);

        let calc_onset = |on_val: f32, gm: Option<f32>, thr_scale: f32| -> f32 {
            let g = gm.unwrap_or(effective.gamma_correction);
            let mapped = map_value_gamma(on_val, onset_thr * thr_scale, onset_span, g);
            clamp01(mapped * effective.intensity)
        };

        let punch_gain = 1.55 * clamp01(effective.rhythm_punch).powf(0.85);
        let tex_gain = 1.42 * clamp01(effective.texture_amount).powf(0.82);

        let (mut target_left, mut target_right) = match active_engine {
            "安静" => (0.0, 0.0),
            "智能音乐" => {
                let k_l = calc_onset(on_kick_l.max(on_bass_l * 0.85), Some(1.08), 1.02) * punch_gain;
                let k_r = calc_onset(on_kick_r * 0.65, Some(1.15), 1.22) * punch_gain * 0.42;
                let mut d_r = calc_onset(on_crisp_r * 1.35 + on_vocal_r * 0.58, Some(1.02), 0.92) * tex_gain * 0.82;
                let d_l = calc_onset(on_crisp_l * 1.10 + on_vocal_l * 0.42, Some(1.12), 1.15) * tex_gain * 0.34;
                if k_l > 0.12 && on_crisp_r <= on_crisp_l * 1.35 {
                    d_r *= (1.0 - k_l * 1.25).max(0.16);
                }
                (clamp01(k_l + d_l), clamp01(d_r + k_r))
            }
            "低频沉浸" => {
                let b_l = calc_onset((on_kick_l * 1.15).max(on_bass_l), None, 0.96) * punch_gain * 1.06;
                let mut b_r = calc_onset(on_kick_r * 0.85, None, 1.18) * punch_gain * 0.52;
                if on_kick_l >= on_kick_r * 0.85 {
                    b_r *= 0.18;
                }
                let snare_r = calc_onset(on_crisp_r * 1.25, Some(1.18), 1.25) * tex_gain * 0.65;
                (clamp01(b_l), clamp01(b_r.max(snare_r)))
            }
            "全频强劲" => {
                let low_l = calc_onset((on_kick_l * 1.18).max(on_bass_l * 1.05), None, 0.88) * punch_gain;
                let low_r = calc_onset(on_kick_r * 0.92, None, 0.96) * punch_gain * 0.78;
                let hi_l = calc_onset(on_crisp_l * 1.25 + on_vocal_l * 0.85, None, 0.90) * tex_gain * 0.85;
                let hi_r = calc_onset(on_crisp_r * 1.38 + on_vocal_r * 0.92, None, 0.86) * tex_gain * 1.02;
                (
                    clamp01(low_l.max(hi_l) + low_l.min(hi_l) * 0.35),
                    clamp01(hi_r.max(low_r) + hi_r.min(low_r) * 0.35),
                )
            }
            "轻柔细腻" => {
                let trig_l = on_vocal_l * 0.82 + on_crisp_l * 1.45;
                let trig_r = on_vocal_r * 0.82 + on_crisp_r * 1.45;
                let mut v_l = calc_onset(trig_l, None, 0.74) * tex_gain * 0.76
                    + calc_onset(on_kick_l * 0.75, None, 0.95) * punch_gain * 0.55;
                let v_r = calc_onset(trig_r, None, 0.74) * tex_gain * 0.80;
                if trig_r >= trig_l * 0.82 && on_kick_l <= on_kick_r * 1.25 {
                    v_l *= 0.16;
                }
                let cap_max = clamp_f32(0.14 + 0.38 * effective.intensity, 0.16, 0.52);
                (clamp_f32(v_l, 0.0, cap_max * 0.90), clamp_f32(v_r, 0.0, cap_max))
            }
            "人声清晰" => {
                let mut voc_l = calc_onset(on_vocal_l * 1.08 + on_crisp_l * 0.62, None, 0.84) * tex_gain * 0.76;
                let voc_r = calc_onset(on_vocal_r * 1.08 + on_crisp_r * 0.62, None, 0.84) * tex_gain * 0.94;
                let chest_l = calc_onset(on_bass_l * 0.85, Some(1.15), 1.15) * punch_gain * 0.55;
                if on_vocal_r >= on_vocal_l * 0.80 {
                    voc_l *= 0.20;
                }
                (clamp01(voc_l + chest_l), clamp01(voc_r))
            }
            _ => (
                clamp01(calc_onset(on_bass_l + on_vocal_l * 0.6, None, 1.0) * punch_gain),
                clamp01(calc_onset(on_crisp_r + on_vocal_r * 0.8, None, 1.0) * tex_gain),
            ),
        };

        let (left_rel, right_rel) = if is_paused_silence {
            target_left = 0.0;
            target_right = 0.0;
            (0.65, 0.68)
        } else {
            (effective.release_rate.max(0.42), (effective.release_rate * 1.18).max(0.46))
        };

        self.left_vib = smooth_signal(self.left_vib, target_left, effective.attack_rate.max(0.56), left_rel);
        self.right_vib = smooth_signal(self.right_vib, target_right, effective.attack_rate.max(0.60), right_rel);

        self.left_vib = apply_motor_deadzone(self.left_vib, effective.dead_zone);
        self.right_vib = apply_motor_deadzone(self.right_vib, effective.dead_zone);

        let mut d = ctx.shared.lock().unwrap();
        if d.enabled {
            d.audio_left = self.left_vib;
            d.audio_right = self.right_vib;
        } else {
            self.left_vib = 0.0;
            self.right_vib = 0.0;
            d.audio_left = 0.0;
            d.audio_right = 0.0;
        }
        d.stats.total_rms = total_rms;
        d.stats.vocal_rms = vocal_rms;
        d.stats.bass_rms = bass_rms;
        d.stats.peak_rms = (d.stats.peak_rms * 0.97).max(total_rms);
        d.stats.noise_floor = self.noise_floor;
        d.stats.effective_threshold = threshold;
        d.stats.detected_mode = self.detected_mode.clone();
        d.stats.beat_pulse = transient.max(kick_flux * 0.92);
        d.stats.spectrum = spectrum;
        d.stats.spectrum_l = spectrum_l;
        d.stats.spectrum_r = spectrum_r;
        if auto_calibrating {
            d.stats.calibrating_left = cal_left_sec;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_macro_scene_scores() {
        // 播客干声人声
        let s_voc = compute_macro_scene_scores(600.0, 0.04, 0.12, 0.85, 0.15, 0.02, 0.0, 0.40, 0.10, 0.18);
        assert_eq!(s_voc.best().0, MacroScene::Vocal);

        // 音乐鼓点
        let s_mus = compute_macro_scene_scores(1200.0, 0.55, 0.65, 0.35, 0.18, 0.62, 0.05, 0.78, 0.45, 0.02);
        assert_eq!(s_mus.best().0, MacroScene::Music);

        // 轻柔 ASMR
        let s_asmr = compute_macro_scene_scores(140.0, 0.03, 0.06, 0.30, 0.65, 0.0, 0.0, 0.30, 0.15, 0.25);
        assert_eq!(s_asmr.best().0, MacroScene::Asmr);

        // 影院爆炸
        let s_cin = compute_macro_scene_scores(1800.0, 0.42, 0.50, 0.40, 0.35, 0.25, 0.65, 0.65, 0.35, 0.05);
        assert_eq!(s_cin.best().0, MacroScene::Cinema);
    }

    #[test]
    fn test_fft_sine_energy_scale() {
        // 验证与 NumPy rfft(samples * hanning(n) * 1.633) 相同的 RMS 标定
        let n = 512;
        let rate = 48000;
        let amp = 2000.0_f32;
        let freq = 1000.0_f32;
        let samples: Vec<f32> = (0..n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * (i as f32) / (rate as f32)).sin())
            .collect();
        let hann = make_hanning(n);
        let weights = make_rfft_weights(n);
        let mut planner = FftPlanner::<f32>::new();
        let plan = planner.plan_fft_forward(n);
        let mut buf: Vec<Complex<f32>> = (0..n)
            .map(|i| Complex::new(samples[i] * hann[i], 0.0))
            .collect();
        plan.process(&mut buf);
        let bins = n / 2 + 1;
        let mut energy = 0.0_f64;
        for i in 0..bins {
            energy += ((buf[i].re as f64).powi(2) + (buf[i].im as f64).powi(2)) * weights[i];
        }
        let rms = (energy / ((n * n) as f64)).sqrt();
        let expected_rms = (amp as f64) / 2.0_f64.sqrt();
        // 1.633 * sqrt(3/8) ≈ 1.000004，误差应 < 1%
        assert!((rms - expected_rms).abs() / expected_rms < 0.015, "rms={rms}, expected={expected_rms}");
    }
}
