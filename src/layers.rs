//! 在基础动作上叠加拍击、抓球和喵叫，再用指针目标修正双爪的落点。
use crate::chase::Chase;
use crate::rig::{
    Clip::{self, *},
    Frame, SIN, smooth,
};
use std::collections::VecDeque;

/// 原版挥爪在整个周期的 40% 命中，爪尖相对身体中心前伸 41.8 单位。
const HIT: f32 = 0.4;
const REACH: f32 = 41.8;

struct Strike {
    side: Clip,
    phase: f32,
    /// 命中后锁住目标，鼠标继续移动时爪子不会跟着滑走。
    hit: Option<(f32, f32)>,
    moving: f32,
}

#[derive(Default)]
struct Grab {
    /// 夹持高度为骨架单位，底部偏移为桌面逻辑像素。
    height: f32,
    dy: f32,
    phase: f32,
    weight: f32,
}

#[derive(Default)]
pub struct Layers {
    strike: Option<Strike>,
    queue: VecDeque<Clip>,
    grab: Grab,
    /// 喵叫的动作进度和持续时间，连续调节音量时保留颤动相位。
    voice: Option<(f32, f32)>,
    pub grip: Option<(f64, f64, f64)>,
    pub yaw: f64,
}

impl Layers {
    /// 按原版优先级报告动作，基础步态在拍击和抓球期间独立推进。
    pub fn state(&self, base: Clip, held: bool) -> Clip {
        if let Some(hit) = &self.strike {
            hit.side
        } else if held {
            Stretch
        } else if self.voice.is_some() {
            Meow
        } else {
            base
        }
    }

    pub fn busy(&self) -> bool {
        self.strike.is_some() || !self.queue.is_empty() || self.grab.weight > 0.01
    }
    pub fn calling(&self) -> bool {
        self.voice.is_some_and(|(t, _)| t < 0.5)
    }
    pub fn voice_time(&self) -> f32 {
        self.voice.map_or(0., |(_, clock)| clock)
    }
    pub fn meowing(&self) -> bool {
        self.voice.is_some()
    }

    /// 返回当前拍击进度与是否仍有后续连击排队，供起跳扑击与退步衔接使用。
    /// @return `(phase, has_queued)`，无拍击时为 `None`
    pub fn strike_progress(&self) -> Option<(f32, bool)> {
        self.strike
            .as_ref()
            .map(|hit| (hit.phase, !self.queue.is_empty()))
    }

    /// 冲刺时保留最近三次输入，连击时保留前两次和最新一次。
    pub fn press(&mut self, side: Clip) {
        if self.queue.len() == 3 {
            if self.strike.is_some() {
                self.queue.pop_back();
            } else {
                self.queue.pop_front();
            }
        }
        self.queue.push_back(side);
    }
    pub fn grab(&mut self, height: f64, dy: f64) {
        self.strike = None;
        self.queue.clear();
        self.grab.height = height as f32;
        self.grab.dy = dy as f32;
    }

    /// 取消当前正在排队的单爪拍击，避免与三连点双爪喵喵拳叠加过伸。
    pub fn cancel_strike(&mut self) {
        self.strike = None;
        self.queue.clear();
    }
    pub fn offset(&self) -> f32 {
        self.grab.dy
    }

