//! 慢移后停住会引起捕猎。起跳后固定落点，只用真实指针判断有没有扑空。
use crate::chase::Chase;
use crate::rig::{Frame, Point, smooth};
use std::f32::consts::TAU;

/// 从蹲下到后腿蹬地的时间（秒）。
/// 蓄力期间仍可因目标移开而放弃扑跳。
const CHARGE: f32 = 0.34;
/// 双爪落地时刻（自蓄力开始计，单位秒）。
/// 空中阶段使用同一进度计算抛物线和水平位移。
const LAND: f32 = CHARGE + 0.30;

struct Pounce {
    /// 锁定的指针位置，单位为屏幕逻辑像素。
    /// 蓄力后不再追随指针改变方向。
    target: (f32, f32),
    /// 从开始蓄力算起的秒数。
    /// 着地后继续计时，直至收爪。
    elapsed: f32,
    /// 落地瞬间指针是否已移出两爪之间。
    /// 落地后的指针移动不再改变结果。
    missed: bool,
}

#[derive(Default)]
pub struct Hunt {
    /// 慢移起点，单位为屏幕逻辑像素。
    /// 使用净位移过滤小范围往复抖动。
    start: (f32, f32),
    /// 上一帧的指针位置，单位为屏幕逻辑像素。
    /// 未采样或跟踪中断时为空。
    previous: Option<(f32, f32)>,
    /// 从慢移起点到最近一次移动的秒数。
    /// 计入像素取整造成的短暂停顿。
    moving: f32,
    /// 连续停留秒数。
    /// 达到停留阈值后判定一次捕猎。
    still: f32,
    /// 下一次捕猎前的冷却秒数。
    /// 交互打断后也需要重新积累动作。
    cooldown: f32,
    /// 仅蓄力、跳跃和收爪期间存在。
    /// 原有动作可以立即打断它。
    pounce: Option<Pounce>,
    /// 蓄力途中放弃扑跳时的平滑起身衰减：(放弃瞬间的蹲伏权重, 剩余秒数)。
    abort_fade: Option<(f32, f32)>,
}

impl Hunt {
    /// @return 是否需要保持清醒，避免蓄力期间自动转身或坐下。
    pub fn active(&self) -> bool {
        self.pounce.is_some()
    }

    /// @return 是否已经进入落地阶段（供主控制器锁定落点，防止收尾时后滑）。
    pub fn landed(&self) -> bool {
        self.pounce.as_ref().is_some_and(|p| p.elapsed >= LAND)
    }

    /// @return 本次落地时指针是否已离开，两爪扑空后才计入逗猫次数。
    pub fn missed(&self) -> bool {
        self.pounce.as_ref().is_some_and(|p| p.missed)
    }

    /// @return 飞行和落地缓冲时的固定目标坐标，其他阶段允许继续追赶。
    pub fn locked(&self) -> Option<(f32, f32)> {
        let p = self.pounce.as_ref()?;
        (CHARGE..LAND + 0.12)
            .contains(&p.elapsed)
            .then_some(p.target)
    }

    /// @return 收起指针留白的比例，起跳后平滑增至 1 并保持到结束，避免落地后往回滑。
    pub fn approach(&self) -> f32 {
        let Some(p) = &self.pounce else {
            return 0.;
        };
        smooth((p.elapsed - CHARGE) / (LAND - CHARGE))
    }

