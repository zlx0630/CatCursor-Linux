//! 待机与睡眠彩蛋：追蝴蝶、打哈欠、原地踩奶、后脚挠耳朵、打喷嚏和睡觉做梦，任一输入可立即打断。
use crate::rig::{Clip, Frame, Point, Prop, smooth};
use std::f32::consts::{PI, TAU};
use std::hash::{BuildHasher, RandomState};

/// 刚启动时预热等待的秒数，避免干扰启动和回归测试。
const WARMUP: f32 = 6.0;
/// 两次清醒彩蛋之间的冷却秒数。
const COOLDOWN: f32 = 16.0;
/// 睡眠期间两次做梦抽动之间的间隔秒数。
const DREAM_INTERVAL: f32 = 5.5;
/// 单次做梦抽动持续秒数。
const DREAM_DURATION: f32 = 1.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Butterfly,
    Yawn,
    Knead,
    EarScratch,
    Sneeze,
    TailChase,
    Dream,
}

impl Kind {
    fn duration(self) -> f32 {
        match self {
            Self::Butterfly => 3.2,
            Self::Yawn => 2.8,
            Self::Knead => 3.4,
            Self::EarScratch => 2.7,
            Self::Sneeze => 1.45,
            Self::TailChase => 3.2,
            Self::Dream => DREAM_DURATION,
        }
    }
}

pub struct Easter {
    /// 启动预热剩余秒数，归零前不触发彩蛋。
    warmup: f32,
    /// 清醒彩蛋冷却剩余秒数。
    cooldown: f32,
    /// 睡眠阶段累计等待下次做梦的秒数与本轮随机间隔。
    dream_wait: f32,
    dream_gap: f32,
    /// 当前正在播放的彩蛋种类与已播放秒数。
    current: Option<(Kind, f32)>,
    /// 本次落座是否已经掷过清醒彩蛋概率，避免每帧重复抽签导致几乎必中。
    rolled_sit: bool,
    /// 测试调用 `skip_warmup` 后强制触发一次，保持既有回归测试确定性。
    #[cfg(test)]
    force_trigger: bool,
}

impl Default for Easter {
    fn default() -> Self {
        Self {
            warmup: WARMUP,
            cooldown: 2.5,
            dream_wait: 0.,
            dream_gap: DREAM_INTERVAL,
            current: None,
            rolled_sit: false,
            #[cfg(test)]
            force_trigger: false,
        }
    }
}

impl Easter {
    /// @return 清醒彩蛋是否正在播放（做梦返回 false 以保持睡眠 12 FPS）。
    pub fn active(&self) -> bool {
        self.current
            .is_some_and(|(kind, _)| !matches!(kind, Kind::Dream))
    }

    /// 立即打断当前正在播放的彩蛋（不重置冷却与预热），避免冻结身体导致卡住。
    pub fn cancel(&mut self) {
        self.current = None;
    }

    #[cfg(test)]
    pub fn skip_warmup(&mut self) {
        self.warmup = 0.;
        self.cooldown = 0.;
        self.rolled_sit = false;
        self.force_trigger = true;
    }

