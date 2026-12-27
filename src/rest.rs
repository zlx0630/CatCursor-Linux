//! 坐稳后随机整理毛发或伸懒腰，收爪后继续原来的趴下和睡眠流程。
use crate::rig::{Frame, Point, smooth};
use std::f32::consts::TAU;
use std::hash::{BuildHasher, RandomState};

/// 从进入坐姿算起，包含落座、动作及收势的总秒数。
/// 只延长当前这次坐姿，不会重新启动入睡计时。
const END: f32 = 2.4;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Action {
    #[default]
    Quiet,
    Lick,
    Wash,
    Stretch,
    Cello,
}

#[derive(Default)]
pub struct Rest {
    /// 坐下时只抽选一次动作，安静休息也占一次机会。
    /// 通过动作类型区分舔爪、洗脸及伸懒腰的不同节奏。
    action: Action,
    /// 本次保持坐姿的秒数。
    /// 中断后归零，下次坐下时重新选择动作。
    elapsed: f32,
}

impl Rest {
    /// 只在保持坐姿期间推进待机动作。
    /// @param sitting 本帧是否允许在坐姿中活动
    /// @param dt 本帧经过的秒数
    /// @return 是否要等当前动作完成后再趴下
    pub fn update(&mut self, sitting: bool, dt: f32) -> bool {
        // 1. 收到新输入时，待机动作立即让位，避免下次坐下时从半途继续。
        if !sitting {
            *self = Self::default();
            return false;
        }
        // 2. 使用标准库的随机种子按 45% 概率抽取理毛或伸懒腰，其余 55% 直接安静准备睡觉。
        if self.elapsed == 0. {
            self.action = match RandomState::new().hash_one(0u8) % 20 {
                0..=1 => Action::Lick,
                2..=3 => Action::Wash,
                4..=6 => Action::Stretch,
                7..=8 => Action::Cello,
                _ => Action::Quiet,
            };
        }
        self.elapsed += dt;
        self.action != Action::Quiet && self.elapsed < END
    }

    /// 在求解膝关节之前改变坐姿，将爪尖和嘴部对齐。
    /// @param p 当前帧的局部骨架
    pub fn apply(&self, p: &mut Frame) {
        // 1. 落座过渡结束后起势，两端都回到原坐姿，避免切到趴下时跳帧。
        if self.action == Action::Quiet || self.elapsed <= 0.36 || self.elapsed >= END {
            return;
        }
        let w = smooth((self.elapsed - 0.36) / 0.38) * smooth((END - self.elapsed) / 0.36);
        let t = ((self.elapsed - 0.74) / 1.2).clamp(0., 1.);
        p.face[0] *= 1. - w;
        p.face[1] = w * 0.9;
        p.tail[3] += 0.24 * w * (TAU * t).sin();

        // 2. 重心移向支撑爪；伸懒腰时双肩下压，前爪先离地再落到身前。
        match self.action {
            Action::Lick => {
                let lick = 0.5 - 0.5 * (TAU * 3. * t).cos();
                p.chest.0 -= 2. * w;
                p.head = p.head.mix(Point(1., 53. - 4. * lick, 13.), w);
                p.angles = p.angles.mix(Point(0.48, 0.06 + 0.16 * lick, -0.12), w);
                p.paws[0] = p.paws[0].mix(Point(12., 27. + 4.5 * lick, 28.), w);
                p.curl[0] = 0.42 * w;
                p.face[10] = 0.95 * w * lick;
            }
            Action::Wash => {
                let (s, c) = (TAU * 2. * t).sin_cos();
                let up = (1. - c) * 0.5;
                p.chest.0 -= 2. * w;
                p.head = p.head.mix(Point(0., 52. - 4. * up, 12.), w);
                p.angles = p.angles.mix(Point(0.24, 0.15, -0.25 * up), w);
                p.paws[0] = p.paws[0].mix(Point(13. + 10. * s, 27. + 24. * up, 29. - 6. * up), w);
                p.curl[0] = 0.25 * w;
                p.ears[1] += 0.42 * up * w;
            }
            Action::Stretch => {
                let reach = (TAU * 0.5 * t).sin();
                p.pelvis = p.pelvis.mix(Point(0., 33. + 4. * reach, -8.), w);
                p.chest = p.chest.mix(Point(0., 12. - 4. * reach, 17.), w);
                p.head = p.head.mix(Point(0., 33. - 5. * reach, 30.), w);
                p.angles = p.angles.mix(Point(0.1, -0.22, 0.), w);
                p.tail[0] += 1.15 * w;
                p.tail[2] += 1.40 * w;
                p.tail[1] *= 1. - 0.85 * w;
                p.tail[3] *= 1. - 0.85 * w;
                // 先收后爪支撑身体，再向前探爪；起身时按相反次序收回。
                for (i, paw) in p.paws.iter_mut().enumerate() {
                    let side = if i % 2 == 0 { 1. } else { -1. };
                    let (target, step) = if i < 2 {
                        (Point(10. * side, 0., 43.), smooth(2. * w - 1.))
                    } else {
                        (Point(11. * side, 0., -9.), smooth(2. * w))
                    };
                    *paw = paw.mix(target, step);
                    paw.1 += 16. * step * (1. - step);
                }
            }
            Action::Cello => {
                let lick = 0.5 - 0.5 * (TAU * 3. * t).cos();
                p.pelvis_roll -= 0.24 * w;
                p.pelvis.0 -= 2.0 * w;
                p.chest.0 -= 2.5 * w;
                p.head = p.head.mix(Point(4.5, 44. - 3. * lick, 14.), w);
                p.angles = p.angles.mix(Point(0.45, 0.28 + 0.14 * lick, -0.22), w);
                p.paws[2] = p.paws[2].mix(Point(15., 66. + 3. * lick, 6.), w);
                p.curl[2] = 0.08 * w;
                p.face[10] = 0.92 * w * lick;
            }
            Action::Quiet => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Clip;

    #[test]
    fn activities_return_to_sitting_and_allow_sleep() {
        let base = Clip::Sit.frame(0.2);
        for action in [
            Action::Lick,
            Action::Wash,
            Action::Stretch,
            Action::Cello,
            Action::Quiet,
        ] {
            let mut rest = Rest {
                action,
                elapsed: 0.36,
            };
            let mut peak = 0_f32;
            for _ in 0..75 {
                let wait = rest.update(true, 1. / 30.);
                let mut p = base;
                rest.apply(&mut p);
                if !wait {
                    assert_eq!(base.channels(), p.channels());
                }
                assert!(p.paws.iter().any(|paw| paw.1 == 0.));
                peak = peak.max(match action {
                    Action::Lick => p.face[10],
                    Action::Wash => p.paws[0].1,
                    Action::Stretch => p.pelvis.1 - p.chest.1,
                    Action::Cello => p.paws[2].1,
                    Action::Quiet => 0.,
                });
            }
            assert!(!rest.update(true, 0.01));
            match action {
                Action::Lick => assert!(peak > 0.75),
                Action::Wash => assert!(peak > 47.),
                Action::Stretch => assert!(peak > 19.),
                Action::Cello => assert!(peak > 58.),
                Action::Quiet => assert_eq!(peak, 0.),
            }
        }
    }

    #[test]
    fn interruption_clears_mid_action_pose() {
        let mut rest = Rest {
            action: Action::Wash,
            elapsed: 1.,
        };
        assert!(!rest.update(false, 0.01));
        let mut p = Clip::Walk.frame(0.5);
        let before = p.channels();
        rest.apply(&mut p);
        assert_eq!(p.channels(), before);
    }
}
