//! 抚摸交互：在猫头附近轻柔来回蹭时眯眼冒爱心、翻肚皮，摸太久会轻轻拍开。
use crate::rig::{Frame, Point, smooth};
use std::f32::consts::TAU;

/// 触发翻肚皮的时间（秒）。
const BELLY_AT: f32 = 1.35;
/// 持续抚摸触发轻拍退出的时间（秒）。
const SWAT_AT: f32 = 3.8;
/// 轻拍或退出后的冷却时间（秒）。
const COOLDOWN: f32 = 2.5;

#[derive(Default)]
pub struct Pet {
    /// 当前是否处于抚摸反馈中。
    active: bool,
    /// 抚摸已持续的秒数。
    elapsed: f32,
    /// 离开头部范围后的缓冲计时（秒）。
    away: f32,
    /// 开始抚摸前累计的轻柔蹭动秒数。
    rub: f32,
    /// 累计检测到的方向折返次数，区分路过与轻抚。
    turns: u8,
    /// 上一帧指针相对头部的坐标（逻辑像素）。
    last_ptr: Option<(f32, f32)>,
    /// 上一次有效滑动的方向向量。
    last_dir: Option<(f32, f32)>,
    /// 指针相对于头部的平滑偏向（-1..1），用于歪头蹭手。
    lean: (f32, f32),
    /// 光标安静靠近猫头时主动靠脸轻蹭的权重（0..=1）。
    coax: f32,
    /// 再次触发抚摸前的冷却秒数。
    cooldown: f32,
}

impl Pet {
    /// @return 是否正在播放抚摸互动（蹭手或翻肚皮）。
    pub fn active(&self) -> bool {
        self.active
    }

    /// @return 光标靠近猫头时是否正在主动靠脸轻蹭讨撸。
    pub fn coaxing(&self) -> bool {
        self.coax > 0.05
    }