    /// 推进彩蛋状态机，在闲置或睡眠时按间隔随机触发。
    /// @param clip 当前基础动作
    /// @param idle 当前已静止秒数
    /// @param dt 本帧间隔（秒）
    /// @param enabled 当前是否允许彩蛋运行
    /// @return 是否需要阻止坐姿立即进入趴下
    pub fn update(&mut self, clip: Clip, idle: f64, dt: f32, enabled: bool) -> bool {
        // 1. 禁用或非静止/睡眠状态时立即清理。
        if !enabled {
            self.current = None;
            self.dream_wait = 0.;
            self.rolled_sit = false;
            return false;
        }
        self.warmup = (self.warmup - dt).max(0.);
        self.cooldown = (self.cooldown - dt).max(0.);

        // 2. 睡眠期间随机间隔触发做梦（4.5–11.5s），避免像闹钟一样准点抽动。
        if clip == Clip::Sleep {
            if let Some((Kind::Dream, elapsed)) = &mut self.current {
                *elapsed += dt;
                if *elapsed >= DREAM_DURATION {
                    self.current = None;
                    self.dream_wait = 0.;
                    let u = (RandomState::new().hash_one(2u8) % 1001) as f32 / 1000.0;
                    self.dream_gap = 4.5 + 7.0 * u;
                }
            } else {
                self.current = None;
                self.dream_wait += dt;
                if self.warmup == 0. && self.dream_wait >= self.dream_gap {
                    self.current = Some((Kind::Dream, 0.));
                }
            }
            return false;
        }
        self.dream_wait = 0.;

        // 3. 清醒静止时每次落座仅抽签一次（35% 概率触发），其余安静入睡。
        if !matches!(clip, Clip::Idle | Clip::Sit) {
            self.current = None;
            self.rolled_sit = false;
            return false;
        }
        if let Some((kind, elapsed)) = &mut self.current {
            if *kind == Kind::Dream {
                self.current = None;
                return false;
            }
            *elapsed += dt;
            if *elapsed >= kind.duration() {
                self.current = None;
                self.cooldown = COOLDOWN;
                return false;
            }
            return true;
        }
        if self.warmup == 0. && self.cooldown == 0. && idle > 2.0 && !self.rolled_sit {
            self.rolled_sit = true;
            let roll = RandomState::new().hash_one(1u8) % 100 < 35;
            #[cfg(test)]
            let should_trigger = self.force_trigger || roll;
            #[cfg(not(test))]
            let should_trigger = roll;
            if should_trigger {
                let kind = match RandomState::new().hash_one(0u8) % 6 {
                    0 => Kind::Butterfly,
                    1 => Kind::Yawn,
                    2 => Kind::Knead,
                    3 => Kind::EarScratch,
                    4 => Kind::Sneeze,
                    _ => Kind::TailChase,
                };
                self.current = Some((kind, 0.));
                return true;
            }
        }
        false
    }

