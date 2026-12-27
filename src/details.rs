//! 叠加短时表情和局部惯性，不改动步态、动作时钟和支撑爪。
use crate::chase::Chase;
use crate::rig::{Clip, Frame, smooth};

/// 单只“雷达耳”独立转动听声音的持续时间（秒）。
const RADAR_DUR: f32 = 0.92;
/// 猫式“慢眨眼（Cat Kiss）”持续时间（秒）。
const SLOW_BLINK_DUR: f32 = 0.86;

/// 在 `[lo, hi]` 区间内均匀随机取一个浮点值。
fn roll_range(salt: u8, lo: f32, hi: f32) -> f32 {
    use std::hash::{BuildHasher, RandomState};
    let u = (RandomState::new().hash_one(salt) % 1001) as f32 / 1000.0;
    lo + (hi - lo) * u
}

/// 按给定百分比概率随机掷签。
fn roll_pct(salt: u8, pct: u64) -> bool {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(salt) % 100 < pct
}

/// 在 `0..n` 中随机挑选索引。
fn roll_usize(salt: u8, n: usize) -> usize {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(salt) as usize) % n
}

pub struct Details {
    /// 清醒时耳朵和尾尖的局部时钟，单位秒。
    /// 每 12 秒回绕，避免长时间运行损失精度。
    clock: f32,
    /// 距上次眨眼的秒数与本轮随机等待间隔。
    /// 原动作自带的眨眼也会清零。
    blink: f32,
    blink_gap: f32,
    /// 下一次是否紧跟一次短间隔双连眨。
    double_blink: bool,
    /// 慢眨眼（Cat Kiss）已播秒数、静坐累计等待与本轮随机间隔。
    slow_blink: Option<f32>,
    slow_blink_wait: f32,
    slow_blink_gap: f32,
    /// 统一呼吸相位（弧度）与奔跑后喘气加深权重（0..=1）。
    breath_phase: f32,
    breath_boost: f32,
    /// 目标运动引起的兴奋程度。
    /// 范围 0 到 1，越大瞳孔越圆。
    alert: f32,
    /// 注意力偏向左右的权重。
    /// 负值朝右耳，正值朝左耳。
    attention: f32,
    /// 低通滤波后的转向强度。
    /// 范围 -1 到 1，转向结束后逐渐释放尾尖弯曲。
    turn: f32,
    /// 单只雷达耳状态：Some((ear_idx 0/1, 已播秒数))。
    radar: Option<(usize, f32)>,
    /// 坐姿安静等待下一次雷达耳的累计秒数与本轮随机间隔。
    radar_wait: f32,
    radar_gap: f32,
}

impl Default for Details {
    fn default() -> Self {
        Self {
            clock: 0.,
            blink: 0.,
            blink_gap: 2.35,
            double_blink: false,
            slow_blink: None,
            slow_blink_wait: 0.,
            slow_blink_gap: 6.6,
            breath_phase: 0.,
            breath_boost: 0.,
            alert: 0.,
            attention: 0.,
            turn: 0.,
            radar: None,
            radar_wait: 0.,
            radar_gap: 5.2,
        }
    }
}

impl Details {
    /// 触发一次单耳“雷达耳”独立转动（随机选左右耳），若当前已在转动中则忽略。
    pub fn trigger_radar_ear(&mut self) {
        if self.radar.is_none() {
            self.radar = Some((roll_usize(5, 2), 0.));
            self.radar_wait = 0.;
            self.radar_gap = roll_range(9, 4.8, 9.0);
        }
    }

    /// @return 单耳雷达耳是否正在转动中
    pub fn radar_active(&self) -> bool {
        self.radar.is_some()
    }

    /// 设置奔跑急停后的喘息加深权重（0..=1）。
    /// @param boost 喘气加深权重
    pub fn set_breath_boost(&mut self, boost: f32) {
        self.breath_boost = boost.clamp(0., 1.);
    }

