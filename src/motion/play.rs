//! 短互动只改变本帧骨架，黑点、追逐位置和点击目标始终使用真实指针。
use super::*;

/// 同一时间只占用一组四肢，避免短互动之间动作打架。
#[derive(Clone, Copy, Debug)]
enum Act {
    /// 压低肩膀靠近静止的黑点
    Stalk,
    /// 被发现后坐下舔爪，参数为开始掩饰时的潜行秒数
    Groom(f32),
    /// 扑空后转身坐下，尾巴拍地
    Sulk,
}

#[derive(Default)]
pub(super) struct Play {
    /// 当前独占前爪的短动作
    act: Option<Act>,
    /// 动作经过的秒数
    time: f32,
    /// 外部输入打断后的剩余混合权重
    weight: f32,
    /// 惯用爪和重心转移方向，正值表示左前爪
    side: f32,
    /// 距上个输入点的时钟参照，单位秒
    last: Option<f64>,
    /// 一次长距离水平逗引的净位移
    stroke: f32,
    /// 连续大幅折返次数
    reversals: u8,
    /// 第一次长折返的时间，避免累计普通横移
    first_turn: f64,
    /// 上次真实扑空的时间
    missed: Option<f64>,
    /// 扑空或反复逗引后，等待猫停稳的截止时间
    sulk_until: f64,
    /// 各动作之间的最早再次起势时刻
    ready: f64,
    /// 正常办公时不要每次停下都潜行
    next_stalk: f64,
    /// 自上次动作后走过足够距离，允许一次潜行
    walked: f32,
    /// 动作中指针位移，微抖不打断
    moved: (f32, f32),
}

impl Play {
    /// 是否需要保留活动帧率并推迟普通待机动作。
    pub(super) fn active(&self) -> bool {
        self.act.is_some()
    }

    /// 清除点击、特殊光标或动作开始前的手势，不重置已记录的扑空次数。
    pub(super) fn clear_path(&mut self) {
        self.walked = 0.;
        self.last = None;
        self.stroke = 0.;
        self.sulk_until = 0.;
        self.reversals = 0;
    }

    /// 按单调时钟识别大幅逗引与潜行前移动，不保存路径。
    /// @param dx 水平增量，单位逻辑像素
    /// @param dy 垂直增量，单位逻辑像素
    /// @param now 输入时间，单位秒
    pub(super) fn track(&mut self, dx: f32, dy: f32, now: f64) {
        // 1. 跟踪尚未结束的短动作，丢弃停顿前的速度和无效折返。
        self.moved.0 += dx;
        self.moved.1 += dy;
        let dt = self
            .last
            .replace(now)
            .map_or(1., |t| (now - t).max(0.) as f32);
        if dt > 0.36 || dy.abs() > 75. || (self.reversals > 0 && now - self.first_turn > 1.15) {
            self.stroke = 0.;
            self.reversals = 0;
        }
        self.walked = (self.walked + dx.hypot(dy)).min(100.);
        // 2. 只统计长距离折返，轻抚和快速转晕仍交给原来的手势识别。
        if dx * self.stroke < 0. && dx.abs() >= 1. {
            if self.stroke.abs() >= 205. {
                if self.reversals == 0 {
                    self.first_turn = now;
                }
                self.reversals = self.reversals.saturating_add(1);
            } else if self.stroke.abs() >= 18. {
                self.reversals = 0;
            }
            self.stroke = 0.;
        }
        self.stroke += dx;
        if self.reversals >= 2 && self.stroke.abs() >= 205. {
            self.sulk_until = now + 1.15;
            self.reversals = 0;
        }
    }

    /// 短时间内两次扑空才会闹脾气。
    /// @param now 本次着陆时间，单位秒
    pub(super) fn miss(&mut self, now: f64) {
        if self
            .missed
            .replace(now)
            .is_some_and(|last| now - last < 16.)
        {
            self.sulk_until = now + 1.45;
            self.missed = None;
        }
    }

    /// 从当前追逐姿势起势，消耗本次输入，避免一次甩动连续触发多个动作。
    /// @param act 即将播放的动作
    /// @param side 主动爪方向
    fn begin(&mut self, act: Act, side: f32) {
        self.act = Some(act);
        self.side = side;
        self.time = 0.;
        self.weight = 1.;
        self.moved = (0., 0.);
        self.clear_path();
    }
}

