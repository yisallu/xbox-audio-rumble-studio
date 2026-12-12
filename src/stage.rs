use std::f32::consts::PI;

use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1PathGeometry, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};

use crate::d2d_ui::{col_rgb, hex_rgb, lerp_rgb_f, palette_sample, use_brush};
use crate::state::{clamp01, CYAN_HI, GREEN_HI, MAX_RMS_DISPLAY, PURPLE_HI};

pub const PALETTE_BASS_PULSE: [(f32, u32); 4] = [
    (0.0, 0x10b981),
    (0.50, 0x34d399),
    (0.82, 0xa3e635),
    (1.0, 0xfde047),
];

pub const PALETTE_MAIN_SPECTRUM: [(f32, u32); 5] = [
    (0.0, 0x2dd4bf),
    (0.25, 0x38bdf8),
    (0.52, 0x818cf8),
    (0.76, 0xe879f9),
    (1.0, 0xfb7185),
];

pub const PALETTE_HIGH_DETAIL: [(f32, u32); 4] = [
    (0.0, 0x38bdf8),
    (0.45, 0xa855f7),
    (0.82, 0xf472b6),
    (1.0, 0xfda4af),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiscRole {
    Bass,
    Audio,
    Detail,
}

/// 一次性预构建的静态矢量几何体缓存（渲染热路径 0 次 CreatePathGeometry！）
pub struct StageGeoCache {
    pub bass_blade: Option<ID2D1PathGeometry>,
    pub bass_inner: Option<ID2D1PathGeometry>,
    pub bass_trail: Option<ID2D1PathGeometry>,
    pub detail_blade: Option<ID2D1PathGeometry>,
    pub detail_inner: Option<ID2D1PathGeometry>,
    pub detail_trail: Option<ID2D1PathGeometry>,
    pub motor_track_arc: Option<ID2D1PathGeometry>,
}

impl StageGeoCache {
    pub fn build(factory: &ID2D1Factory, r_core_motor: f32) -> Self {
        let make_poly = |pts: &[D2D_POINT_2F]| -> Option<ID2D1PathGeometry> {
            if pts.len() < 3 {
                return None;
            }
            unsafe {
                let geo = factory.CreatePathGeometry().ok()?;
                let sink = geo.Open().ok()?;
                sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&pts[1..]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close().ok()?;
                Some(geo)
            }
        };

        let r_hub = r_core_motor * 0.22;
        let r_tip = r_core_motor * 0.75;

        let bass_blade = make_poly(&DiscUnit::build_fan_blade_points(
            0.0,
            0.0,
            0.0,
            r_hub,
            r_tip,
            16.0_f32.to_radians(),
            36.0_f32.to_radians(),
            7.0_f32.to_radians(),
        ));
        let bass_inner = make_poly(&DiscUnit::build_fan_blade_points(
            0.0,
            0.0,
            2.5_f32.to_radians(),
            r_hub + (r_tip - r_hub) * 0.16,
            r_tip - (r_tip - r_hub) * 0.14,
            16.0_f32.to_radians() * 0.55,
            36.0_f32.to_radians() * 0.58,
            7.0_f32.to_radians() * 0.85,
        ));
        let bass_trail = make_poly(&DiscUnit::build_fan_blade_points(
            0.0,
            0.0,
            0.0,
            r_hub,
            r_tip,
            16.0_f32.to_radians() * 0.92,
            36.0_f32.to_radians() * 0.94,
            7.0_f32.to_radians(),
        ));

        let detail_blade = make_poly(&DiscUnit::build_fan_blade_points(
            0.0,
            0.0,
            0.0,
            r_hub,
            r_tip,
            10.5_f32.to_radians(),
            21.5_f32.to_radians(),
            6.0_f32.to_radians(),
        ));
        let detail_inner = make_poly(&DiscUnit::build_fan_blade_points(
            0.0,
            0.0,
            2.5_f32.to_radians(),
            r_hub + (r_tip - r_hub) * 0.16,
            r_tip - (r_tip - r_hub) * 0.14,
            10.5_f32.to_radians() * 0.55,
            21.5_f32.to_radians() * 0.58,
            6.0_f32.to_radians() * 0.85,
        ));
        let detail_trail = make_poly(&DiscUnit::build_fan_blade_points(
            0.0,
            0.0,
            0.0,
            r_hub,
            r_tip,
            10.5_f32.to_radians() * 0.92,
            21.5_f32.to_radians() * 0.94,
            6.0_f32.to_radians(),
        ));

        let motor_track_arc = build_arc_geometry(factory, r_core_motor * 0.87, 135.0, 270.0);

        Self {
            bass_blade,
            bass_inner,
            bass_trail,
            detail_blade,
            detail_inner,
            detail_trail,
            motor_track_arc,
        }
    }
}

/// 绑定在具体 RenderTarget 上的漫反射光晕画刷缓存（0 次热路径分配）
pub struct StageAmbientBrushes {
    pub active: [Option<ID2D1RadialGradientBrush>; 3],
    pub dimmed: [Option<ID2D1RadialGradientBrush>; 3],
}

impl StageAmbientBrushes {
    pub fn build(rt: &ID2D1RenderTarget, stage: &StageCluster) -> Self {
        let discs = [&stage.disc_left, &stage.disc_audio, &stage.disc_right];
        let make_one = |d: &DiscUnit, alpha: f32| -> Option<ID2D1RadialGradientBrush> {
            let r_amb = d.radius * 0.92;
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: col_rgb(d.glow_rgb.0, d.glow_rgb.1, d.glow_rgb.2, alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: col_rgb(d.glow_rgb.0, d.glow_rgb.1, d.glow_rgb.2, alpha * 0.42),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: col_rgb(d.glow_rgb.0, d.glow_rgb.1, d.glow_rgb.2, 0.0),
                },
            ];
            unsafe {
                let col = rt
                    .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    .ok()?;
                let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: D2D_POINT_2F { x: 0.0, y: 0.0 },
                    gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                    radiusX: r_amb,
                    radiusY: r_amb,
                };
                rt.CreateRadialGradientBrush(&props, None, &col).ok()
            }
        };
        Self {
            active: [
                make_one(discs[0], 0.13),
                make_one(discs[1], 0.13),
                make_one(discs[2], 0.13),
            ],
            dimmed: [
                make_one(discs[0], 0.03),
                make_one(discs[1], 0.03),
                make_one(discs[2], 0.03),
            ],
        }
    }
}