    /// 根据实际指针轨迹决定是否起跳，按动画时间判定落点。
    /// @param chase 当前追赶状态
    /// @param pointer 真实屏幕指针坐标，单位逻辑像素
    /// @param scale 猫的缩放比例
    /// @param dt 本帧步长，单位秒
    /// @param enabled 当前是否允许捕猎
    pub fn update(
        &mut self,
        chase: &Chase,
        pointer: (f32, f32),
        scale: f32,
        dt: f32,
        enabled: bool,
    ) {
        // 1. 交互优先。中途关掉开关或开始拖拽时，不保留旧轨迹和起身衰减。
        self.cooldown = (self.cooldown - dt).max(0.);
        if !enabled {
            self.pounce = None;
            self.abort_fade = None;
            self.previous = None;
            return;
        }
        if let Some((_, rem)) = &mut self.abort_fade {
            *rem -= dt;
            if *rem <= 0. {
                self.abort_fade = None;
            }
        }
        if self.cooldown > 0. {
            self.pounce = None;
            self.previous = None;
            return;
        }

        // 2. 蹬地之前移开目标会平滑放弃蓄力，离地后只能扑向锁定的落点。
        let distance = |(x, y): (f32, f32)| (pointer.0 - x).hypot(pointer.1 - y);
        if let Some(p) = &mut self.pounce {
            let before = p.elapsed;
            p.elapsed += dt;
            if before < LAND && p.elapsed >= LAND {
                p.missed = distance(p.target) > (16. * scale).max(14.);
            }
            if before < CHARGE && distance(p.target) > (12. * scale).max(10.) {
                let crouch = smooth(before / 0.16);
                if crouch > 0.05 {
                    self.abort_fade = Some((crouch, 0.14));
                }
                self.pounce = None;
                self.cooldown = 3.5;
            } else if p.elapsed >= LAND + 0.52 {
                self.pounce = None;
                self.cooldown = 3.5;
            }
            return;
        }

        // 3. 用整段平均速度判断慢移，放宽 240Hz 下的单帧抖动避免误清零。
        let last = self.previous.replace(pointer);
        if last.is_none_or(|last| distance(last) > 8. + 280. * dt)
            || chase.dashing()
            || chase.turning()
        {
            self.start = pointer;
            self.moving = 0.;
            self.still = 0.;
            return;
        }
        if last != Some(pointer) {
            self.moving += self.still + dt;
            self.still = 0.;
            return;
        }
        self.still += dt;
        if self.still >= 0.10 {
            let travel = distance(self.start);
            if self.moving >= 0.38
                && travel >= 36.
                && (25.0..=210.0).contains(&(travel / self.moving))
                && chase.speed() < 75.
            {
                self.pounce = Some(Pounce {
                    target: pointer,
                    elapsed: 0.,
                    missed: false,
                });
            }
            self.previous = None;
        }
    }