impl Cat {
    /// 选择短动作并独立推进时钟，输入抢占时只淡出姿态偏移。
    /// @param dt 上一帧到本帧的秒数
    /// @param now 单调时间，单位秒
    /// @param scale 猫身缩放比例
    /// @param free 追逐之外的交互是否空闲
    /// @param room 指针四周是否留有落脚空间
    pub(super) fn advance_play(&mut self, dt: f32, now: f64, scale: f32, free: bool, room: bool) {
        if self.lock_mode || (!self.behaviors.hunt && !self.behaviors.easter && !self.play.active())
        {
            return;
        }
        let (x, y) = self.position(scale);
        let p = &mut self.play;
        let allowed = free
            && !self.hunt.active()
            && self.bug_pounce.is_none()
            && self.flurry <= 0.
            && matches!(self.clip, Idle | Sit | Walk | Run)
            && self.intro.is_none();
        let normal = self.cursor_shape == CursorShape::Default;
        // 1. 优先响应真实输入。潜行被发现时先看开，再缩爪；甩远则立即追。
        if let Some(act) = p.act {
            p.time += dt;
            let moved = p.moved.0.hypot(p.moved.1);
            if matches!(act, Act::Stalk)
                && allowed
                && normal
                && (3.0..65.).contains(&moved)
                && p.weight == 1.
                && p.time > 0.13
            {
                p.begin(Act::Groom(p.time), p.side);
                return;
            }
            let (duration, interrupted) = match act {
                Act::Stalk => (
                    1.2,
                    !allowed || !normal || moved >= 65. || self.scroll_react.active(),
                ),
                Act::Groom(_) => (
                    0.94,
                    !allowed || !normal || moved > 32. || self.scroll_react.active(),
                ),
                Act::Sulk => (
                    1.70,
                    !allowed || !normal || moved > 12. || self.scroll_react.active(),
                ),
            };
            let enabled = match act {
                Act::Stalk | Act::Groom(_) => self.behaviors.hunt,
                Act::Sulk => self.behaviors.easter,
            };
            if interrupted || !enabled || p.weight < 1. {
                p.weight = (p.weight
                    - dt / if matches!(act, Act::Sulk) {
                        0.21
                    } else {
                        0.115
                    })
                .max(0.);
            }
            if p.time >= duration || p.weight == 0. {
                p.act = None;
                p.ready = now + 0.32;
                if matches!(act, Act::Stalk | Act::Groom(_)) {
                    p.next_stalk = now + 16.;
                }
                p.clear_path();
            }
            return;
        }
        // 2. 等追上指针再接短动作，优先闹脾气转身，再尝试潜行。
        if !allowed || now < p.ready || !matches!(self.clip, Idle | Sit) || self.chase.dashing() {
            return;
        }
        let (s, c) = self.yaw.sin_cos();
        let side = if (self.target.0 - x) * c - (self.target.1 - y) * s / SIN >= 0. {
            1.
        } else {
            -1.
        };
        if normal && room && !self.scroll_react.active() && self.idle > 0.085 {
            if self.behaviors.easter && now < p.sulk_until {
                p.begin(
                    Act::Sulk,
                    if self.yaw.abs() > 0.15 {
                        self.yaw.signum()
                    } else {
                        side
                    },
                );
            } else if self.behaviors.hunt
                && now >= p.next_stalk
                && p.walked >= 68.
                && (0.365..0.86).contains(&self.idle)
                && p.last.is_some_and(|t| now - t < 1.45)
                && !self.chase.turning()
            {
                p.begin(Act::Stalk, side);
            }
        }
    }