fn build_arc_geometry(
    factory: &ID2D1Factory,
    r: f32,
    start_deg: f32,
    sweep_deg: f32,
) -> Option<ID2D1PathGeometry> {
    if sweep_deg <= 0.5 {
        return None;
    }
    let sweep = sweep_deg.min(359.5);
    let a0 = start_deg.to_radians();
    let a1 = (start_deg + sweep).to_radians();
    let p0 = D2D_POINT_2F { x: r * a0.cos(), y: r * a0.sin() };
    let p1 = D2D_POINT_2F { x: r * a1.cos(), y: r * a1.sin() };
    unsafe {
        let geo = factory.CreatePathGeometry().ok()?;
        let sink = geo.Open().ok()?;
        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p1,
            size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep > 180.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close().ok()?;
        Some(geo)
    }
}

#[inline]
fn rot_trans(cos_a: f32, sin_a: f32, tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: cos_a,
        M12: sin_a,
        M21: -sin_a,
        M22: cos_a,
        M31: tx,
        M32: ty,
    }
}

pub struct DiscUnit {
    pub cx: f32,
    pub cy: f32,
    pub radius: f32,
    pub r_core: f32,
    pub r_start: f32,
    pub max_len: f32,
    pub base_hw: f32,
    pub cap_thick: f32,
    pub bar_count: usize,
    pub role: DiscRole,
    pub glow_rgb: (f32, f32, f32),
    pub palette_first: (f32, f32, f32),
    pub palette_last: (f32, f32, f32),
    pub max_val: f32,
    pub dirs: Vec<(f32, f32)>,
    pub bar_colors: Vec<(f32, f32, f32)>,

    pub bars: Vec<f32>,
    pub peaks: Vec<f32>,
    pub peak_vels: Vec<f32>,
    pub disp_center_val: f32,
    pub pump: f32,
    pub phase: f32,
    pub rotor_angle: f32,
    pub rpm_norm: f32,
    pub visual_omega: f32,
    pub shake_phase: f32,
    pub shake_x: f32,
    pub shake_y: f32,
    pub motion_energy: f32,
}

impl DiscUnit {
    pub fn new(
        cx: f32,
        cy: f32,
        diam_logic: f32,
        scale: f32,
        bar_count: usize,
        palette: &[(f32, u32)],
        glow_hex: u32,
        max_val: f32,
        role: DiscRole,
    ) -> Self {
        let diam = diam_logic * scale;
        let radius = diam * 0.48;
        let r_core = radius * 0.376;
        let r_start = r_core + 4.5 * scale;
        let max_len = (radius * 0.95) - r_start;
        let circum = 2.0 * PI * r_start;
        let base_hw = (1.4 * scale).max((circum / bar_count as f32) * 0.30);
        let cap_thick = (2.2 * scale).max(radius * 0.022);

        let mut dirs = Vec::with_capacity(bar_count);
        let mut bar_colors = Vec::with_capacity(bar_count);
        let half = bar_count as f32 * 0.5;
        for i in 0..bar_count {
            let ang = -PI * 0.5 + (2.0 * PI * (i as f32) / (bar_count as f32));
            dirs.push((ang.cos(), ang.sin()));
            let sym_t = if (i as f32) < half {
                (i as f32) / half
            } else {
                ((bar_count - i) as f32) / half
            };
            bar_colors.push(palette_sample(palette, sym_t));
        }

        Self {
            cx,
            cy,
            radius,
            r_core,
            r_start,
            max_len,
            base_hw,
            cap_thick,
            bar_count,
            role,
            glow_rgb: hex_rgb(glow_hex),
            palette_first: hex_rgb(palette[0].1),
            palette_last: hex_rgb(palette[palette.len() - 1].1),
            max_val: max_val.max(1e-6),
            dirs,
            bar_colors,
            bars: vec![0.0; bar_count],
            peaks: vec![0.0; bar_count],
            peak_vels: vec![0.0; bar_count],
            disp_center_val: 0.0,
            pump: 0.0,
            phase: 0.0,
            rotor_angle: -PI * 0.5,
            rpm_norm: 0.0,
            visual_omega: 0.0,
            shake_phase: 0.0,
            shake_x: 0.0,
            shake_y: 0.0,
            motion_energy: 0.0,
        }
    }

    pub fn is_settled(&self) -> bool {
        if self.rpm_norm > 0.001 || self.pump > 0.003 {
            return false;
        }
        if self.bars.iter().any(|&v| v > 0.002) {
            return false;
        }
        if self.peaks.iter().any(|&p| p > 0.004) {
            return false;
        }
        if self.role == DiscRole::Audio && self.disp_center_val > 10.0 {
            return false;
        }
        true
    }

    pub fn reset_idle(&mut self) {
        self.bars.fill(0.0);
        self.peaks.fill(0.0);
        self.peak_vels.fill(0.0);
        self.pump = 0.0;
        self.rpm_norm = 0.0;
        self.disp_center_val = 0.0;
        self.shake_x = 0.0;
        self.shake_y = 0.0;
        self.motion_energy = 0.0;
    }