    /// 将蓄力、腾空和落地叠加到足底已稳定的局部骨架。
    /// @param p 本帧绘制副本，不影响基础步态
    pub fn apply(&self, p: &mut Frame) {
        let Some(jump) = &self.pounce else {
            if let Some((crouch, rem)) = self.abort_fade {
                let c = crouch * smooth(rem / 0.14);
                p.pelvis.1 -= 9.5 * c;
                p.chest.1 -= 15. * c;
                p.head.1 -= 21. * c;
                p.face[0] += (1.2 - p.face[0]) * c;
            }
            return;
        };
        // 1. 后腿交替发力，压低前胸并反向摆尾。
        let t = jump.elapsed;
        let flight = ((t - CHARGE) / (LAND - CHARGE)).clamp(0., 1.);
        let crouch = smooth(t / 0.16) * (1. - smooth(flight / 0.42));
        let wiggle = (TAU * 2. * t / CHARGE).sin() * crouch;
        p.pelvis.0 += 7.0 * wiggle;
        p.pelvis.1 -= 9.5 * crouch;
        p.pelvis_roll += 0.24 * wiggle;
        p.chest.1 -= 15. * crouch;
        p.head.1 -= 21. * crouch;
        p.tail[1] -= 0.75 * wiggle;
        p.tail[3] += 1.05 * wiggle;
        p.face[0] += (1.2 - p.face[0]) * crouch;

        // 2. 后腿蹬直，前爪向前伸，腾空越高投影越淡。
        let air = 4. * flight * (1. - flight);
        let reach = smooth(flight / 0.68) * (1. - smooth((t - LAND - 0.12) / 0.35));
        p.root.1 += 28. * air;
        p.shadow[0] *= 1. - 0.35 * air;
        p.shadow[1] *= 1. - 0.28 * air;
        p.chest.2 += 4. * reach;
        p.head.2 += 4. * reach;
        p.tail[0] -= 0.75 * air;
        for (i, sign) in [1., -1.].into_iter().enumerate() {
            p.paws[i + 2].2 -= 16. * air;
            p.paws[i + 2].1 += 7. * air;
            p.paws[i] = p.paws[i].mix(Point(sign * 8.5, 14. * air, 40.), reach);
            p.ears[2 * i] += 0.45 * air;
        }

        // 3. 双爪合拢命中时眯眼，扑空则摊开四肢、歪头寻找目标。
        let landed = t - LAND;
        let down = smooth((landed + 0.1) / 0.14) * (1. - smooth((landed - 0.1) / 0.27));
        p.chest.1 -= 13. * down;
        p.head.1 -= 19. * down;
        if landed < 0. {
            return;
        }
        let reaction = smooth(landed / 0.09) * (1. - smooth((landed - 0.28) / 0.24));
        if jump.missed {
            p.pelvis.1 -= 18. * reaction;
            p.head.1 -= 8. * reaction;
            p.angles.2 += 0.58 * reaction;
            p.ears[1] += 0.72 * reaction;
            p.paws[0].0 += 14. * reaction;
            p.paws[1].0 -= 14. * reaction;
            p.face[10] = 0.45 * reaction;
        } else {
            p.face[8..10].fill(1. - smooth(landed / 0.24));
            p.face[1] = reaction;
            p.head.1 += 12. * reaction;
            p.tail[0] += 0.65 * reaction;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Clip;

    /// 以整数像素向右移动一秒，再停留至蓄力开始。
    /// @param hz 刷新率
    /// @param distance 一秒内的总位移，单位为逻辑像素
    /// @return 移动后捕猎和追赶状态
    fn stalk(hz: u32, distance: f32) -> (Hunt, Chase) {
        let mut c = Chase::new(400., 300., 0.78);
        let mut h = Hunt::default();
        let dt = 1. / hz as f32;
        let mut last = 400.;
        for i in 0..=hz * 23 / 20 {
            let now = i as f32 * dt;
            let x = 400. + (distance * now.min(1.)).round();
            if x != last {
                last = x;
                c.moved(x, 300., now.into());
            }
            c.advance(dt, now.into(), 1000., 700., 0.78, false);
            h.update(&c, (x, 300.), 0.78, dt, true);
        }
        (h, c)
    }

    #[test]
    fn pounce_lands_at_takeoff_target() {
        for hz in [60, 240] {
            for missed in [false, true] {
                let (mut h, c) = stalk(hz, 80.);
                assert!(h.active());
                let mut peak: f32 = 0.;
                let mut landed = false;
                for _ in 0..hz * 3 / 2 {
                    let x = if missed && h.locked().is_some() {
                        560.
                    } else {
                        480.
                    };
                    h.update(&c, (x, 300.), 0.78, 1. / hz as f32, true);
                    let mut p = Clip::Idle.frame(0.);
                    h.apply(&mut p);
                    peak = peak.max(p.root.1);
                    if h.locked().is_some() {
                        assert_eq!(h.locked(), Some((480., 300.)));
                        if p.root.1 == 0. && h.approach() == 1. && !landed {
                            landed = true;
                            let j = p.solve().joints;
                            let pad = j[13].mix(j[18], 0.5);
                            assert!((pad.2 - 41.8).abs() < 0.1);
                            assert_eq!(p.face[8] > 0., !missed);
                        }
                    }
                }
                assert!(peak > 16. && landed && !h.active() && h.cooldown > 0.);
            }
        }
    }

    #[test]
    fn ignore_small_and_fast_moves_and_yield_to_input() {
        assert!(!stalk(60, 20.).0.active());
        assert!(!stalk(60, 230.).0.active());
        let (mut h, c) = stalk(60, 80.);
        assert!(h.active());
        h.update(&c, (480., 300.), 0.78, 1. / 60., false);
        assert!(!h.active());
    }
}