    /// 在足底锁定之后调整身体和爪尖，交给原骨架求解肘、膝和肉垫。
    /// @param f 只供当前帧绘制的骨架
    pub(super) fn apply_play(&self, f: &mut Frame) {
        // 视线先转向黑点，压低肩胛再由后脚蹬地，身体起跑时再抬头。足底继续由步态求解。
        if let Some((age, turn)) = self.chase.windup() {
            let turn = turn.clamp(-1., 1.);
            let look = smooth(age / 0.047) * smooth((0.18 - age) / 0.10);
            let coil = smooth((age - 0.035) / 0.077) * smooth((0.217 - age) / 0.105);
            let push = pulse(age, 0.176, 0.081);
            f.angles.0 += turn * 0.52 * look;
            f.face[3] += (turn * 0.81 - f.face[3]) * look;
            f.ears[0] += 0.26 * look;
            f.ears[2] += 0.26 * look;
            f.pelvis.1 -= 5.9 * coil;
            f.pelvis.2 -= 3.7 * coil;
            f.chest.1 -= 8.3 * coil - 1.7 * push;
            f.head.1 -= 5.9 * coil;
            f.chest.2 += 3.4 * push;
            f.head.2 += 4.1 * push;
            f.tail[0] -= 0.43 * coil;
            f.tail[3] -= 0.32 * turn * push;
        }
        let p = &self.play;
        let Some(act) = p.act else {
            return;
        };
        let (t, w, side) = (p.time, smooth(p.weight), p.side);
        let paw = usize::from(side < 0.);
        match act {
            Act::Stalk => stalk(f, t, side, w),
            Act::Groom(caught) => {
                // 1. 保留被发现时的伏低幅度，先扭头移开视线，再把重心移到后腿。
                stalk(f, caught, side, w * smooth(1. - t / 0.19));
                let sit = w * smooth(t / 0.24) * smooth((0.94 - t) / 0.23);
                seated(f, sit);
                let look = w * pulse(t, 0.16, 0.16);
                f.yaw -= self.yaw * 0.38 * sit;
                f.angles.0 -= side * 0.58 * look;
                f.ears[2 * paw] += 0.48 * look;
                // 2. 爪尖等到嘴边再伸舌，抬头后才放下爪子。
                let lift = w * smooth((t - 0.10) / 0.21) * smooth((0.88 - t) / 0.2);
                let lick = pulse(t, 0.445, 0.105) + 0.82 * pulse(t, 0.635, 0.10);
                f.chest.0 -= side * 2. * lift;
                f.head = f.head.mix(Point(side, 53. - 4. * lick, 13.), lift);
                f.angles = f
                    .angles
                    .mix(Point(side * 0.48, 0.06 + 0.16 * lick, -side * 0.12), lift);
                f.paws[paw] = f.paws[paw].mix(Point(side * 12., 27. + 4.5 * lick, 28.), lift);
                f.curl[paw] += 0.42 * lift;
                f.face[0] *= 1. - lift;
                f.face[1] += 0.8 * lift;
                f.face[10] = 0.95 * lift * lick;
            }
            Act::Sulk => {
                // 1. 头先转，四脚交替抬起绕后腰转身，坐稳后才甩尾。
                let turn = w * smooth((t - 0.07) / 0.46) * smooth((1.70 - t) / 0.43);
                let sit = w * smooth((t - 0.38) / 0.27) * smooth((1.39 - t) / 0.25);
                seated(f, sit);
                f.yaw += (side * 2.85 - f.yaw) * turn;
                f.angles.0 += side * 0.57 * w * (pulse(t, 0.16, 0.16) - pulse(t, 1.28, 0.21));
                for (i, delay) in [0., 0.10, 0.22, 0.30].into_iter().enumerate() {
                    f.paws[i].1 +=
                        6. * w * (pulse(t, 0.16 + delay, 0.115) + pulse(t, 1.35 + delay, 0.11));
                }
                // 2. 两次拍地的力度不同，尾根先落，尾尖随后弹起。
                let lift = pulse(t, 0.72, 0.14) + 0.74 * pulse(t, 1.05, 0.12);
                let tip = pulse(t, 0.80, 0.14) + 0.74 * pulse(t, 1.13, 0.12);
                f.tail[0] += (0.74 * lift - f.tail[0]) * sit;
                f.tail[6] += (1. - lift - f.tail[6]) * sit;
                f.tail[1] += (side * 0.84 - f.tail[1]) * sit;
                f.tail[2] += (0.81 * tip - f.tail[2]) * sit;
                f.ears[0] -= 0.35 * sit;
                f.ears[2] -= 0.35 * sit;
            }
        }
    }
}

/// 以平滑起落的短脉冲表现一次发力，端点的速度为零。
/// @param t 当前动作秒数
/// @param peak 发力峰值秒数
/// @param radius 单侧起落时长
/// @return 当前力度，范围 0 到 1
fn pulse(t: f32, peak: f32, radius: f32) -> f32 {
    smooth(1. - (t - peak).abs() / radius)
}