    pub fn step_physics(
        &mut self,
        dt: f32,
        bar_targets: &[f32],
        center_val: f32,
        pump_tgt: f32,
        active: bool,
        launch_prog: Option<f32>,
    ) {
        self.phase += dt * (2.6 + 5.2 * self.pump);
        let n = self.bar_count;
        let grav_acc = 18.5_f32;
        let up_k = 1.0 - (-dt / 0.020).exp();
        let dn_k = 1.0 - (-dt / 0.105).exp();
        let mut max_delta = 0.0_f32;

        if let (Some(p), true) = (launch_prog, active) {
            let p = clamp01(p);
            let burst = (p * PI).sin().max(0.0).powf(0.75);
            let l_k = 1.0 - (-dt / 0.018).exp();
            for i in 0..n {
                let ang = 2.0 * PI * (i as f32) / (n as f32);
                let tgt = clamp01(burst * (0.55 + 0.45 * (ang * 2.0 + p * 4.0).sin().abs()));
                let cur = self.bars[i];
                let nxt = cur + (tgt - cur) * l_k;
                max_delta = max_delta.max((nxt - cur).abs());
                if nxt > self.peaks[i] {
                    self.peaks[i] = nxt;
                    self.peak_vels[i] = ((nxt - cur) / dt.max(0.004) * 0.28).max(0.0);
                } else {
                    self.peak_vels[i] -= grav_acc * dt;
                    self.peaks[i] = nxt.max((self.peaks[i] + self.peak_vels[i] * dt).min(1.06));
                }
                self.bars[i] = nxt;
            }
            self.pump = burst * 0.85;
            max_delta = max_delta.max(0.2);
        } else {
            for i in 0..n {
                let tgt = if active && i < bar_targets.len() {
                    clamp01(bar_targets[i])
                } else {
                    0.0
                };
                let cur = self.bars[i];
                let mut nxt = if tgt > cur {
                    cur + (tgt - cur) * up_k
                } else {
                    cur + (tgt - cur) * dn_k
                };
                if tgt <= cur && nxt < 0.003 {
                    nxt = 0.0;
                }
                let diff_b = nxt - cur;
                max_delta = max_delta.max(diff_b.abs());
                self.bars[i] = nxt;

                if nxt >= self.peaks[i] {
                    self.peaks[i] = nxt;
                    if diff_b > 0.015 {
                        self.peak_vels[i] =
                            self.peak_vels[i].max(((diff_b / dt.max(0.004)) * 0.22).clamp(0.0, 4.8));
                    } else {
                        self.peak_vels[i] = self.peak_vels[i].max(0.0);
                    }
                } else {
                    self.peak_vels[i] -= grav_acc * dt;
                    self.peaks[i] += self.peak_vels[i] * dt;
                    if self.peaks[i] <= nxt {
                        self.peaks[i] = nxt;
                        self.peak_vels[i] = 0.0;
                    } else if self.peaks[i] > 1.07 {
                        self.peaks[i] = 1.07;
                        self.peak_vels[i] = self.peak_vels[i].min(0.0);
                    }
                }
            }
            let pt = if active { clamp01(pump_tgt) } else { 0.0 };
            let pk = if pt > self.pump {
                1.0 - (-dt / 0.022).exp()
            } else {
                1.0 - (-dt / 0.095).exp()
            };
            self.pump += (pt - self.pump) * pk;
            if self.pump < 0.002 {
                self.pump = 0.0;
            }
        }

        let cv = if active { center_val.max(0.0) } else { 0.0 };
        let dc = cv - self.disp_center_val;
        let ck = if dc > 0.0 {
            1.0 - (-dt / 0.025).exp()
        } else {
            1.0 - (-dt / 0.085).exp()
        };
        self.disp_center_val += dc * ck;
        if dc.abs() < self.max_val * 0.001 {
            self.disp_center_val = cv;
        }

        if self.role != DiscRole::Audio {
            let raw_duty = if active { clamp01(cv / self.max_val) } else { 0.0 };
            let is_bass = self.role == DiscRole::Bass;
            let n_blades = if is_bass { 3.0 } else { 5.0 };
            let target_rpm = if raw_duty > 0.006 { raw_duty.powf(0.72) } else { 0.0 };
            let tau = if target_rpm > self.rpm_norm {
                if is_bass { 0.055 } else { 0.030 }
            } else if is_bass {
                0.072
            } else {
                0.050
            };
            self.rpm_norm += (target_rpm - self.rpm_norm) * (1.0 - (-dt / tau).exp());
            if target_rpm <= 0.0 && self.rpm_norm < 0.010 {
                self.rpm_norm = 0.0;
            }

            let max_vis_omega = if is_bass { 20.5 } else { 16.2 };
            if self.rpm_norm > 0.0 {
                self.visual_omega = 1.4 + (max_vis_omega - 1.4) * self.rpm_norm.powf(0.78);
                let blade_pitch = (2.0 * PI) / n_blades;
                let d_theta = (self.visual_omega * dt).min(blade_pitch * 0.22);
                self.rotor_angle = (self.rotor_angle + d_theta) % (2.0 * PI);
            } else {
                self.visual_omega = 0.0;
            }

            if self.rpm_norm > 0.008 {
                self.shake_phase += dt
                    * if is_bass {
                        36.0 + 28.0 * self.rpm_norm
                    } else {
                        64.0 + 42.0 * self.rpm_norm
                    };
                let amp_s = (if is_bass { 0.028 } else { 0.018 }) * self.rpm_norm.powf(0.9);
                self.shake_x = (self.shake_phase * 1.13).sin() * amp_s;
                self.shake_y = (self.shake_phase * 1.37).cos() * amp_s;
            } else {
                self.shake_x = 0.0;
                self.shake_y = 0.0;
            }
        }

        self.motion_energy = (max_delta / dt.max(0.004)).max(self.rpm_norm).max(self.pump * 0.8);
    }