    /// 触发一次猫式“慢眨眼（Cat Kiss）”，若已在播放则忽略。
    pub fn trigger_slow_blink(&mut self) {
        if self.slow_blink.is_none() {
            self.slow_blink = Some(0.);
            self.slow_blink_wait = 0.;
            self.blink = 0.;
            self.double_blink = false;
            self.slow_blink_gap = roll_range(11, 6.0, 9.5);
        }
    }

    /// @return 猫式慢眨眼是否正在播放中
    pub fn slow_blink_active(&self) -> bool {
        self.slow_blink.is_some()
    }

    /// 仅对当前绘制帧追加细节，保留特殊动作自带的表情。
    /// @param p 完成躯干和落爪修正的局部姿态
    /// @param chase 本帧追赶状态
    /// @param clip 底层动作
    /// @param dt 帧间隔，单位秒
    /// @param enabled 允许叠加细节时为真
    pub fn apply(&mut self, p: &mut Frame, chase: &Chase, clip: Clip, dt: f32, enabled: bool) {
        if !enabled || !matches!(clip, Clip::Idle | Clip::Sit | Clip::Walk | Clip::Run) {
            *self = Self::default();
            return;
        }

        // 1. 指针突然加速时瞳孔迅速放大，停下后慢慢缩回。
        self.clock = (self.clock + dt) % 12.;
        let (vx, vz) = chase.look_velocity();
        let speed = vx.hypot(vz * crate::rig::SIN);
        let target = smooth(speed / 300.);
        let tau = if target > self.alert { 0.08 } else { 0.55 };
        self.alert += (target - self.alert) * (1. - (-dt / tau).exp());
        p.pupil = p.pupil.max(0.15 + 0.85 * self.alert);

        // 2. 安静坐/站时偶发猫式“慢眨眼（Cat Kiss）”，否则走非等间隔快闭慢开眨眼。
        if !matches!(clip, Clip::Idle | Clip::Sit) || self.alert >= 0.18 {
            self.slow_blink = None;
            self.slow_blink_wait = 0.;
        } else if self.slow_blink.is_none()
            && self.alert < 0.08
            && p.face[0] >= 0.85
            && p.face[1] <= 0.1
        {
            self.slow_blink_wait += dt;
            if self.slow_blink_wait >= self.slow_blink_gap {
                self.trigger_slow_blink();
            }
        }
        if let Some(elapsed) = &mut self.slow_blink {
            *elapsed += dt;
            let t = *elapsed;
            if t >= SLOW_BLINK_DUR {
                self.slow_blink = None;
            } else {
                let w = smooth(t / 0.24) * (1. - smooth((t - 0.58) / 0.28));
                p.face[0] *= 1. - 0.94 * w;
                p.face[1] = p.face[1].max(0.78 * w);
                p.angles.1 += 0.08 * w;
                self.blink = 0.;
                self.double_blink = false;
            }
        } else {
            if p.face[0] < 0.85 || p.face[1] > 0.1 {
                self.blink = 0.;
                self.double_blink = false;
            } else {
                self.blink += dt;
                let gap = if self.double_blink {
                    0.18
                } else {
                    self.blink_gap
                };
                let t = self.blink - gap;
                if t > 0. {
                    p.face[0] *= 1. - smooth(t / 0.065) * (1. - smooth((t - 0.09) / 0.135));
                    if t > 0.225 {
                        self.blink = 0.;
                        if self.double_blink {
                            self.double_blink = false;
                            self.blink_gap = roll_range(2, 1.8, 4.6);
                        } else {
                            self.double_blink = roll_pct(3, 30);
                            if !self.double_blink {
                                self.blink_gap = roll_range(2, 1.8, 4.6);
                            }
                        }
                    }
                }
            }
        }

        // 3. 靠近目标一侧的耳朵先转向，左右耳在不同时间短促抖动。
        let (sin, cos) = chase.yaw.sin_cos();
        let side = ((vx * cos - vz * sin) / 320.).clamp(-1., 1.);
        self.attention += (side - self.attention) * (1. - (-dt / 0.075).exp());
        for (i, (sign, start)) in [(1., 0.6), (-1., 2.1)].into_iter().enumerate() {
            let t = (self.clock % 3.6 - start) / 0.28;
            let flick = smooth(t / 0.3) * (1. - smooth((t - 0.3) / 0.7));
            p.ears[2 * i] += 0.34 * flick - 0.18 * sign * self.attention;
            p.ears[2 * i + 1] += 0.48 * flick + 0.30 * sign * self.attention;
        }
        // 3b. 单只“雷达耳”独立向侧后方转动听画外音，另一只耳朵保持稳定。
        if clip == Clip::Sit && self.alert < 0.15 && self.radar.is_none() {
            self.radar_wait += dt;
            if self.radar_wait >= self.radar_gap {
                self.trigger_radar_ear();
            }
        } else if clip != Clip::Sit {
            self.radar_wait = 0.;
        }
        if let Some((ear, elapsed)) = &mut self.radar {
            *elapsed += dt;
            let t = *elapsed;
            if t >= RADAR_DUR {
                self.radar = None;
            } else {
                let w = smooth(t / 0.16) * (1. - smooth((t - 0.68) / 0.24));
                let twitch = 0.10
                    * ((t - 0.30).max(0.) * 22.).sin()
                    * smooth((t - 0.28) / 0.10)
                    * (1. - smooth((t - 0.56) / 0.12));
                p.ears[2 * *ear] -= (0.46 + twitch) * w;
                p.ears[2 * *ear + 1] += (0.72 + twitch) * w;
            }
        }

        // 4. 尾根沿用原动作，尾尖在转弯时滞后，松弛时明显侧摆。
        let turn = (chase.angular_speed() / 9.).clamp(-1., 1.);
        self.turn += (turn - self.turn) * (1. - (-dt / 0.16).exp());
        let phase = self.clock * std::f32::consts::TAU / 3.;
        p.tail[3] += 0.38 * phase.sin() * (1. - self.alert) - 0.78 * self.turn;
        p.tail[2] += 0.14 * (phase * 0.5).cos() * (1. - self.alert);

        // 5. 统一静止/坐姿呼吸相位（平时轻柔，刚跑完步略深略快），避免多处叠加产生拍频。
        self.breath_phase = (self.breath_phase
            + dt * std::f32::consts::TAU * (0.36 + 0.42 * self.breath_boost))
            % std::f32::consts::TAU;
        if matches!(clip, Clip::Idle | Clip::Sit) {
            let calm = (1. - self.alert).max(0.35 * self.breath_boost);
            let amp = 1.0 + 1.15 * self.breath_boost;
            let breath = self.breath_phase.sin() * calm * amp;
            p.chest.1 += 1.45 * breath;
            p.head.1 += 0.65 * breath;
            p.pelvis.1 += 0.30 * breath;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_react_to_pointer_and_leave_special_actions_alone() {
        let mut chase = Chase::new(320., 200., 0.78);
        let mut details = Details::default();
        let dt = 1. / 60.;
        let base = Clip::Walk.frame(0.5);
        let mut blink = false;
        let mut twitch = false;
        for _ in 0..240 {
            let mut p = base;
            details.apply(&mut p, &chase, Clip::Walk, dt, true);
            blink |= p.face[0] < 0.05;
            twitch |= p.ears[1] - p.ears[3] > 0.2;
        }
        assert!(blink && twitch);
        // 连续跑多轮，验证非等间隔眨眼和双连眨都能正常推进且不会卡死。
        let mut blink_edges = Vec::new();
        let mut was_closed = false;
        for frame in 0..900 {
            let mut p = base;
            details.apply(&mut p, &chase, Clip::Walk, dt, true);
            let closed = p.face[0] < 0.2;
            if closed && !was_closed {
                blink_edges.push(frame);
            }
            was_closed = closed;
        }
        assert!(blink_edges.len() >= 3, "expected multiple blinks: {blink_edges:?}");
        let gaps: Vec<i32> = blink_edges.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(
            gaps.windows(2).any(|w| (w[0] - w[1]).abs() > 5),
            "blink intervals should vary naturally: {gaps:?}"
        );

        let mut p = base;
        for i in 0..12 {
            let now = i as f64 / 60.;
            chase.moved(320. + 10. * i as f32, 200., now);
            chase.advance(dt, now, 1600., 900., 0.78, false);
            p = base;
            details.apply(&mut p, &chase, Clip::Run, dt, true);
        }
        assert!(p.solve().pupil > 0.8);
        assert!((p.tail[3] - base.tail[3]).abs() > 0.05);

        for (clip, enabled) in [(Clip::Spin, true), (Clip::Walk, false)] {
            let mut pose = clip.frame(0.5);
            let before = pose.channels();
            details.apply(&mut pose, &chase, clip, dt, enabled);
            assert_eq!(pose.channels(), before);
            assert_eq!(pose.pupil, 0.);
        }
    }

    #[test]
    fn radar_ear_swivels_single_ear_and_settles() {
        let chase = Chase::new(320., 200., 0.78);
        let mut details = Details::default();
        let base = Clip::Sit.frame(0.2);
        let dt = 1. / 60.;
        details.trigger_radar_ear();
        assert!(details.radar_active());
        let mut max_diff = 0.0_f32;
        for _ in 0..80 {
            let mut p = base;
            details.apply(&mut p, &chase, Clip::Sit, dt, true);
            let d0 = (p.ears[1] - base.ears[1]).abs();
            let d1 = (p.ears[3] - base.ears[3]).abs();
            max_diff = max_diff.max((d0 - d1).abs());
        }
        assert!(
            max_diff > 0.35,
            "radar ear should move one ear independently: max_diff={max_diff:.3}"
        );
        assert!(!details.radar_active(), "radar ear should finish and settle");

        // 坐姿长时间安静后也会自发触发一次单耳雷达耳。
        let mut spontaneous = false;
        for _ in 0..600 {
            let mut p = base;
            details.apply(&mut p, &chase, Clip::Sit, dt, true);
            spontaneous |= details.radar_active();
        }
        assert!(
            spontaneous,
            "spontaneous radar ear should trigger while sitting quietly"
        );
    }

    #[test]
    fn slow_blink_and_unified_breath_work() {
        let chase = Chase::new(320., 200., 0.78);
        let base = Clip::Sit.frame(0.2);
        let dt = 1. / 60.;

        // 1. 安静坐姿自发触发猫式慢眨眼：慢闭眼 + 弯眼笑意 + 微点头，随后自然睁开。
        let mut details = Details::default();
        let mut saw_slow = false;
        let mut min_open = 1.0_f32;
        let mut max_happy = 0.0_f32;
        let mut max_nod = base.angles.1;
        for _ in 0..600 {
            let mut p = base;
            details.apply(&mut p, &chase, Clip::Sit, dt, true);
            if details.slow_blink_active() {
                saw_slow = true;
                min_open = min_open.min(p.face[0]);
                max_happy = max_happy.max(p.face[1]);
                max_nod = max_nod.max(p.angles.1);
            }
        }
        assert!(
            saw_slow && min_open < 0.15 && max_happy > 0.65 && max_nod > base.angles.1,
            "expected spontaneous slow blink: saw={saw_slow} min_open={min_open:.2} max_happy={max_happy:.2} max_nod={max_nod:.3}"
        );
        assert!(!details.slow_blink_active(), "slow blink should finish and settle");

        // 2. 跑后喘气权重应明显加深统一呼吸的胸腔起伏幅度。
        let mut calm_d = Details::default();
        let mut boost_d = Details::default();
        boost_d.set_breath_boost(1.0);
        let mut calm_amp = 0.0_f32;
        let mut boost_amp = 0.0_f32;
        for _ in 0..180 {
            let mut pc = base;
            calm_d.apply(&mut pc, &chase, Clip::Sit, dt, true);
            calm_amp = calm_amp.max((pc.chest.1 - base.chest.1).abs());
            let mut pb = base;
            boost_d.apply(&mut pb, &chase, Clip::Sit, dt, true);
            boost_amp = boost_amp.max((pb.chest.1 - base.chest.1).abs());
        }
        assert!(
            boost_amp > calm_amp * 1.7,
            "boosted breath should be visibly deeper: boost={boost_amp:.2} calm={calm_amp:.2}"
        );
    }
}