    /// 检测指针在猫头附近的轻抚手势，维护抚摸阶段与退出。
    /// @param pointer 当前真实指针坐标（本屏逻辑像素）
    /// @param head 上一帧渲染的猫头屏幕中心（本屏逻辑像素）
    /// @param scale 当前猫咪缩放比例
    /// @param dt 本帧间隔（秒）
    /// @param enabled 当前是否允许进入或保持抚摸
    /// @return 为真时表示摸太久，调用方应触发一次轻拍反馈
    pub fn update(
        &mut self,
        pointer: (f32, f32),
        head: (f32, f32),
        scale: f32,
        dt: f32,
        enabled: bool,
    ) -> bool {
        // 1. 禁用或冷却时立即复位，不残留半程抚摸状态。
        self.cooldown = (self.cooldown - dt).max(0.);
        if !enabled {
            self.active = false;
            self.elapsed = 0.;
            self.away = 0.;
            self.rub = 0.;
            self.turns = 0;
            self.last_ptr = None;
            self.last_dir = None;
            self.coax = 0.;
            return false;
        }

        let reach_scale = scale.max(0.75);
        let dx = pointer.0 - head.0;
        let dy = pointer.1 - head.1;
        let dist = dx.hypot(dy);
        let target_lean = (
            (dx / (42. * reach_scale)).clamp(-1., 1.),
            (dy / (42. * reach_scale)).clamp(-1., 1.),
        );
        let blend = 1. - (-dt / 0.12).exp();
        self.lean.0 += (target_lean.0 - self.lean.0) * blend;
        self.lean.1 += (target_lean.1 - self.lean.1) * blend;

        // 2. 激活后按时间推进蹭手、翻肚皮和轻拍，移远超过宽限时间则退出。
        if self.active {
            self.coax = 0.;
            self.elapsed += dt;
            if dist > 78. * reach_scale {
                self.away += dt;
                let grace = if dist > 140. * reach_scale {
                    0.06
                } else {
                    0.28
                };
                if self.away > grace {
                    self.active = false;
                    self.elapsed = 0.;
                    self.away = 0.;
                    self.rub = 0.;
                    self.turns = 0;
                    self.cooldown = 0.6;
                }
            } else {
                self.away = 0.;
            }
            if self.elapsed >= SWAT_AT {
                self.active = false;
                self.elapsed = 0.;
                self.away = 0.;
                self.rub = 0.;
                self.turns = 0;
                self.cooldown = COOLDOWN;
                return true;
            }
            return false;
        }

        // 3. 光标轻柔停靠在猫头附近时先主动拿脸轻蹭讨撸；往复蹭动满 0.42s 后无缝接进呼噜抚摸。
        let prev = self.last_ptr.replace(pointer);
        let speed = prev.map_or(0., |(px, py)| {
            (pointer.0 - px).hypot(pointer.1 - py) / dt.max(0.004)
        });
        let coax_target = if self.cooldown <= 0. && dist <= 52. * reach_scale && speed <= 160. {
            1.
        } else {
            0.
        };
        let coax_tau = if coax_target > self.coax { 0.24 } else { 0.16 };
        self.coax += (coax_target - self.coax) * (1. - (-dt / coax_tau).exp());
        if self.coax < 0.005 {
            self.coax = 0.;
        }
        if self.cooldown > 0. || dist > 44. * reach_scale {
            self.rub = (self.rub - dt * 1.5).max(0.);
            if dist > 56. * reach_scale {
                self.turns = 0;
                self.last_dir = None;
            }
            return false;
        }

        if let Some((px, py)) = prev {
            let (mx, my) = (pointer.0 - px, pointer.1 - py);
            let step = mx.hypot(my);
            if (10.0..=360.0).contains(&speed) {
                self.rub += dt;
                if step > 1.2 {
                    let dir = (mx / step, my / step);
                    if let Some((lx, ly)) = self.last_dir {
                        if dir.0 * lx + dir.1 * ly < 0.35 {
                            self.turns = self.turns.saturating_add(1);
                            self.last_dir = Some(dir);
                        }
                    } else {
                        self.last_dir = Some(dir);
                    }
                }
            } else if speed > 360.0 {
                self.rub = (self.rub - dt * 2.0).max(0.);
            }
        }
        if self.rub >= 0.42 && self.turns >= 1 {
            self.active = true;
            self.elapsed = 0.;
            self.away = 0.;
        }
        false
    }