    pub fn build_fan_blade_points(
        mx: f32,
        my: f32,
        base_angle: f32,
        r_hub: f32,
        r_tip: f32,
        root_hw: f32,
        tip_hw: f32,
        tilt_rad: f32,
    ) -> Vec<D2D_POINT_2F> {
        let r_shoulder = r_hub + (r_tip - r_hub) * 0.72;
        let mut pts = Vec::with_capacity(24);
        for i in 0..5 {
            let t = i as f32 / 4.0;
            let r = r_hub + (r_shoulder - r_hub) * t;
            let c_a = base_angle - tilt_rad * t;
            let hw = root_hw + (tip_hw - root_hw) * t.powf(0.72);
            pts.push(D2D_POINT_2F { x: mx + r * (c_a + hw).cos(), y: my + r * (c_a + hw).sin() });
        }
        let c_tip = base_angle - tilt_rad;
        for i in 1..5 {
            let f = i as f32 / 4.0;
            let ang_k = f * (PI * 0.5);
            let r = r_shoulder + (r_tip - r_shoulder) * ang_k.sin();
            let hw = tip_hw * (0.76 + 0.24 * ang_k.cos());
            pts.push(D2D_POINT_2F { x: mx + r * (c_tip + hw).cos(), y: my + r * (c_tip + hw).sin() });
        }
        let arc_hw = tip_hw * 0.76;
        for i in 1..7 {
            let f = i as f32 / 6.0;
            let a = c_tip + arc_hw * (1.0 - 2.0 * f);
            pts.push(D2D_POINT_2F { x: mx + r_tip * a.cos(), y: my + r_tip * a.sin() });
        }
        for i in 1..5 {
            let f = i as f32 / 4.0;
            let ang_k = (1.0 - f) * (PI * 0.5);
            let r = r_shoulder + (r_tip - r_shoulder) * ang_k.sin();
            let hw = tip_hw * (0.76 + 0.24 * ang_k.cos());
            pts.push(D2D_POINT_2F { x: mx + r * (c_tip - hw).cos(), y: my + r * (c_tip - hw).sin() });
        }
        for i in (0..4).rev() {
            let t = i as f32 / 4.0;
            let r = r_hub + (r_shoulder - r_hub) * t;
            let c_a = base_angle - tilt_rad * t;
            let hw = root_hw + (tip_hw - root_hw) * t.powf(0.72);
            pts.push(D2D_POINT_2F { x: mx + r * (c_a - hw).cos(), y: my + r * (c_a - hw).sin() });
        }
        pts
    }
}

pub struct StageCluster {
    pub sw: f32,
    pub sh: f32,
    pub scale: f32,
    pub disc_left: DiscUnit,
    pub disc_audio: DiscUnit,
    pub disc_right: DiscUnit,
}

impl StageCluster {
    pub fn new(scale: f32) -> Self {
        let sw = (646.0 * scale).round();
        let sh = (226.0 * scale).round();
        let cx_l = sw * 0.172;
        let cx_m = sw * 0.500;
        let cx_r = sw * 0.828;
        let cy = sh * 0.500;

        Self {
            sw,
            sh,
            scale,
            disc_left: DiscUnit::new(cx_l, cy, 176.0, scale, 32, &PALETTE_BASS_PULSE, GREEN_HI, 1.0, DiscRole::Bass),
            disc_audio: DiscUnit::new(cx_m, cy, 216.0, scale, 48, &PALETTE_MAIN_SPECTRUM, CYAN_HI, MAX_RMS_DISPLAY, DiscRole::Audio),
            disc_right: DiscUnit::new(cx_r, cy, 176.0, scale, 32, &PALETTE_HIGH_DETAIL, PURPLE_HI, 1.0, DiscRole::Detail),
        }
    }

    pub fn is_in_center_sphere(&self, local_x: f32, local_y: f32) -> bool {
        let dx = local_x - self.disc_audio.cx;
        let dy = local_y - self.disc_audio.cy;
        let r = self.disc_audio.radius * 1.04;
        dx * dx + dy * dy <= r * r
    }

    pub fn hit_discs_r2(&self) -> [(f32, f32, f32); 3] {
        [
            (self.disc_left.cx, self.disc_left.cy, (self.disc_left.radius * 1.03).powi(2)),
            (self.disc_audio.cx, self.disc_audio.cy, (self.disc_audio.radius * 1.03).powi(2)),
            (self.disc_right.cx, self.disc_right.cy, (self.disc_right.radius * 1.03).powi(2)),
        ]
    }

    pub fn is_settled(&self) -> bool {
        self.disc_left.is_settled() && self.disc_audio.is_settled() && self.disc_right.is_settled()
    }

    pub fn peak_motion(&self) -> f32 {
        self.disc_left
            .motion_energy
            .max(self.disc_audio.motion_energy)
            .max(self.disc_right.motion_energy)
    }

    pub fn reset_idle(&mut self) {
        self.disc_left.reset_idle();
        self.disc_audio.reset_idle();
        self.disc_right.reset_idle();
    }

    fn build_directional_ring(
        count: usize,
        band_primary: &[f32],
        band_opposite: &[f32],
        motor_val: f32,
        beat: f32,
        audio_active: f32,
        manual_override: bool,
    ) -> (Vec<f32>, f32) {
        let half = count / 2;
        let n_p = band_primary.len().max(1);
        let n_o = band_opposite.len().max(1);

        if manual_override && audio_active < 0.02 && motor_val > 0.02 {
            let mut bars = Vec::with_capacity(count);
            for i in 0..count {
                let ang = (2.0 * PI * (i as f32)) / (count as f32);
                let lobe = (ang * 2.0).cos().max(0.0).powi(3);
                bars.push(clamp01(motor_val * lobe));
            }
            return (bars, clamp01(motor_val));
        }

        let avg_p = if band_primary.is_empty() {
            0.0
        } else {
            band_primary.iter().sum::<f32>() / (n_p as f32)
        };
        let avg_o = if band_opposite.is_empty() {
            0.0
        } else {
            band_opposite.iter().sum::<f32>() / (n_o as f32)
        };

        let mut right_half = Vec::with_capacity(half);
        let mut left_half = Vec::with_capacity(half);
        let gain = audio_active * (0.95 + 0.45 * beat);
        let denom = (half.saturating_sub(1)).max(1) as f32;

        for i in 0..half {
            let idx_p = (((i as f32) / denom) * ((n_p - 1) as f32)).round() as usize;
            let idx_o = (((i as f32) / denom) * ((n_o - 1) as f32)).round() as usize;
            let vp = band_primary.get(idx_p).copied().unwrap_or(0.0);
            let vo = band_opposite.get(idx_o).copied().unwrap_or(0.0);
            let sp = (vp - avg_p * 0.55).max(0.0) * 1.45;
            let so = (vo - avg_o * 0.55).max(0.0) * 1.45;
            right_half.push(clamp01(sp.powf(1.35) * gain));
            left_half.push(clamp01(so.powf(1.35) * gain));
        }

        let mut bars = right_half;
        left_half.reverse();
        bars.extend(left_half);
        let max_b = bars.iter().copied().fold(0.0_f32, f32::max);
        let peak_p = clamp01(max_b.max(motor_val * 0.85));
        (bars, peak_p)
    }

