//! CatController 的步态与落爪算法。地面坐标不随身体移动和旋转，便于保持支撑爪不打滑。
use crate::chase::Chase;
use crate::rig::{Clip, Frame, Point};
use std::f32::consts::PI;

#[derive(Default)]
pub struct Gait {
    feet: [Foot; 4],
    initialized: bool,
    /// 基于行进速度的步幅、腾空目标高度和高速释放支撑爪的权重。
    stride: f32,
    airborne: f32,
    release: f32,
    lift: f32,
}

#[derive(Default)]
struct Foot {
    /// 上一帧实际落足点、锁定偏移及额外抬爪高度，XYZ 均使用地面单位。
    position: Point,
    offset: Point,
    down: bool,
    step: Option<Step>,
}

struct Step {
    start: Point,
    target: Point,
    progress: f32,
    duration: f32,
    height: f32,
}

/// 用平滑曲线衔接支撑到腾空之间的运动。
fn smooth(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl Gait {
    /// 从 24 个候选相位中找出最接近上一帧四爪落点的姿态，避免走跑切换时换错脚。
    pub fn match_phase(&self, clip: Clip, chase: &Chase) -> f32 {
        if !self.initialized {
            return 0.;
        }
        let (x, z) = chase.foot_origin();
        let (sin, cos) = chase.yaw.sin_cos();
        let mut best = (f32::INFINITY, 0.);
        for i in 0..24 {
            let phase = i as f32 / 24.;
            let frame = clip.frame(phase);
            let mut error = 0.;
            for (foot, paw) in self.feet.iter().zip(frame.paws) {
                let p = foot.position;
                let forward = (p.0 - x) * sin + (p.2 - z) * cos;
                error += (forward - paw.2).powi(2) + 2. * (p.1 - paw.1).powi(2);
            }
            if error < best.0 {
                best = (error, phase);
            }
        }
        best.1
    }

    /// 返回每秒循环数，倒走时为负。奔跑时延长腾空、加快着地，并根据朝向放大步幅。
    pub fn rate(&mut self, clip: Clip, phase: f32, chase: &Chase) -> f32 {
        // 1. 朝向屏幕纵深时允许更大的步幅，补偿透视缩短。
        let running = clip == Clip::Run;
        let (length, ease, limit) = if running {
            (112., 2.7, 3.75 * 1.02)
        } else {
            (44., 2.3, 3.0 * 1.02)
        };
        self.stride =
            (chase.speed() / (length * ease)).clamp(1., 1.32 + 0.48 * chase.yaw.cos().powi(4));
        let mut rate = chase.forward() / (length * self.stride);
        let ratio = rate.abs() / limit;
        self.release = if running { smooth(1., 1.25, ratio) } else { 0. };
        self.airborne = 0.;
        // 2. 原版以 72 个采样点判定四爪离地，两个腾空区间的起止由跑步动作决定。
        if self.release > 0. {
            let frame = (phase.rem_euclid(1.) * 72.).floor();
            let air = match frame as u32 {
                26..=29 => Some((frame - 26. + 0.5) / 4.),
                57..=70 => Some((frame - 57. + 0.5) / 14.),
                _ => None,
            };
            let mix = smooth(1., 2., ratio);
            rate = rate.signum()
                * if let Some(t) = air {
                    self.airborne = (PI * t).sin() * 9. * smooth(1., 2.4, ratio);
                    limit + (2.35 - limit) * mix
                } else {
                    limit * (1. + 0.25 * mix)
                };
        } else {
            rate = rate.clamp(-limit, limit);
        }
        if running && rate.abs() < 1.35 && rate >= -0.3 {
            rate = 1.35;
        }
        rate
    }

    /// 以各腿循环中点为轴拉长前后行程，保持站位不漂移。中点来自原始 72 点采样。
    pub fn stretch(&self, frame: &mut Frame, clip: Clip) {
        let mids = match clip {
            Clip::Walk => [17.01576, 17.01576, -16.98424, -16.98424],
            Clip::Run => [22.003044, 21.991396, -16.007519, -16.006437],
            _ => return,
        };
        if self.stride > 1. {
            for (paw, mid) in frame.paws.iter_mut().zip(mids) {
                paw.2 = mid + (paw.2 - mid) * self.stride;
            }
        }
    }

    /// 在关节混合后锁定支撑爪，每对肢体轮流补步。仅作用于本次绘制副本。
    pub fn plant(
        &mut self,
        frame: &mut Frame,
        chase: &Chase,
        clip: Clip,
        dt: f32,
        active: [bool; 2],
        wake_lift: f32,
    ) {
        // 1. 快速转向、奔跑和起身的离地高度叠加，影子随高度收缩。
        let locomotion = matches!(clip, Clip::Idle | Clip::Walk | Clip::Run);
        let turning = chase.angular_speed().abs();
        let target = if clip == Clip::Run { self.airborne } else { 0. };
        self.lift += (target - self.lift) * (1. - (-dt / 0.03).exp());
        let lift = self.lift
            + wake_lift
            + if locomotion {
                4.5 * smooth(9., 15., turning)
            } else {
                0.
            };
        frame.root.1 += lift;
        frame.shadow[0] *= 1. - 0.015 * lift;
        frame.shadow[1] *= 1. - 0.012 * lift;
        let flying = lift > 1.2 || !(locomotion || matches!(clip, Clip::Sit | Clip::Loading));
        let (x, z) = chase.foot_origin();
        let (x, z) = (x + frame.root.0, z + frame.root.2);
        let (sin, cos) = (chase.yaw + frame.yaw).sin_cos();
        let velocity = chase.velocity();
        let speed = velocity.0.hypot(velocity.1 * 0.5440224) + turning * 20.;
        let duration = (0.17 - speed * 0.0002).clamp(0.09, 0.17);

        // 2. 在地面空间固定支撑脚。腾空、拍击和抓球的爪子逐渐释放锁定。
        let mut stepping = self.feet.iter().filter(|f| f.step.is_some()).count();
        // 补步从上一帧实际支撑点起步，避免高速跑动时多滑出一帧。
        let previous = self.feet.each_ref().map(|f| f.position);
        let mut errors = [(0., 0usize); 4];
        for (i, foot) in self.feet.iter_mut().enumerate() {
            let paw = frame.paws[i];
            let base = Point(
                x + paw.0 * cos + paw.2 * sin,
                paw.1,
                z - paw.0 * sin + paw.2 * cos,
            );
            if !self.initialized {
                foot.position = base;
                foot.down = true;
            }
            let engaged = i < 2 && active[i];
            if flying || paw.1 > 0.9 || engaged {
                foot.step = None;
                foot.down = false;
                let seconds = if engaged {
                    0.03
                } else if flying {
                    0.05
                } else {
                    0.04
                };
                foot.offset = Point::default().mix(foot.offset, (-dt / seconds).exp());
            } else if let Some(step) = &mut foot.step {
                let (offset, curl) = step.advance(dt, base, velocity);
                foot.offset = offset;
                frame.curl[i] = frame.curl[i].max(curl);
                if step.progress >= 1. {
                    foot.step = None;
                    foot.down = true;
                    foot.offset.1 = 0.;
                }
            } else {
                if foot.down {
                    foot.offset.0 = foot.position.0 - base.0;
                    foot.offset.2 = foot.position.2 - base.2;
                }
                foot.down = true;
                foot.offset.1 *= (-dt / 0.03).exp();
                if self.release > 0. && clip == Clip::Run {
                    let release = (-dt / 0.05 * self.release).exp();
                    foot.offset.0 *= release;
                    foot.offset.2 *= release;
                }
                errors[i] = (foot.offset.0.hypot(foot.offset.2 * 0.5440224), i);
            }
            foot.position = base.along(foot.offset, 1.);
            frame.paws[i] = Point(
                paw.0 + foot.offset.0 * cos - foot.offset.2 * sin,
                foot.position.1,
                paw.2 + foot.offset.0 * sin + foot.offset.2 * cos,
            );
        }
        self.initialized = true;

        // 3. 优先补偿偏差最大的腿，正常情况下最多两只同时抬起，过度伸展时立即跟上。
        let settle =
            chase.speed() < 14. && turning < 0.6 && !matches!(clip, Clip::Walk | Clip::Run);
        let threshold = if settle { 2.2 } else { 9. };
        let limit = if clip == Clip::Run { 17. * 1.4 } else { 17. };
        errors.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (distance, i) in errors {
            let urgent = distance > limit;
            if urgent || (distance > threshold && stepping < 2 && self.feet[i ^ 1].step.is_none()) {
                let f = &mut self.feet[i];
                f.step = Some(Step {
                    start: previous[i],
                    target: f.position,
                    progress: 0.,
                    duration: if urgent { duration * 0.75 } else { duration },
                    height: (3. + distance * 0.35).clamp(3., 9.),
                });
                stepping += 1;
            }
        }
    }

    /// 拍击和抓球在补步之后单独修正前爪，下一帧要从修正后的实际位置开始衔接。
    pub fn adjust_front(&mut self, frame: &Frame, chase: &Chase) {
        let (x, z) = chase.foot_origin();
        let (sin, cos) = (chase.yaw + frame.yaw).sin_cos();
        for (f, p) in self.feet[..2].iter_mut().zip(frame.paws) {
            f.position = Point(
                x + frame.root.0 + p.0 * cos + p.2 * sin,
                p.1,
                z + frame.root.2 - p.0 * sin + p.2 * cos,
            );
        }
    }
}

impl Step {
    /// 前半步预判身体位移，后半步锁住落地点，返回朝向无关的地面偏移和收爪权重。
    fn advance(&mut self, dt: f32, base: Point, velocity: (f32, f32)) -> (Point, f32) {
        self.progress = (self.progress + dt / self.duration).min(1.);
        let target = Point(
            base.0 + (velocity.0 * self.duration * 0.6).clamp(-14., 14.),
            0.,
            base.2 + (velocity.1 * self.duration * 0.6).clamp(-14., 14.),
        );
        self.target = self
            .target
            .mix(target, 1. - smooth(0.35, 0.7, self.progress));
        let point = self.start.mix(self.target, smooth(0., 1., self.progress));
        let arch = (PI * self.progress).sin();
        (
            Point(point.0 - base.0, self.height * arch, point.2 - base.2),
            0.5 * arch,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_paws_stay_on_ground_until_stride_is_needed() {
        let mut feet = Gait::default();
        let mut chase = Chase::new(100., 100., 1.);
        chase.yaw = 0.;
        let mut pose = Clip::Idle.frame(0.);
        let dt = 1. / 60.;
        feet.plant(&mut pose, &chase, Clip::Idle, dt, [false; 2], 0.);
        let planted = pose.paws;
        // 身体前倾时爪子固定在地面，偏移超过收步阈值后每对只抬一只。
        pose.root.2 += 5.;
        feet.plant(&mut pose, &chase, Clip::Idle, dt, [false; 2], 0.);
        for (paw, start) in pose.paws.into_iter().zip(planted) {
            assert!((paw.2 + 5. - start.2).abs() < 0.001);
        }
        for pair in feet.feet.chunks_exact(2) {
            assert_eq!(pair.iter().filter(|f| f.step.is_some()).count(), 1);
        }
    }
}