    /// 连续音量事件重用开口幅度。闭嘴阶段反查同样幅度的张嘴相位。
    pub fn meow(&mut self) {
        let (t, _) = self.voice.get_or_insert((0., 0.));
        if *t > 0.72 {
            let open = voice_level(*t);
            let (mut lo, mut hi) = (0.05, 0.17);
            for _ in 0..12 {
                let mid = (lo + hi) * 0.5;
                if voice_level(mid) < open {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            *t = lo;
        } else {
            *t = t.min(0.17);
        }
    }

    /// 接近目标时才抬爪。返回是否切换至连击的下一次拍击。
    pub fn strike(&mut self, pose: &mut Frame, chase: &Chase, moving: bool, dt: f32) -> bool {
        let walking = if moving { 1. } else { 0. };
        if self.strike.is_none()
            && chase.can_hit()
            && let Some(side) = self.queue.pop_front()
        {
            self.strike = Some(Strike {
                side,
                phase: 0.,
                hit: None,
                moving: walking,
            });
        }
        let Some(hit) = &mut self.strike else {
            return false;
        };
        // 1. 收爪略快于抬爪，连击缩短间隔，但每次命中至少展示一帧。
        let rate = if self.queue.is_empty() { 1. } else { 1.7 };
        hit.phase += dt / hit.side.duration() * rate * if hit.phase < HIT { 1. } else { 1.25 };
        let mut chained = false;
        if hit.phase >= HIT && hit.hit.is_none() {
            hit.hit = Some(chase.ground());
        } else if hit.phase > HIT + 0.08
            && let Some(side) = self.queue.pop_front()
        {
            *hit = Strike {
                side,
                phase: 0.1,
                hit: None,
                moving: walking,
            };
            chained = true;
        }
        if hit.phase >= 1. {
            self.strike = None;
            return false;
        }
        // 2. 拍击爪用完整轨迹，其余关节只叠加相对初始姿势的差量，保留迈步。
        hit.moving += (walking - hit.moving) * (1. - (-dt / 0.05).exp());
        let v = hit.moving;
        let t = hit.phase;
        let strength = smooth(t / 0.1) * (1. - smooth((t - 0.76) / 0.24));
        let active = [hit.side != Right, hit.side != Left, false, false];
        let paw = hit.side.oriented(t, chase.yaw).channels();
        let rest = hit.side.oriented(0., chase.yaw).channels();
        let mut base = pose.channels();
        for (i, b) in base.iter_mut().enumerate() {
            let weight = match i {
                0..=7 => 1. - 0.6 * v,
                8..=11 => 1. - 0.55 * v,
                12..=15 => 1. - 0.3 * v,
                26..=41 => {
                    let leg = if i >= 38 { i - 38 } else { (i - 26) / 3 };
                    if active[leg] {
                        *b += (paw[i] - *b) * strength;
                        continue;
                    }
                    1. - v
                }
                60 | 63 | 65..=67 => continue,
                54..=58 | 61 | 64 | 68 => 1.,
                _ => 1. - 0.15 * v,
            };
            *b += (paw[i] - rest[i]) * weight;
        }
        *pose = Frame::from_channels(base);
        chained
    }

    /// 接近球后双爪逐渐接管，松手后权重自然衰减。喵叫可以叠加到其他动作。
    pub fn overlay(&mut self, p: &mut Frame, chase: &Chase, held: bool, dt: f32) -> [bool; 2] {
        // 1. 球离身体过远时先追球，指针回到抓取范围后抬爪。
        let g = &mut self.grab;
        if held || g.weight > 0. {
            let (x, z) = chase.body();
            let (tx, tz) = chase.ground();
            let near = !chase.dashing() && (tx - x).hypot(tz - z) < REACH + 34.;
            let goal = if held && near { 1. } else { 0. };
            g.weight += (goal - g.weight) * (1. - (-dt / 0.075).exp());
            g.phase = (g.phase + dt / Stretch.duration()).fract();
            if !held && g.weight < 0.01 {
                *g = Grab::default();
            } else {
                let mut pose = Stretch.frame(g.phase);
                // 原版球半径为 17，抓取高度为半径的 1.45 倍，拖动中调整缩放时补偿高度。
                let dh = g.height - 17. * 1.45;
                let ratio = (g.height / 34.).clamp(0., 1.) - 17. * 1.45 / 34.;
                pose.pelvis.1 -= 2. * ratio;
                pose.chest.1 += 8. * ratio;
                pose.head.1 += 27. * ratio;
                pose.head.2 -= 9. * ratio;
                pose.angles.1 -= 2_f32.to_radians() * ratio;
                let w = g.weight;
                p.pelvis = p.pelvis.mix(pose.pelvis, 0.85 * w);
                p.pelvis_roll += (pose.pelvis_roll - p.pelvis_roll) * 0.85 * w;
                p.chest = p.chest.mix(pose.chest, 0.9 * w);
                p.chest_roll += (pose.chest_roll - p.chest_roll) * 0.9 * w;
                p.head = p.head.mix(pose.head, 0.9 * w);
                p.angles = p.angles.mix(pose.angles, 0.9 * w);
                for (v, b) in p.ears.iter_mut().zip(pose.ears) {
                    *v += (b - *v) * w;
                }
                for (v, b) in p.tail.iter_mut().zip(pose.tail) {
                    *v += (b - *v) * 0.9 * w;
                }
                for i in 0..2 {
                    pose.paws[i].1 += dh;
                    pose.paws[i].0 -= ratio * if i == 0 { 1. } else { -1. };
                    p.paws[i] = p.paws[i].mix(pose.paws[i], w);
                    p.curl[i] += (pose.curl[i] - p.curl[i]) * w;
                    p.paws[i + 2].2 -= 5. * w;
                }
            }
        }
        // 2. 嘴、耳朵和尾巴随喵叫抬起，不覆盖原本的四肢轨迹。
        if let Some((t, clock)) = &mut self.voice {
            *t += dt / Meow.duration();
            *clock += dt;
            if *t >= 1. {
                self.voice = None;
            } else {
                meow_pose(p, *t, *clock);
            }
        }
        if let Some(hit) = &self.strike {
            [hit.side != Right, hit.side != Left]
        } else {
            [g.weight > 0.02; 2]
        }
    }

    /// 将目标偏移限制在可伸爪范围内，前爪和胸部按同一偏移联动，输出球的地面锚点。
    pub fn reach(&mut self, p: &mut Frame, chase: &Chase, scale: f32, active: [bool; 2]) {
        self.grip = None;
        self.yaw = (p.yaw + chase.yaw) as f64;
        if !active[0] && !active[1] {
            return;
        }
        let (x, z) = chase.body();
        let (s, c) = chase.yaw.sin_cos();
        let mut target = chase.ground();
        let mut lateral = 0.;
        let mut weight = self.grab.weight;
        let mut chest = 0.30;
        if let Some(hit) = &self.strike {
            if hit.side != Both {
                lateral = if hit.side == Left { 5. } else { -5. };
            }
            target = hit.hit.unwrap_or(target);
            weight = smooth((hit.phase - 0.12) / (HIT - 0.12))
                * (1. - smooth((hit.phase - 0.56) / 0.30));
            chest = 0.25;
        }
        let (bx, bz) = (x + lateral * c + REACH * s, z - lateral * s + REACH * c);
        let (mut dx, mut dz) = (target.0 - bx, target.1 - bz);
        let limit = (26. / dx.hypot(dz)).min(1.);
        dx *= limit;
        dz *= limit;
        if self.strike.is_none() {
            self.grip = Some((
                ((bx + dx) * scale) as f64,
                ((bz + dz) * scale * SIN) as f64,
                weight as f64,
            ));
        }
        let (sin, cos) = (self.yaw as f32).sin_cos();
        for (foot, enabled) in p.paws.iter_mut().zip(active) {
            if enabled {
                foot.0 += (dx * cos - dz * sin) * weight;
                foot.2 += (dx * sin + dz * cos) * weight;
            }
        }
        p.chest.0 += (dx * c - dz * s) * weight * chest;
        p.chest.2 += (dx * s + dz * c) * weight * chest;
    }
}

fn voice_level(t: f32) -> f32 {
    let distance = ((t - 0.03) / 0.05).abs().min(1.);
    smooth((t - 0.03) / 0.14) * (1. - smooth((t - 0.72) / 0.23))
        - 0.08 * (1. + (distance * std::f32::consts::PI).cos())
}

/// 原版默认音量事件的抬头、张嘴和颤动曲线。
fn meow_pose(p: &mut Frame, t: f32, clock: f32) {
    let v = voice_level(t);
    let open = v.max(0.);
    p.pelvis.1 -= 1.5 * v;
    p.chest.1 += 3. * v;
    p.chest.2 += 1.5 * v;
    p.head.0 += 0.5 * open * (clock * 67.).sin();
    p.head.1 += 6. * v;
    p.head.2 += 3. * v;
    p.angles.1 -= 19_f32.to_radians() * v;
    p.angles.2 += 1.6_f32.to_radians() * open * (clock * 53.).sin();
    for (ear, angle) in p.ears.iter_mut().zip([20_f32, 16., 20., 16.]) {
        *ear += angle.to_radians() * v;
    }
    p.tail[0] += 16_f32.to_radians() * v;
    p.tail[2] -= 22_f32.to_radians() * v;
    p.face[10] = p.face[10].max(open * (1. + 0.07 * (clock * 41.).sin()));
    p.face[1] = p.face[1].max(smooth((v - 0.3) / 0.4));
    p.face[12] = open;
    p.loud = 1.;
}

/// 原版用短时速度和阻尼弹簧的速度差模拟身体惯性。
#[derive(Default)]
struct Lag {
    speed: f32,
    delayed: f32,
    acceleration: f32,
}
impl Lag {
    fn step(&mut self, input: f32, dt: f32) {
        self.speed += (input - self.speed) * (1. - (-dt / 0.03).exp());
        self.acceleration += ((self.speed - self.delayed) * 300. - self.acceleration * 17.) * dt;
        self.delayed += self.acceleration * dt;
    }
}

#[derive(Default)]
pub struct Follow {
    x: Lag,
    z: Lag,
    /// 尾巴在转身时滞后，头和眼睛则朝指针预测位置看。
    turn: f32,
    sway: f32,
    weight: f32,
    yaw: f32,
    eyes: [f32; 2],
}
impl Follow {
    /// 原版在动作混合后、确定支撑爪前叠加视线和惯性，防止逐帧累积偏移。
    pub fn apply(&mut self, p: &mut Frame, chase: &Chase, clip: Clip, hit: bool, dt: f32) {
        // 1. 每帧积分四次，沿前进方向和侧向分别限制身体倾斜。
        let active = matches!(clip, Idle | Walk | Run);
        let influence = match clip {
            Idle | Walk | Run => 1.,
            Sit | Loading => 0.25,
            _ => 0.,
        };
        self.weight += (influence - self.weight) * (1. - (-dt / 0.09).exp());
        let w = self.weight;
        let step = dt * 0.25;
        let (vx, vz) = chase.velocity();
        for _ in 0..4 {
            self.x.step(vx, step);
            self.z.step(vz, step);
            self.sway += ((chase.angular_speed().clamp(-9., 9.) * 0.075 - self.turn) * 210.
                - self.sway * 13.)
                * step;
            self.turn += self.sway * step;
        }
        let (s, c) = chase.yaw.sin_cos();
        let (dx, dz) = (self.x.delayed - self.x.speed, self.z.delayed - self.z.speed);
        let soft = |x: f32, limit: f32| limit * (x / limit).tanh();
        let forward = soft((dx * s + dz * c) * 0.02, 6.) * w;
        let side = soft((dx * c - dz * s) * 0.016, 4.) * w;
        p.pelvis.2 += forward * 0.4;
        p.chest.2 += forward * 0.8;
        p.head.2 += forward * 1.35;
        p.head.1 -= forward.abs() * 0.3;
        p.chest.1 -= forward.abs() * 0.15;
        p.angles.1 += forward * 0.022;
        p.pelvis.0 += side * 0.3;
        p.chest.0 += side * 0.6;
        p.head.0 += side * 1.1;
        p.angles.2 -= side * 0.02;
        for i in [0, 2] {
            p.ears[i] += (-forward).max(0.) * 0.02;
        }
        let turn = soft(self.turn, 0.75) * w;
        p.tail[1] -= turn * 0.6;
        p.tail[3] -= turn * 1.5;
        p.tail[2] += soft(forward * 0.05, 0.3);
        // 2. 预测 120 毫秒后的目标，向后急转时先用眼睛看，限制头部扭转幅度。
        let (x, z) = chase.body();
        let (tx, tz) = chase.ground();
        let (vx, vz) = chase.look_velocity();
        let (dx, dz) = (tx + vx * 0.12 - x, tz + vz * 0.12 - z);
        let dist = dx.hypot(dz);
        let (angle, h, v) = if active && dist > 0.5 * REACH {
            let a = dx.atan2(dz) - chase.yaw;
            let a = a.sin().atan2(a.cos());
            (
                a.clamp(-0.85, 0.85) * if a.abs() > 2.6 { 0.3 } else { 1. },
                (a * 1.4).clamp(-1., 1.),
                -((REACH - dist) / REACH).clamp(0., 0.6) - if hit { 0.35 } else { 0. },
            )
        } else {
            (0., 0., 0.)
        };
        let t = 1. - (-dt / 0.055).exp();
        self.yaw += (angle * 0.8 - self.yaw) * t;
        p.angles.0 += self.yaw * w;
        p.angles.2 -= self.yaw * 0.12 * w;
        for (i, a) in [h, v].into_iter().enumerate() {
            self.eyes[i] += (a - self.eyes[i]) * t;
            p.face[3 + i] = (p.face[3 + i] + self.eyes[i] * w).clamp(-1., 1.);
        }
    }
}