    pub fn step(
        &mut self,
        dt: f32,
        total_rms: f32,
        beat: f32,
        l_out: f32,
        r_out: f32,
        spec_l: &[f32; 24],
        spec_r: &[f32; 24],
        manual_override: bool,
        launch_prog: Option<f32>,
    ) {
        let beat = clamp01(beat);
        let audio_active = clamp01((total_rms - 25.0) / 110.0);

        let (left_bars, left_pump) = Self::build_directional_ring(
            32,
            &spec_r[..10],
            &spec_l[..10],
            l_out,
            beat * 1.15,
            audio_active,
            manual_override,
        );

        let mut audio_bars = Vec::with_capacity(48);
        let gain_a = audio_active * (0.95 + 0.38 * beat);
        for &v in spec_r.iter() {
            audio_bars.push(clamp01(v * gain_a));
        }
        for &v in spec_l.iter().rev() {
            audio_bars.push(clamp01(v * gain_a));
        }
        let audio_pump = clamp01((beat * 0.95).max((total_rms / MAX_RMS_DISPLAY).max(0.0).powf(0.7)));

        let (right_bars, right_pump) = Self::build_directional_ring(
            32,
            &spec_r[8..],
            &spec_l[8..],
            r_out,
            beat * 0.75,
            audio_active,
            manual_override,
        );

        self.disc_left.step_physics(dt, &left_bars, l_out, left_pump, true, launch_prog);
        self.disc_audio.step_physics(dt, &audio_bars, total_rms, audio_pump, true, launch_prog);
        self.disc_right.step_physics(dt, &right_bars, r_out, right_pump, true, launch_prog);
    }