/// 只借用坐姿的承重骨架，保留当前头、尾和表情。
/// @param f 当前绘制用骨架
/// @param amount 坐下权重
fn seated(f: &mut Frame, amount: f32) {
    let sit = Sit.frame(0.25);
    f.pelvis = f.pelvis.mix(sit.pelvis, amount);
    f.chest = f.chest.mix(sit.chest, amount);
    f.head = f.head.mix(sit.head, amount);
    for i in 0..4 {
        f.paws[i] = f.paws[i].mix(sit.paws[i], amount);
    }
}

/// 潜行先压低双肩，再小步探爪，后腿保持支撑。
/// @param f 当前绘制用骨架
/// @param t 潜行秒数
/// @param side 先行一侧
/// @param weight 与原有步态的混合权重
fn stalk(f: &mut Frame, t: f32, side: f32, weight: f32) {
    // 1. 两爪交错试探，脚离地时肩膀往另一侧偏移。
    let w = weight * smooth(t / 0.31) * smooth((1.2 - t) / 0.3);
    let mut lean = 0.;
    for (i, k) in [1., -1.].into_iter().enumerate() {
        let step = smooth((t - if side == k { 0.16 } else { 0.48 }) / 0.30);
        let lift = 4. * step * (1. - step);
        lean -= k * lift;
        f.paws[i].1 += 4.8 * lift * w;
        f.paws[i].2 += 8. * step * w;
    }
    // 2. 头留在肩膀前方，臀部微抬，尾尖轻摆。
    f.chest.0 += 2.8 * lean * w;
    f.chest.1 -= 8. * w;
    f.chest.2 += 4. * w;
    f.head.1 -= 11. * w;
    f.head.2 += 5. * w;
    f.pelvis.1 += 1.8 * w;
    f.tail[0] -= 0.48 * w;
    f.tail[3] += 0.51 * w * (13. * t).sin();
    f.pupil = f.pupil.max(0.93 * w);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 以固定帧率输入相同的指针轨迹，检查真实追逐与动作的衔接。
    /// @param hz 每秒推进帧数
    /// @param seconds 回放秒数
    /// @param input 每帧推进前注入的操作，时间以开场即将结束时为零
    /// @param observe 推进后核对可见姿态
    fn replay(
        hz: u32,
        seconds: f64,
        mut input: impl FnMut(&mut Cat, f64),
        mut observe: impl FnMut(&Cat, &Pose),
    ) {
        let mut cat = Cat::new(540., 430., 0.55);
        let dt = 1. / hz as f64;
        for n in 1..=((seconds + 0.82) * hz as f64) as u32 {
            let now = n as f64 * dt;
            if now >= 0.82 {
                input(&mut cat, now - 0.82);
            }
            let pose = cat.advance(dt, now, 1500., 940., 0.55, false);
            assert!(
                pose.joints
                    .iter()
                    .all(|p| p.0.is_finite() && p.1.is_finite() && p.2.is_finite())
            );
            observe(&cat, &pose);
        }
    }

    #[test]
    fn flick_turns_before_sprinting_and_brakes_at_the_live_target() {
        // 同一条 90 毫秒的高速轨迹，既不能被指针拽走，也不能在远处僵住。
        for hz in [60, 120, 240] {
            let dt = 1. / hz as f64;
            for direction in 0..8 {
                let (dy, dx) = (direction as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                let mut cat = Cat::new(600., 410., 0.55);
                for n in 1..=2 * hz {
                    cat.advance(dt, n as f64 * dt, 1920., 1200., 0.55, false);
                }
                let initial = cat.position(0.55);
                let yaw = cat.chase.yaw;
                let mut last = initial;
                let mut peak = 0_f32;
                let mut distances = [0.; 3];
                let mut turned = false;
                let mut ms = 1;
                for n in 1..=hz {
                    let t = n as f64 * dt;
                    // 让 1000 Hz 鼠标在一帧内多次上报，斜向与竖向同样先蓄力。
                    while ms <= 90 && ms * hz <= n * 1000 {
                        let d = 312. * smooth(ms as f32 / 90.);
                        let target = (600. + d * dx, 410. + d * dy);
                        cat.moved(target.0, target.1, false, 2. + ms as f64 * 0.001);
                        assert_eq!(cat.target, target);
                        ms += 1;
                    }
                    cat.advance(dt, 2. + t, 1920., 1200., 0.55, false);
                    let pos = cat.position(0.55);
                    let progress = (pos.0 - initial.0).hypot(pos.1 - initial.1);
                    let speed = (pos.0 - last.0).hypot(pos.1 - last.1) * hz as f32;
                    peak = peak.max(speed);
                    if t <= 0.102 {
                        distances[0] = progress;
                        turned |= (cat.chase.yaw - yaw).abs() > 0.08;
                    } else if t <= 0.4 {
                        distances[1] = progress;
                    } else {
                        distances[2] = progress;
                    }
                    last = pos;
                }
                let [watch, run, rest] = distances;
                assert!(
                    (direction != 0 || turned)
                        && watch < 16.
                        && (45.0..220.0).contains(&run)
                        && rest > 205.
                        && peak < 1150.,
                    "{hz} Hz direction={direction}, turned={turned}, travel={distances:?} peak={peak}"
                );
            }
        }
    }

    #[test]
    fn quick_return_stays_near_takeoff_and_slow_drift_needs_no_windup() {
        for hz in [60, 240] {
            let dt = 1. / hz as f64;
            for quick in [true, false] {
                let mut cat = Cat::new(600., 410., 0.55);
                for n in 1..=2 * hz {
                    cat.advance(dt, n as f64 * dt, 1920., 1200., 0.55, false);
                }
                let start = cat.position(0.55);
                let mut far = 0_f32;
                for n in 1..=hz {
                    let t = n as f64 * dt;
                    let dx = if quick {
                        312. * smooth(1. - (1. - (t / 0.065).min(2.) as f32).abs())
                    } else {
                        210. * t as f32
                    };
                    cat.moved(600. + dx, 410., false, 2. + t);
                    cat.advance(dt, 2. + t, 1920., 1200., 0.55, false);
                    if !quick {
                        assert!(cat.chase.windup().is_none());
                    }
                    let pos = cat.position(0.55);
                    far = far.max((pos.0 - start.0).hypot(pos.1 - start.1));
                }
                assert!(
                    if quick { far < 29. } else { far > 90. },
                    "{hz} Hz quick={quick} far={far}"
                );
            }
        }
    }

    #[test]
    fn discovered_stalk_licks_then_yields_to_chase() {
        for hz in [60, 240] {
            let (mut stalk, mut lick, mut released) = (false, false, false);
            replay(
                hz,
                2.1,
                |cat, t| {
                    let x = if t > 1.76 {
                        1010.
                    } else if t > 1.2 {
                        660.
                    } else {
                        540. + 106. * (t / 0.29).min(1.) as f32
                    };
                    cat.moved(x, 430., false, t + 0.82);
                },
                |cat, pose| {
                    stalk |= matches!(cat.play.act, Some(Act::Stalk));
                    lick |= matches!(cat.play.act, Some(Act::Groom(_))) && pose.face[10] > 0.6;
                    released |= lick && !cat.play.active() && matches!(cat.clip, Walk | Run);
                },
            );
            assert!(
                stalk && lick && released,
                "{hz} stalk={stalk} lick={lick} released={released}"
            );
        }
    }

    #[test]
    fn wide_feints_or_two_recent_misses_turn_the_cat_away() {
        let mut play = Play::default();
        play.miss(8.);
        play.miss(25.);
        assert_eq!(play.sulk_until, 0.);
        play.miss(29.);
        assert!(play.sulk_until > 29.);
        for hz in [60, 240] {
            let (mut away, mut returned) = (false, false);
            replay(
                hz,
                3.3,
                |cat, t| {
                    let d = (t / 0.258).min(3.);
                    cat.moved(
                        540. + 259. * (1. - (1. - d % 2.).abs()) as f32,
                        430.,
                        false,
                        t + 0.82,
                    );
                },
                |cat, _| {
                    if matches!(cat.play.act, Some(Act::Sulk)) && cat.play.time > 0.65 {
                        let mut f = Idle.oriented(0., cat.yaw);
                        f.yaw = cat.yaw;
                        cat.apply_play(&mut f);
                        away |= f.yaw.cos() < -0.88;
                    }
                    returned |= away && !cat.play.active();
                },
            );
            assert!(away && returned, "{hz}");
        }
    }
}