    /// 将眯眼蹭手、爱心呼噜和翻肚皮露肉垫叠加到当前局部姿态。
    /// @param frame 本帧局部姿态，不写回基础步态
    pub fn apply(&self, frame: &mut Frame) {
        if !self.active {
            if self.coax > 0.02 {
                let cw = smooth(self.coax);
                frame.head.0 += 3.2 * self.lean.0 * cw;
                frame.head.1 += 1.6 * self.lean.1 * cw;
                frame.angles.0 += 0.20 * self.lean.0 * cw;
                frame.angles.2 -= 0.22 * self.lean.0 * cw;
                frame.face[0] *= 1. - 0.52 * cw;
                frame.face[1] = frame.face[1].max(0.58 * cw);
                frame.tail[0] += 0.25 * cw;
            }
            return;
        }
        // 1. 眯眼、爱心、呼噜声波和向指针方向轻蹭的头部姿态。
        let t = self.elapsed;
        let w = smooth(t / 0.22) * (1. - smooth((self.away - 0.08) / 0.2));
        frame.face[0] *= 1. - w;
        frame.face[1] = frame.face[1].max(w);
        frame.face[6] = frame.face[6].max(w);
        frame.face[15] = frame.face[15].max(w * 0.9);
        frame.head.0 += 4.5 * self.lean.0 * w;
        frame.head.1 += 2.5 * self.lean.1 * w;
        frame.angles.0 += 0.26 * self.lean.0 * w;
        frame.angles.2 -= 0.24 * self.lean.0 * w;
        for ear in &mut frame.ears {
            *ear += 0.24 * w;
        }
        frame.tail[0] += 0.55 * w;
        frame.tail[3] += 0.35 * (TAU * 0.9 * t).sin() * w;

        // 2. 持续抚摸超过 BELLY_AT 后平滑翻肚皮，轻拍前再平滑翻回正面避免瞬移。
        let belly = smooth((t - BELLY_AT) / 0.55) * (1. - smooth((t - 3.25) / 0.45)) * w;
        if belly > 0. {
            frame.roll += 1.85 * belly;
            frame.root.1 += 4.5 * belly;
            frame.pelvis.1 += 3.0 * belly;
            let wave = (TAU * 1.4 * t).sin();
            for (i, paw) in frame.paws.iter_mut().enumerate() {
                let side = if i.is_multiple_of(2) { 1. } else { -1. };
                let z = if i < 2 { 19. } else { -13. };
                let lift = if i < 2 { 22. } else { 18. } + 3.5 * wave * side;
                *paw = paw.mix(Point(side * 12., lift, z), belly);
                frame.curl[i] = frame.curl[i].max(0.65 * belly);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Clip;

    #[test]
    fn rubbing_head_nuzzles_rolls_belly_and_swats() {
        let mut pet = Pet::default();
        let dt = 1. / 60.;
        let head = (300., 300.);
        let mut swatted = false;
        let mut max_roll = 0_f32;
        let mut saw_hearts = false;

        // 1. 轻柔往复蹭动头部约 0.5 秒触发抚摸。
        for i in 0..38 {
            let x = head.0 + (i as f32 * 0.35).sin() * 14.;
            assert!(!pet.update((x, head.1), head, 0.78, dt, true));
        }
        assert!(pet.active());

        // 2. 持续抚摸进入翻肚皮阶段，轻拍前先翻正，最终触发轻拍并退出。
        let mut last_roll = 0_f32;
        for i in 0..240 {
            let x = head.0 + (i as f32 * 0.25).sin() * 12.;
            let mut frame = Clip::Idle.frame(0.);
            pet.apply(&mut frame);
            last_roll = frame.roll;
            saw_hearts |= frame.face[6] > 0.8 && frame.face[15] > 0.7;
            max_roll = max_roll.max(frame.roll);
            if pet.update((x, head.1), head, 0.78, dt, true) {
                swatted = true;
                break;
            }
        }
        assert!(
            saw_hearts && max_roll > 1.5 && last_roll < 0.25 && swatted,
            "hearts={saw_hearts} max_roll={max_roll} last_roll={last_roll} swatted={swatted}"
        );
        assert!(!pet.active());

        // 3. 冷却期间再次蹭动不会立刻重入；移远则会退出。
        pet.cooldown = 0.;
        for i in 0..40 {
            let x = head.0 + (i as f32 * 0.35).sin() * 14.;
            pet.update((x, head.1), head, 0.78, dt, true);
        }
        assert!(pet.active());
        for _ in 0..24 {
            pet.update((520., 300.), head, 0.78, dt, true);
        }
        assert!(!pet.active());
    }

    #[test]
    fn hovering_near_head_coaxes_cheek_nuzzle_before_full_pet() {
        let mut pet = Pet::default();
        let dt = 1. / 60.;
        let head = (300., 300.);
        let ptr = (324., 300.);
        for _ in 0..35 {
            assert!(!pet.update(ptr, head, 0.78, dt, true));
        }
        assert!(pet.coaxing() && !pet.active(), "hovering near head should coax cheek nuzzle");
        let base = Clip::Sit.frame(0.1);
        let mut p = base;
        pet.apply(&mut p);
        assert!(p.head.0 > base.head.0 + 1.0 && p.face[1] > 0.2);
        // 移远后主动讨蹭平滑收起。
        for _ in 0..45 {
            pet.update((520., 300.), head, 0.78, dt, true);
        }
        assert!(!pet.coaxing());
    }
}