    /// 零 COM 分配极速矢量绘制（每帧 < 0.3ms，144Hz 满帧无压力！）
    pub fn draw(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        geo_cache: &StageGeoCache,
        ambient: Option<&StageAmbientBrushes>,
        round_stroke: Option<&ID2D1StrokeStyle>,
        origin_x: f32,
        origin_y: f32,
        hud_mode: bool,
        dimmed: bool,
    ) {
        let discs = [&self.disc_left, &self.disc_audio, &self.disc_right];
        let s = self.scale;

        // 1. 缓存的漫反射背景柔光（仅主界面）
        if !hud_mode {
            if let Some(amb) = ambient {
                let arr = if dimmed { &amb.dimmed } else { &amb.active };
                for (idx, d) in discs.iter().enumerate() {
                    if let Some(rb) = &arr[idx] {
                        let cx = origin_x + d.cx;
                        let cy = origin_y + d.cy;
                        let r_amb = d.radius * 0.92;
                        unsafe {
                            rt.SetTransform(&Matrix3x2::translation(cx, cy));
                            rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F { x: 0.0, y: 0.0 },
                                    radiusX: r_amb,
                                    radiusY: r_amb,
                                },
                                rb,
                            );
                        }
                    }
                }
                unsafe { rt.SetTransform(&Matrix3x2::identity()); }
            }
        }

        // 2. 逐个圆盘绘制
        for d in discs {
            let cx = origin_x + d.cx;
            let cy = origin_y + d.cy;
            if dimmed && !hud_mode {
                self.draw_disc_dimmed(rt, brush, geo_cache, round_stroke, d, cx, cy, s);
            } else {
                self.draw_disc_active(rt, brush, geo_cache, round_stroke, d, cx, cy, s, hud_mode);
            }
        }
        unsafe { rt.SetTransform(&Matrix3x2::identity()); }
    }

    fn draw_disc_dimmed(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        geo_cache: &StageGeoCache,
        round_stroke: Option<&ID2D1StrokeStyle>,
        d: &DiscUnit,
        cx: f32,
        cy: f32,
        s: f32,
    ) {
        let len = d.max_len * 0.035;
        let hw = d.base_hw;
        let bar_rect = D2D_RECT_F {
            left: d.r_start,
            top: -hw,
            right: d.r_start + len,
            bottom: hw,
        };
        unsafe {
            brush.SetColor(&col_rgb(72.0 / 255.0, 84.0 / 255.0, 112.0 / 255.0, 0.34));
            for &(ux, uy) in &d.dirs {
                rt.SetTransform(&rot_trans(ux, uy, cx, cy));
                rt.FillRectangle(&bar_rect, brush);
            }
            rt.SetTransform(&Matrix3x2::identity());

            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: d.r_core,
                radiusY: d.r_core,
            };
            rt.FillEllipse(&ell, use_brush(brush, col_rgb(10.0 / 255.0, 14.0 / 255.0, 24.0 / 255.0, 0.97)));
            rt.DrawEllipse(&ell, use_brush(brush, col_rgb(52.0 / 255.0, 62.0 / 255.0, 84.0 / 255.0, 0.38)), 1.3 * s, None);

            if d.role == DiscRole::Audio {
                let sp = d.r_core * 0.80;
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - sp, y: cy },
                    D2D_POINT_2F { x: cx + sp, y: cy },
                    use_brush(brush, col_rgb(68.0 / 255.0, 80.0 / 255.0, 104.0 / 255.0, 0.44)),
                    1.4 * s,
                    round_stroke,
                );
            } else {
                let is_bass = d.role == DiscRole::Bass;
                let nb = if is_bass { 3 } else { 5 };
                let blade_geo = if is_bass {
                    geo_cache.bass_blade.as_ref()
                } else {
                    geo_cache.detail_blade.as_ref()
                };
                if let Some(geo) = blade_geo {
                    brush.SetColor(&col_rgb(64.0 / 255.0, 74.0 / 255.0, 96.0 / 255.0, 0.53));
                    for b in 0..nb {
                        let ba = -PI * 0.5 + (2.0 * PI * (b as f32) / (nb as f32));
                        rt.SetTransform(&rot_trans(ba.cos(), ba.sin(), cx, cy));
                        rt.FillGeometry(geo, brush, None);
                    }
                    rt.SetTransform(&Matrix3x2::identity());
                }
                let rh = d.r_core * 0.22;
                let hub = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: rh,
                    radiusY: rh,
                };
                rt.FillEllipse(&hub, use_brush(brush, col_rgb(14.0 / 255.0, 19.0 / 255.0, 32.0 / 255.0, 0.96)));
                rt.DrawEllipse(&hub, use_brush(brush, col_rgb(74.0 / 255.0, 86.0 / 255.0, 110.0 / 255.0, 0.44)), 1.2 * s, None);
            }
        }
    }

    fn draw_disc_active(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        geo_cache: &StageGeoCache,
        round_stroke: Option<&ID2D1StrokeStyle>,
        d: &DiscUnit,
        cx: f32,
        cy: f32,
        s: f32,
        hud_mode: bool,
    ) {
        let r_cap_base = d.r_start + 2.8 * s + d.cap_thick * 0.5;
        let hl_cap = d.cap_thick * 0.5;
        let chw = d.base_hw * 1.38;

        // 1. 零分配旋转矩形画外圈连续音柱 + 辉光外晕 + 抛飞小帽
        unsafe {
            for i in 0..d.bar_count {
                let v = clamp01(d.bars[i]);
                let (ux, uy) = d.dirs[i];
                let base_col = d.bar_colors[i];
                let len = d.max_len * (0.035 + 0.965 * v);
                let hw = d.base_hw * (1.0 + 0.28 * v);
                let bar_alpha = (170.0 + 85.0 * clamp01(v * 1.4)) / 255.0;
                let bright_t = clamp01((v - 0.55) * 0.72);
                let bright_col = lerp_rgb_f(base_col, (1.0, 1.0, 1.0), bright_t);

                rt.SetTransform(&rot_trans(ux, uy, cx, cy));

                // 强音柱发光外晕
                if v > 0.16 {
                    let g_pad = 1.6 * s;
                    let g_ext = 1.8 * s;
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: d.r_start,
                            top: -(hw + g_pad),
                            right: d.r_start + len + g_ext,
                            bottom: hw + g_pad,
                        },
                        use_brush(brush, col_rgb(base_col.0, base_col.1, base_col.2, 0.22 * v)),
                    );
                }

                // 音柱本体
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: d.r_start,
                        top: -hw,
                        right: d.r_start + len,
                        bottom: hw,
                    },
                    use_brush(brush, col_rgb(bright_col.0, bright_col.1, bright_col.2, bar_alpha)),
                );

                // 抛飞峰值小帽
                let pk = d.peaks[i];
                if pk > 0.045 {
                    let rc = r_cap_base + d.max_len * (0.035 + 0.965 * pk);
                    let cap_col = lerp_rgb_f(base_col, (1.0, 1.0, 1.0), 0.72);
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: rc - hl_cap,
                            top: -chw,
                            right: rc + hl_cap,
                            bottom: chw,
                        },
                        use_brush(brush, col_rgb(cap_col.0, cap_col.1, cap_col.2, 235.0 / 255.0)),
                    );
                }
            }
            rt.SetTransform(&Matrix3x2::identity());

            // 2. 连续冲击波光环
            let core_pump = if d.role == DiscRole::Audio { d.pump } else { d.rpm_norm };
            if core_pump > 0.05 {
                let r_sh = d.r_core + (4.0 + 5.0 * core_pump) * s;
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: r_sh,
                        radiusY: r_sh,
                    },
                    use_brush(
                        brush,
                        col_rgb(d.glow_rgb.0, d.glow_rgb.1, d.glow_rgb.2, (85.0 / 255.0) * core_pump),
                    ),
                    1.6 * s,
                    None,
                );
            }

            // 3. 盘心腔体 + 发光外环
            let core_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: d.r_core,
                radiusY: d.r_core,
            };
            let lit = core_pump.max(0.35);
            let rim_col = lerp_rgb_f(d.glow_rgb, (1.0, 1.0, 1.0), 0.35 * lit);
            let rim_alpha = (170.0 + 80.0 * clamp01(lit)) / 255.0;
            let rim_w = (1.3 + 1.1 * core_pump) * s;

            if hud_mode {
                rt.FillEllipse(&core_ell, use_brush(brush, col_rgb(0.0, 0.0, 0.0, 1.0 / 255.0)));
                rt.DrawEllipse(
                    &core_ell,
                    use_brush(brush, col_rgb(4.0 / 255.0, 8.0 / 255.0, 16.0 / 255.0, 76.0 / 255.0)),
                    rim_w + 2.0 * s,
                    None,
                );
                rt.DrawEllipse(
                    &core_ell,
                    use_brush(
                        brush,
                        col_rgb(rim_col.0, rim_col.1, rim_col.2, (rim_alpha + 25.0 / 255.0).min(1.0)),
                    ),
                    rim_w,
                    None,
                );
            } else {
                rt.FillEllipse(
                    &core_ell,
                    use_brush(brush, col_rgb(10.0 / 255.0, 14.0 / 255.0, 24.0 / 255.0, 248.0 / 255.0)),
                );
                rt.DrawEllipse(
                    &core_ell,
                    use_brush(brush, col_rgb(rim_col.0, rim_col.1, rim_col.2, rim_alpha)),
                    rim_w,
                    None,
                );
            }
        }

        // 4. 盘心核心内容
        if d.role == DiscRole::Audio {
            self.draw_audio_waveform(rt, brush, round_stroke, d, cx, cy, s, hud_mode);
        } else {
            self.draw_motor_rotor(rt, brush, geo_cache, round_stroke, d, cx, cy, s, hud_mode);
        }
    }

    fn draw_audio_waveform(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        round_stroke: Option<&ID2D1StrokeStyle>,
        d: &DiscUnit,
        cx: f32,
        cy: f32,
        s: f32,
        hud_mode: bool,
    ) {
        let span = d.r_core * 0.80;
        let audio_norm = clamp01(d.disp_center_val / d.max_val);
        let audio_vis = (if audio_norm > 0.002 { audio_norm.powf(0.62) } else { 0.0 }).max(d.pump * 0.55);
        let lvl = audio_vis.max(d.pump * 0.82);

        if lvl <= 0.012 {
            let idle_col = lerp_rgb_f(d.glow_rgb, (1.0, 1.0, 1.0), 0.42);
            let a = if hud_mode { 205.0 / 255.0 } else { 195.0 / 255.0 };
            unsafe {
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - span, y: cy },
                    D2D_POINT_2F { x: cx + span, y: cy },
                    use_brush(brush, col_rgb(idle_col.0, idle_col.1, idle_col.2, a)),
                    1.55 * s,
                    round_stroke,
                );
            }
            return;
        }

        const STEPS: usize = 44;
        let amp = d.r_core * (0.03 + 0.55 * lvl);
        let half_bars = d.bar_count / 2;
        let mut pts1 = [D2D_POINT_2F { x: 0.0, y: 0.0 }; STEPS];
        let mut pts2 = [D2D_POINT_2F { x: 0.0, y: 0.0 }; STEPS];

        for i in 0..STEPS {
            let t = i as f32 / (STEPS - 1) as f32;
            let x = (cx - span) + t * (2.0 * span);
            let env = (t * PI).sin().max(0.0).powf(1.35);
            let b_idx = ((t * (half_bars - 1) as f32) as usize).min(half_bars - 1);
            let b_mod = 0.65 + 0.55 * d.bars[b_idx];
            let y1 = (t * PI * 3.6 + d.phase * 1.45).sin() * amp * env * b_mod;
            let y2 = (t * PI * 5.0 - (d.phase * 1.15 - 1.1)).sin() * (amp * 0.60) * env;
            pts1[i] = D2D_POINT_2F { x, y: cy + y1 };
            pts2[i] = D2D_POINT_2F { x, y: cy + y2 };
        }

        let draw_segs = |pts: &[D2D_POINT_2F; STEPS], col, width: f32| unsafe {
            brush.SetColor(&col);
            for w in pts.windows(2) {
                rt.DrawLine(w[0], w[1], brush, width, round_stroke);
            }
        };

        let c_sub = lerp_rgb_f(d.palette_first, d.palette_last, 0.55);
        let c_glow = d.glow_rgb;
        let c_main = lerp_rgb_f(d.glow_rgb, (1.0, 1.0, 1.0), 0.55);

        draw_segs(&pts2, col_rgb(c_sub.0, c_sub.1, c_sub.2, 145.0 / 255.0), 1.55 * s);
        draw_segs(&pts1, col_rgb(c_glow.0, c_glow.1, c_glow.2, 0.22), 5.0 * s);
        draw_segs(&pts1, col_rgb(c_glow.0, c_glow.1, c_glow.2, 0.38), 2.8 * s);
        draw_segs(&pts1, col_rgb(c_main.0, c_main.1, c_main.2, 246.0 / 255.0), 1.85 * s);
    }

    fn draw_motor_rotor(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        geo_cache: &StageGeoCache,
        round_stroke: Option<&ID2D1StrokeStyle>,
        d: &DiscUnit,
        cx: f32,
        cy: f32,
        s: f32,
        hud_mode: bool,
    ) {
        let rpm = clamp01(d.rpm_norm);
        let is_bass = d.role == DiscRole::Bass;

        // 1. 270° 转速底槽弧（静态缓存）+ 活跃进度弧（分段直画，零 PathGeometry 分配）
        let r_arc = d.r_core * 0.87;
        let aw = 1.8 * s;
        let track_col = if hud_mode {
            lerp_rgb_f((56.0 / 255.0, 68.0 / 255.0, 96.0 / 255.0), d.glow_rgb, 0.30)
        } else {
            lerp_rgb_f((32.0 / 255.0, 40.0 / 255.0, 58.0 / 255.0), d.glow_rgb, 0.25)
        };
        unsafe {
            if let Some(arc_geo) = &geo_cache.motor_track_arc {
                rt.SetTransform(&Matrix3x2::translation(cx, cy));
                rt.DrawGeometry(
                    arc_geo,
                    use_brush(
                        brush,
                        col_rgb(
                            track_col.0,
                            track_col.1,
                            track_col.2,
                            if hud_mode { 115.0 / 255.0 } else { 135.0 / 255.0 },
                        ),
                    ),
                    aw,
                    round_stroke,
                );
                rt.SetTransform(&Matrix3x2::identity());
            }

            if rpm > 0.008 {
                let acol = lerp_rgb_f(d.glow_rgb, (1.0, 1.0, 1.0), 0.26 * rpm);
                let aa = if hud_mode {
                    ((175.0 + 80.0 * rpm) / 255.0).min(1.0)
                } else {
                    (155.0 + 95.0 * rpm) / 255.0
                };
                brush.SetColor(&col_rgb(acol.0, acol.1, acol.2, aa));
                let sweep = 270.0 * rpm;
                let segs = ((sweep / 10.0).ceil() as usize).clamp(2, 28);
                let mut prev = {
                    let a = 135.0_f32.to_radians();
                    D2D_POINT_2F { x: cx + r_arc * a.cos(), y: cy + r_arc * a.sin() }
                };
                for k in 1..=segs {
                    let a = (135.0 + sweep * (k as f32 / segs as f32)).to_radians();
                    let cur = D2D_POINT_2F { x: cx + r_arc * a.cos(), y: cy + r_arc * a.sin() };
                    rt.DrawLine(prev, cur, brush, aw, round_stroke);
                    prev = cur;
                }
            }
        }

        // 2. 转子主体（静态缓存扇叶 + GPU 旋转平移矩阵，0 次分配！）
        let mx = cx + d.shake_x * d.r_core;
        let my = cy + d.shake_y * d.r_core;
        let n_blades = if is_bass { 3 } else { 5 };
        let r_hub = d.r_core * 0.22;
        let r_tip = d.r_core * 0.75;

        let base_tint = lerp_rgb_f((28.0 / 255.0, 38.0 / 255.0, 56.0 / 255.0), d.glow_rgb, 0.76);
        let blade_col = lerp_rgb_f(base_tint, d.glow_rgb, 0.25 + 0.75 * rpm);
        let soft_hi = lerp_rgb_f(blade_col, (1.0, 1.0, 1.0), 0.38 + 0.12 * rpm);
        let dot_col = lerp_rgb_f(d.glow_rgb, (1.0, 1.0, 1.0), 0.18 + 0.42 * rpm);
        let blade_alpha = (218.0 + 14.0 * rpm) / 255.0;
        let hi_alpha = (52.0 + 16.0 * rpm) / 255.0;

        let (g_blade, g_inner, g_trail) = if is_bass {
            (
                geo_cache.bass_blade.as_ref(),
                geo_cache.bass_inner.as_ref(),
                geo_cache.bass_trail.as_ref(),
            )
        } else {
            (
                geo_cache.detail_blade.as_ref(),
                geo_cache.detail_inner.as_ref(),
                geo_cache.detail_trail.as_ref(),
            )
        };

        unsafe {
            // 高速模糊环
            if rpm > 0.22 {
                let shutter_k = clamp01((rpm - 0.22) / 0.78);
                let r_blur = (r_hub + r_tip) * 0.56;
                let blur_w = (r_tip - r_hub) * if is_bass { 0.44 } else { 0.52 };
                let blur_a = shutter_k * if is_bass { 28.0 / 255.0 } else { 42.0 / 255.0 };
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: mx, y: my },
                        radiusX: r_blur,
                        radiusY: r_blur,
                    },
                    use_brush(brush, col_rgb(d.glow_rgb.0, d.glow_rgb.1, d.glow_rgb.2, blur_a)),
                    blur_w,
                    None,
                );
            }

            // 双层残影拖尾
            if rpm > 0.08 {
                if let Some(tg) = g_trail {
                    let max_trail = (if is_bass { 0.34 } else { 0.30 }) * (0.30 + 0.70 * rpm);
                    let t_col = lerp_rgb_f(d.palette_first, d.glow_rgb, 0.55);
                    for tl in [2_u32, 1_u32] {
                        let frac = tl as f32 / 2.0;
                        let t_alpha =
                            (1.0 - frac * 0.55) * ((32.0 + (if is_bass { 58.0 } else { 68.0 }) * rpm) / 255.0);
                        let ang_off = -max_trail * frac;
                        brush.SetColor(&col_rgb(t_col.0, t_col.1, t_col.2, t_alpha));
                        for b in 0..n_blades {
                            let ba = d.rotor_angle + (2.0 * PI * (b as f32) / (n_blades as f32)) + ang_off;
                            rt.SetTransform(&rot_trans(ba.cos(), ba.sin(), mx, my));
                            rt.FillGeometry(tg, brush, None);
                        }
                    }
                }
            }

            // 轴心辉光
            rt.SetTransform(&Matrix3x2::identity());
            if rpm > 0.06 {
                let r_glow = r_hub * (1.55 + 0.30 * rpm);
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: mx, y: my },
                        radiusX: r_glow,
                        radiusY: r_glow,
                    },
                    use_brush(brush, col_rgb(d.glow_rgb.0, d.glow_rgb.1, d.glow_rgb.2, (48.0 / 255.0) * rpm)),
                );
            }

            // 扇叶本体 + 高光内瓣
            if let Some(bg) = g_blade {
                brush.SetColor(&col_rgb(blade_col.0, blade_col.1, blade_col.2, blade_alpha));
                for b in 0..n_blades {
                    let ba = d.rotor_angle + (2.0 * PI * (b as f32) / (n_blades as f32));
                    rt.SetTransform(&rot_trans(ba.cos(), ba.sin(), mx, my));
                    rt.FillGeometry(bg, brush, None);
                }
            }
            if let Some(ig) = g_inner {
                brush.SetColor(&col_rgb(soft_hi.0, soft_hi.1, soft_hi.2, hi_alpha));
                for b in 0..n_blades {
                    let ba = d.rotor_angle + (2.0 * PI * (b as f32) / (n_blades as f32));
                    rt.SetTransform(&rot_trans(ba.cos(), ba.sin(), mx, my));
                    rt.FillGeometry(ig, brush, None);
                }
            }

            // 中心轴帽 + 亮核
            rt.SetTransform(&Matrix3x2::identity());
            let hub_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: mx, y: my },
                radiusX: r_hub,
                radiusY: r_hub,
            };
            let dot_ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: mx, y: my },
                radiusX: r_hub * 0.46,
                radiusY: r_hub * 0.46,
            };
            rt.FillEllipse(&hub_ell, use_brush(brush, col_rgb(16.0 / 255.0, 22.0 / 255.0, 36.0 / 255.0, 235.0 / 255.0)));
            rt.DrawEllipse(&hub_ell, use_brush(brush, col_rgb(soft_hi.0, soft_hi.1, soft_hi.2, (205.0 + 20.0 * rpm) / 255.0)), 1.5 * s, None);
            rt.FillEllipse(&dot_ell, use_brush(brush, col_rgb(dot_col.0, dot_col.1, dot_col.2, (228.0 + 14.0 * rpm) / 255.0)));
        }
    }
}
