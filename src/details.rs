//! 叠加短时表情和局部惯性，不改动步态、动作时钟和支撑爪。
use crate::chase::Chase;
use crate::rig::{Clip, Frame, smooth};

#[derive(Default)]
pub struct Details {
    /// 清醒时耳朵和尾尖的局部时钟，单位秒。
    /// 每 12 秒回绕，避免长时间运行损失精度。
    clock: f32,
    /// 距上次眨眼的秒数。
    /// 原动作自带的眨眼也会清零。
    blink: f32,
    /// 目标运动引起的兴奋程度。
    /// 范围 0 到 1，越大瞳孔越圆。
    alert: f32,
    /// 注意力偏向左右的权重。
    /// 负值朝右耳，正值朝左耳。
    attention: f32,
    /// 低通滤波后的转向强度。
    /// 范围 -1 到 1，转向结束后逐渐释放尾尖弯曲。
    turn: f32,
}

impl Details {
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

        // 2. 走跑时补充快闭慢开的眨眼，避开基础动作已有的闭眼帧。
        if p.face[0] < 0.85 || p.face[1] > 0.1 {
            self.blink = 0.;
        } else {
            self.blink += dt;
            let t = self.blink - 2.6;
            if t > 0. {
                p.face[0] *= 1. - smooth(t / 0.065) * (1. - smooth((t - 0.09) / 0.135));
                if t > 0.225 {
                    self.blink = 0.;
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

        // 4. 尾根沿用原动作，尾尖在转弯时滞后，松弛时明显侧摆。
        let turn = (chase.angular_speed() / 9.).clamp(-1., 1.);
        self.turn += (turn - self.turn) * (1. - (-dt / 0.16).exp());
        let phase = self.clock * std::f32::consts::TAU / 3.;
        p.tail[3] += 0.38 * phase.sin() * (1. - self.alert) - 0.78 * self.turn;
        p.tail[2] += 0.14 * (phase * 0.5).cos() * (1. - self.alert);

        // 5. 静止和坐姿时叠加柔和的呼吸起伏，不影响走跑姿态。
        if matches!(clip, Clip::Idle | Clip::Sit) {
            let breath = (self.clock * std::f32::consts::TAU / 2.2).sin() * (1. - self.alert);
            p.chest.1 += 1.6 * breath;
            p.head.1 += 0.9 * breath;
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
}