    /// 将当前彩蛋的姿态偏移叠加到局部骨架，并返回需要绘制的漫画道具。
    /// @param frame 本帧局部姿态
    /// @param yaw 猫咪当前面朝方向（弧度），确保蝴蝶/萤火虫始终出现在视线前方
    /// @param night 为真时将追蝴蝶替换为深夜微光萤火虫
    /// @return 伴随绘制的蝴蝶、萤火虫或喷嚏气流道具
    pub fn apply(&self, frame: &mut Frame, yaw: f32, night: bool) -> Option<Prop> {
        let (kind, t) = self.current?;
        match kind {
            Kind::Butterfly if night => {
                // 深夜慢飘微光萤火虫，高对比暖黄/薄荷光晕更易辨认。
                let dur = kind.duration();
                let alpha = smooth(t / 0.45) * (1. - smooth((t - dur + 0.5) / 0.5));
                let phase = t * TAU * 0.36;
                let sway = phase.sin();
                let (sin, cos) = yaw.sin_cos();
                let fwd = 38.;
                let lat = 28. * sway;
                let bx = sin * fwd + cos * lat;
                let by = -64.
                    + 10. * (phase * 1.5).sin()
                    + (cos * fwd - sin * lat) * crate::rig::SIN * 0.45;
                let w = smooth(t / 0.3) * (1. - smooth((t - dur + 0.4) / 0.4));
                frame.angles.0 += 0.42 * sway * w;
                frame.angles.1 -= 0.30 * w;
                frame.face[3] = (frame.face[3] + 0.65 * sway * w).clamp(-1., 1.);
                frame.face[4] = (frame.face[4] + 0.58 * w).clamp(-1., 1.);
                frame.head.1 += 2.2 * w;
                let reach = (PI * ((t - 1.35) / 0.52).clamp(0., 1.)).sin();
                if reach > 0.01 {
                    frame.paws[0] = frame.paws[0].mix(Point(10., 31., 34.), reach);
                    frame.curl[0] = frame.curl[0].max(0.42 * reach);
                }
                Some(Prop::Firefly {
                    x: bx,
                    y: by,
                    glow: t * 5.2,
                    alpha,
                })
            }
            Kind::Butterfly => {
                // 蝴蝶在面朝方向前方做八字飞行，猫抬头追踪并在 1.1s、2.1s 各扑拍一次。
                let dur = kind.duration();
                let alpha = smooth(t / 0.35) * (1. - smooth((t - dur + 0.4) / 0.4));
                let phase = t * TAU * 0.55;
                let sway = phase.sin();
                let (sin, cos) = yaw.sin_cos();
                let fwd = 36.;
                let lat = 26. * sway;
                let bx = sin * fwd + cos * lat;
                let by = -66.
                    + 14. * (phase * 2.).sin()
                    + (cos * fwd - sin * lat) * crate::rig::SIN * 0.45;
                let look = sway;
                let w = smooth(t / 0.25) * (1. - smooth((t - dur + 0.35) / 0.35));
                frame.angles.0 += 0.48 * look * w;
                frame.angles.1 -= 0.28 * w;
                frame.face[3] = (frame.face[3] + 0.7 * look * w).clamp(-1., 1.);
                frame.face[4] = (frame.face[4] + 0.55 * w).clamp(-1., 1.);
                frame.head.1 += 2.5 * w;
                for (i, hit_t) in [(0usize, 1.1_f32), (1usize, 2.1_f32)] {
                    let s = ((t - hit_t + 0.18) / 0.42).clamp(0., 1.);
                    let swat = (PI * s).sin() * if (0.0..=1.0).contains(&s) { 1. } else { 0. };
                    if swat > 0.01 {
                        let side = if i == 0 { 1. } else { -1. };
                        frame.paws[i] = frame.paws[i].mix(Point(side * 10., 34., 38.), swat);
                        frame.curl[i] = frame.curl[i].max(0.5 * swat);
                    }
                }
                Some(Prop::Butterfly {
                    x: bx,
                    y: by,
                    wing: t * 24.,
                    alpha,
                })
            }
            Kind::Yawn => {
                // 微微仰头张大嘴眯眼打哈欠，收尾时轻轻抿嘴回正。
                let open = smooth(t / 0.55) * (1. - smooth((t - 1.55) / 0.65));
                let smack = smooth((t - 2.15) / 0.12) * (1. - smooth((t - 2.35) / 0.30));
                let pose = smooth(t / 0.45) * (1. - smooth((t - 2.10) / 0.55));
                frame.angles.1 -= 0.34 * open;
                frame.angles.2 += 0.08 * open;
                frame.head.1 += 3.5 * open;
                frame.head.2 += 2.0 * open;
                frame.chest.1 += 2.6 * open;
                frame.chest.2 += 1.8 * open;
                frame.face[0] *= 1. - 0.92 * open;
                frame.face[1] = frame.face[1].max(0.55 * open);
                frame.face[10] =
                    frame.face[10].max(1.08 * open + 0.22 * smack * (t * 18.).sin().max(0.));
                frame.ears[0] -= 0.28 * open;
                frame.ears[2] -= 0.28 * open;
                frame.ears[1] += 0.20 * open;
                frame.ears[3] += 0.20 * open;
                frame.tail[2] += 0.22 * pose;
                frame.tail[3] += 0.30 * (t * 2.2).sin() * pose;
                None
            }
            Kind::Knead => {
                // 原地踩奶：前身微低、左右前爪交替缓慢踩踏，眯起笑眼并轻摇尾巴。
                let w = smooth(t / 0.45) * (1. - smooth((t - 2.85) / 0.55));
                let cyc = t * TAU * 0.85;
                let l = (0.5 + 0.5 * cyc.sin()).powf(1.4);
                let r = (0.5 - 0.5 * cyc.sin()).powf(1.4);
                frame.chest.1 -= 3.2 * w;
                frame.chest.2 += 3.5 * w;
                frame.chest_roll += 0.08 * cyc.sin() * w;
                frame.head.1 -= 2.5 * w;
                frame.angles.1 += 0.16 * w;
                frame.angles.2 += 0.06 * cyc.sin() * w;
                frame.paws[0].1 += 9.5 * l * w;
                frame.paws[0].2 += (5.0 + 4.5 * l) * w;
                frame.curl[0] = frame.curl[0].max((0.25 + 0.55 * l) * w);
                frame.paws[1].1 += 9.5 * r * w;
                frame.paws[1].2 += (5.0 + 4.5 * r) * w;
                frame.curl[1] = frame.curl[1].max((0.25 + 0.55 * r) * w);
                frame.face[0] *= 1. - 0.85 * w;
                frame.face[1] = frame.face[1].max(0.92 * w);
                frame.tail[2] += 0.25 * (t * 2.6).sin() * w;
                frame.tail[3] += 0.35 * (t * 2.6).cos() * w;
                None
            }
            Kind::EarScratch => {
                // 后脚挠耳朵：歪头坐稳抬起左后爪快速挠耳根，放下后轻轻甩头抖耳朵。
                let hold = smooth(t / 0.38) * (1. - smooth((t - 1.65) / 0.38));
                let rapid = smooth((t - 0.35) / 0.15) * (1. - smooth((t - 1.58) / 0.18));
                let osc = (t * TAU * 4.5).sin();
                frame.head = frame.head.mix(Point(4.5, 43.0, 11.0), hold * 0.72);
                frame.angles.0 += 0.26 * hold;
                frame.angles.1 += 0.22 * hold;
                frame.angles.2 += 0.42 * hold;
                frame.chest.0 -= 2.5 * hold;
                frame.pelvis.0 -= 1.5 * hold;
                frame.pelvis.1 += 2.5 * hold;
                frame.pelvis_roll -= 0.15 * hold;
                frame.paws[2] = frame.paws[2].mix(
                    Point(
                        19.0 + 2.2 * osc * rapid,
                        36.0 + 6.5 * (0.5 + 0.5 * osc) * rapid,
                        7.0 + 2.5 * osc * rapid,
                    ),
                    hold,
                );
                frame.curl[2] = frame.curl[2].max(0.55 * hold);
                frame.ears[0] -= 0.22 * hold;
                frame.ears[1] += (0.48 + 0.24 * osc * rapid) * hold;
                frame.face[0] *= 1. - 0.85 * hold;
                frame.face[1] = frame.face[1].max(0.70 * hold);

                let shake = smooth((t - 2.00) / 0.10) * (1. - smooth((t - 2.30) / 0.35));
                let shk = ((t - 2.00).max(0.) * TAU * 5.5).sin();
                frame.angles.0 += 0.22 * shk * shake;
                frame.angles.2 += 0.26 * shk * shake;
                frame.ears[1] += 0.30 * shk * shake;
                frame.ears[3] -= 0.30 * shk * shake;
                None
            }
            Kind::Sneeze => {
                // 连续重叠曲线过渡吸气、喷嚏小跳与晃头，避免眼皮和仰角跳帧。
                let inhale = smooth(t / 0.44) * (1. - smooth((t - 0.44) / 0.12));
                let burst_p = ((t - 0.46) / 0.30).clamp(0., 1.);
                let burst = (PI * burst_p).sin();
                let shake = smooth((t - 0.72) / 0.10) * (1. - smooth((t - 0.85) / 0.60));
                let squint = smooth(t / 0.35) * (1. - smooth((t - 0.70) / 0.22));
                frame.angles.1 += -0.42 * inhale + 0.48 * burst;
                frame.head.1 += 5. * inhale;
                frame.head.2 += 7. * burst;
                frame.root.1 += 13. * burst;
                frame.ears[0] += 0.25 * inhale - 0.45 * burst;
                frame.ears[2] += 0.25 * inhale - 0.45 * burst;
                frame.face[0] *= 1. - 0.9 * squint;
                frame.face[10] = frame.face[10].max(0.85 * burst);
                frame.angles.0 += 0.28 * ((t - 0.72).max(0.) * 26.).sin() * shake;
                (0.46..0.76)
                    .contains(&t)
                    .then_some(Prop::Sneeze { progress: burst_p })
            }
            Kind::TailChase => {
                // 原地追自己尾巴转一圈扑抓，收尾后假装无事抬爪轻舔。
                let chase_w = smooth(t / 0.25) * (1. - smooth((t - 2.15) / 0.25));
                let spin_p = smooth((t - 0.18) / 2.05);
                frame.yaw += TAU * spin_p;
                frame.angles.0 += 0.65 * chase_w;
                frame.angles.1 += 0.22 * chase_w;
                frame.chest_roll += 0.22 * chase_w;
                frame.pelvis_roll += 0.16 * chase_w;
                frame.tail[0] += 0.55 * chase_w;
                frame.tail[1] += 0.85 * chase_w;
                frame.tail[3] += 1.15 * chase_w;
                let swat = (t * 10.).sin().max(0.) * chase_w;
                frame.paws[0].1 += 13. * swat;
                frame.paws[0].2 += 10. * swat;
                frame.curl[0] = frame.curl[0].max(0.5 * swat);

                let lick_w = smooth((t - 2.30) / 0.16) * (1. - smooth((t - 2.90) / 0.25));
                frame.paws[0] = frame.paws[0].mix(Point(8., 32., 22.), lick_w);
                frame.face[1] = frame.face[1].max(0.75 * lick_w);
                frame.face[0] *= 1. - 0.5 * lick_w;
                None
            }
            Kind::Dream => {
                // 睡梦中前爪轻微抽动、耳朵轻颤并短暂露出笑眼。
                let w = (PI * (t / DREAM_DURATION).clamp(0., 1.)).sin();
                frame.paws[0].1 += 5.5 * (t * 22.).sin().max(0.) * w;
                frame.paws[1].1 += 5.0 * (t * 22. + 1.8).sin().max(0.) * w;
                frame.curl[0] = frame.curl[0].max(0.45 * w);
                frame.curl[1] = frame.curl[1].max(0.4 * w);
                frame.ears[1] += 0.35 * (t * 14.).sin() * w;
                frame.face[1] = frame.face[1].max(0.75 * w);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_easter_eggs_animate_and_clear_on_disable() {
        for kind in [
            Kind::Butterfly,
            Kind::Yawn,
            Kind::Knead,
            Kind::EarScratch,
            Kind::Sneeze,
            Kind::TailChase,
            Kind::Dream,
        ] {
            let mut easter = Easter {
                warmup: 0.,
                cooldown: 0.,
                dream_wait: 0.,
                dream_gap: DREAM_INTERVAL,
                current: Some((kind, 0.)),
                rolled_sit: false,
                force_trigger: false,
            };
            let clip = if kind == Kind::Dream {
                Clip::Sleep
            } else {
                Clip::Sit
            };
            let base = clip.frame(0.1);
            let mut saw_prop = false;
            let mut max_root_y = 0_f32;
            let mut max_paw0_y = 0_f32;
            let mut max_paw1_y = 0_f32;
            let mut max_paw2_y = 0_f32;
            let mut max_mouth = 0_f32;
            let mut min_eye_open = f32::MAX;
            let mut max_happy = 0_f32;
            let mut max_roll_delta = 0_f32;
            let mut max_yaw_delta = 0_f32;
            let mut end_yaw = base.yaw;
            let mut prev_sneeze: Option<(f32, f32)> = None;
            let mut max_sneeze_jump = 0_f32;
            let dt = 1. / 60.;
            for i in 0..(kind.duration() * 60.) as usize + 5 {
                let mut frame = base;
                if let Some(prop) = easter.apply(&mut frame, -0.78, false) {
                    saw_prop |= matches!(
                        (kind, prop),
                        (Kind::Butterfly, Prop::Butterfly { .. })
                            | (Kind::Sneeze, Prop::Sneeze { .. })
                    );
                }
                if kind == Kind::Sneeze && (26..=33).contains(&i) {
                    if let Some((a, e)) = prev_sneeze {
                        max_sneeze_jump = max_sneeze_jump
                            .max((frame.angles.1 - a).abs().max((frame.face[0] - e).abs()));
                    }
                    prev_sneeze = Some((frame.angles.1, frame.face[0]));
                }
                if kind == Kind::TailChase {
                    max_yaw_delta = max_yaw_delta.max((frame.yaw - base.yaw).abs());
                    end_yaw = frame.yaw;
                } else {
                    assert!(
                        (frame.yaw - base.yaw).abs() < 0.01,
                        "{kind:?} should not spin yaw"
                    );
                }
                max_root_y = max_root_y.max(frame.root.1);
                max_paw0_y = max_paw0_y.max(frame.paws[0].1);
                max_paw1_y = max_paw1_y.max(frame.paws[1].1);
                max_paw2_y = max_paw2_y.max(frame.paws[2].1);
                max_mouth = max_mouth.max(frame.face[10]);
                min_eye_open = min_eye_open.min(frame.face[0]);
                max_happy = max_happy.max(frame.face[1]);
                max_roll_delta = max_roll_delta.max((frame.angles.2 - base.angles.2).abs());
                easter.update(clip, 3.0, dt, true);
            }
            match kind {
                Kind::Butterfly => assert!(saw_prop && max_paw0_y > 25.),
                Kind::Yawn => assert!(max_mouth > 0.9 && min_eye_open < 0.25),
                Kind::Knead => assert!(
                    max_paw0_y > base.paws[0].1 + 6.
                        && max_paw1_y > base.paws[1].1 + 6.
                        && max_happy > 0.7
                ),
                Kind::EarScratch => {
                    assert!(max_paw2_y > base.paws[2].1 + 20. && max_roll_delta > 0.3)
                }
                Kind::Sneeze => {
                    assert!(saw_prop && max_root_y > 10. && max_sneeze_jump < 0.25)
                }
                Kind::TailChase => {
                    assert!(
                        max_yaw_delta > 2.5
                            && (end_yaw - base.yaw).sin().abs() < 0.05
                            && (end_yaw - base.yaw).cos() > 0.98
                    );
                }
                Kind::Dream => assert!(max_paw0_y > 3. && !easter.active()),
            }
        }

        // 深夜模式追蝴蝶应切换为微光萤火虫。
        let night_easter = Easter {
            warmup: 0.,
            cooldown: 0.,
            dream_wait: 0.,
            dream_gap: DREAM_INTERVAL,
            current: Some((Kind::Butterfly, 0.8)),
            rolled_sit: false,
            force_trigger: false,
        };
        let mut nf = Clip::Sit.frame(0.1);
        assert!(matches!(
            night_easter.apply(&mut nf, -0.78, true),
            Some(Prop::Firefly { .. })
        ));

        let mut easter = Easter {
            warmup: 0.,
            cooldown: 0.,
            dream_wait: 0.,
            dream_gap: DREAM_INTERVAL,
            current: Some((Kind::Butterfly, 0.5)),
            rolled_sit: false,
            force_trigger: false,
        };
        assert!(easter.active());
        assert!(!easter.update(Clip::Sit, 3.0, 1. / 60., false));
        assert!(!easter.active());
    }

    #[test]
    fn idle_easter_rolls_once_per_sit_with_quiet_skips() {
        let mut triggered = 0usize;
        let mut skipped = 0usize;
        for _ in 0..100 {
            let mut e = Easter {
                warmup: 0.,
                cooldown: 0.,
                ..Default::default()
            };
            if e.update(Clip::Sit, 2.5, 1. / 60., true) {
                triggered += 1;
            } else {
                skipped += 1;
                // 同一次落座跳过后不再重复抽签。
                for _ in 0..10 {
                    assert!(!e.update(Clip::Sit, 3.0, 1. / 60., true));
                }
            }
        }
        assert!(
            triggered > 0 && skipped > 0,
            "expected mixed triggers and quiet skips across 100 sits: triggered={triggered} skipped={skipped}"
        );
    }
}
