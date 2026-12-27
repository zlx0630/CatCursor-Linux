//! 光标形态驱动的实时三维骨架互动：拒绝静态贴画，每态都包含连续呼吸、视线和肢体节奏。
use crate::chase::Chase;
use crate::cursor::CursorShape;
use crate::rig::{Frame, Point, Prop, SIN, smooth};
use std::f32::consts::{PI, TAU};

#[derive(Default)]
pub struct Interact {
    /// 当前正在混合生效的光标形态。
    active: CursorShape,
    /// 当前形态的混合权重，范围 [0, 1]。
    weight: f32,
    /// 连续驱动呼吸、流口水、扭屁股、拨毛球和炸毛抖动的局部时钟（秒）。
    clock: f32,
    /// 地上口水潭随滴落持续扩大的累计量，停留在输入框期间不断增长，移开后清干净。
    drool_pool: f32,
    /// 平滑后的屏幕指针速度，供窗口缩放/移动时身体跟随发力倾斜。
    velocity: (f32, f32),
    /// 特殊光标形态下的专属原地点击反馈：`Some((形状, 已播秒数, 总时长秒数))`。
    click_fx: Option<(CursorShape, f32, f32)>,
    /// 点击小鱼干时轮流伸出左/右前爪偷够。
    reach_paw: usize,
}

impl Interact {
    /// @return 当前是否存在需要 60Hz+ 流畅刷新的光标互动动画
    pub fn animating(&self) -> bool {
        self.weight > 0.02 || self.click_fx.is_some()
    }

    /// @return 输入框悬停期间是否已积出可见口水潭，供离开时触发舔嘴回味
    pub fn has_drooled(&self) -> bool {
        self.drool_pool > 0.03
    }

    /// @return 当前地上口水潭累计量，用于决定跑开后是否留下湿梅花脚印
    pub fn drool_pool(&self) -> f32 {
        self.drool_pool
    }

    /// 看到小黄瓜停留超过 1.5 秒后的后退半步权重（0..=1）。
    pub fn cucumber_retreat(&self) -> f32 {
        if self.active == CursorShape::NotAllowed && self.weight > 0.5 && self.clock > 1.5 {
            smooth((self.clock - 1.5) / 0.45) * smooth(self.weight)
        } else {
            0.
        }
    }

    /// 触发特殊光标形态下的专属原地点击反馈，不改变猫与光标之间的安全距离。
    /// @param shape 触发点击时所处的光标形态
    pub fn trigger_click(&mut self, shape: CursorShape) {
        let duration = match shape {
            CursorShape::Text => 0.58,
            CursorShape::Pointer => 0.38,
            CursorShape::NotAllowed => 0.45,
            CursorShape::Wait => 0.40,
            CursorShape::ResizeEW
            | CursorShape::ResizeNS
            | CursorShape::ResizeNWSE
            | CursorShape::ResizeNESW
            | CursorShape::Move => 0.34,
            CursorShape::Default | CursorShape::Crosshair => return,
        };
        if shape == CursorShape::Text {
            self.reach_paw = 1 - self.reach_paw;
        }
        self.click_fx = Some((shape, 0., duration));
    }

    /// @return 是否正在执行光标形态互动，需要抑制待机舔毛、彩蛋和提前趴下入睡
    pub fn suppresses_idle(&self) -> bool {
        self.weight > 0.1 && !matches!(self.active, CursorShape::Default | CursorShape::Crosshair)
    }

    /// 不同光标形态所需的额外观赏间距（缩放前地面单位），避免挡住小鱼干或和口水/炸毛重叠。
    /// @param shape 当前悬停光标形态
    /// @return 需要沿基础留白方向额外退开的距离
    pub fn extra_clearance(shape: CursorShape) -> f32 {
        match shape {
            CursorShape::Text => 22.0,
            CursorShape::NotAllowed => 32.0,
            CursorShape::Pointer => 18.0,
            CursorShape::Wait => 14.0,
            CursorShape::ResizeEW
            | CursorShape::ResizeNS
            | CursorShape::ResizeNWSE
            | CursorShape::ResizeNESW
            | CursorShape::Move => 10.0,
            CursorShape::Default | CursorShape::Crosshair => 0.0,
        }
    }

    /// 按当前悬停光标形状推进权重与连续动画时钟，切换形状时先平滑收拢再切入新动作。
    /// @param shape 最新 KWin 推送的光标形态
    /// @param chase 追踪器引用，用于获取指针速度
    /// @param dt 本帧间隔（秒）
    /// @param enabled 当前状态是否允许叠加光标互动
    pub fn update(&mut self, shape: CursorShape, chase: &Chase, dt: f32, enabled: bool) {
        let target = if enabled && shape != CursorShape::Default {
            Some(shape)
        } else {
            None
        };
        let (vx, vz) = chase.look_velocity();
        let vel_blend = 1. - (-dt / 0.06).exp();
        self.velocity.0 += (vx - self.velocity.0) * vel_blend;
        self.velocity.1 += (vz * SIN - self.velocity.1) * vel_blend;

        if let Some(next) = target {
            if next != self.active && self.weight > 0.05 {
                self.weight *= (-dt / 0.08).exp();
            } else {
                if next != self.active {
                    self.active = next;
                    self.clock = 0.;
                }
                self.weight += (1. - self.weight) * (1. - (-dt / 0.14).exp());
            }
        } else {
            self.weight *= (-dt / 0.12).exp();
            if self.weight < 0.005 {
                self.weight = 0.;
                self.active = CursorShape::Default;
                self.clock = 0.;
            }
        }
        if self.weight > 0.001 {
            self.clock += dt;
        }
        if let Some((fx_shape, elapsed, duration)) = &mut self.click_fx {
            *elapsed += dt;
            if !enabled || *elapsed >= *duration || *fx_shape != self.active {
                self.click_fx = None;
            }
        }
        if enabled
            && shape == CursorShape::Text
            && self.active == CursorShape::Text
            && self.weight > 0.35
        {
            // 停在输入框期间第一滴落地后持续积水，不设 1.0 封顶（画布侧按安全边界裁切）。
            if self.clock >= 1.45 {
                let cycle = (self.clock / 1.85).fract();
                let rate = if (0.84..0.98).contains(&cycle) {
                    0.16
                } else {
                    0.012
                };
                self.drool_pool += dt * rate;
            }
        } else if self.active != CursorShape::Text || self.weight < 0.02 {
            self.drool_pool = 0.;
        } else {
            // 移出输入框时随淡出迅速清干净，无论此前积了多大都不会残留到下一次。
            self.drool_pool = (self.drool_pool - dt * (1.5 + self.drool_pool * 4.5)).max(0.);
        }
    }

    /// 将当前形态对应的活态动作叠加到局部骨架副本，并返回需要绘制的配套道具。
    /// @param frame 本帧局部骨架副本
    /// @param chase 追踪器引用，用于判断移动速度并自动收起抬爪动作
    /// @param gaze 相对目标的剩余偏航角（弧度）与俯仰偏置（[-1, 1]）
    /// @param blend 外部动作混合系数（例如飞扑期间平滑淡出欲扑姿态），范围 [0, 1]
    /// @return 配套的漫画道具（口水滴或炸毛刺）
    pub fn apply(
        &self,
        frame: &mut Frame,
        chase: &Chase,
        gaze: (f32, f32),
        blend: f32,
    ) -> Option<Prop> {
        let w = smooth(self.weight) * blend.clamp(0., 1.);
        if w <= 0.01 || self.active == CursorShape::Default {
            return None;
        }
        let speed = chase.speed();
        let paw_fade = 1. - smooth((speed - 35.) / 95.);
        let pw = w * paw_fade;
        let t = self.clock;
        let (gaze_yaw, gaze_pitch) = gaze;

        let prop = match self.active {
            CursorShape::Text => {
                // 盯着修长小鱼干馋到流口水：放大瞳孔、微张嘴轻抿、探鼻嗅香、欢快摇尾。
                frame.pupil = frame.pupil.max(0.9 * w);
                frame.face[10] = frame.face[10].max((0.28 + 0.16 * (t * 2.8).sin().max(0.)) * w);
                frame.angles.0 += (gaze_yaw.clamp(-0.45, 0.45) + 0.08 * (t * 1.9).sin()) * w;
                frame.angles.2 += (0.14 + 0.05 * (t * 1.5).sin()) * w;
                frame.face[3] = (gaze_yaw * 1.6).clamp(-1., 1.) * w;
                frame.face[4] = (-0.15 + gaze_pitch * 0.45).clamp(-1., 1.) * w;
                frame.head.2 += (2.4 + 1.2 * (t * 4.6).sin().max(0.).powi(2)) * w;
                frame.chest.1 += (t * 2.6).sin() * 0.9 * w;
                let twitch = (t * 7.5).sin().max(0.).powi(4) * 0.14;
                for (i, base) in [0.16, 0.12, 0.16, 0.12].into_iter().enumerate() {
                    frame.ears[i] += (base + if i % 2 == 0 { twitch } else { 0. }) * w;
                }
                frame.tail[2] += 0.18 * (t * 4.2).sin() * w;
                frame.tail[3] += 0.34 * (t * 4.2).cos() * w;
                Some(Prop::Drool {
                    phase: (t / 1.85).fract(),
                    alpha: w,
                    puddle: self.drool_pool,
                })
            }
            CursorShape::Pointer => {
                // 盯着小虫子下腰欲扑：后臀抬高并留在后侧扭动蓄力，前胸与下巴贴低前探，拉出清晰的下腰弧线与头臀间距。
                let burst = 0.45 + 0.55 * (0.5 + 0.5 * (t * 1.35).sin()).powf(1.5);
                let wiggle = (t * 11.0).sin() * burst;
                let coil = 0.5 + 0.5 * (t * 2.2).sin();

                frame.pelvis = frame.pelvis.mix(
                    Point(5.5 * wiggle * pw, 33.5 + 1.5 * coil, -15.5 + 0.8 * coil),
                    pw,
                );
                frame.pelvis_roll += 0.20 * wiggle * pw;

                frame.chest = frame
                    .chest
                    .mix(Point(0., 11.5 - 1.2 * coil, 14.0 + 0.8 * coil), pw);
                frame.head = frame
                    .head
                    .mix(Point(0., 26.0 - 1.0 * coil, 32.5 + 1.2 * coil), pw);
                frame.angles = frame.angles.mix(
                    Point(
                        gaze_yaw.clamp(-0.55, 0.55) + 0.04 * (t * 3.1).sin(),
                        -0.14 - gaze_pitch * 0.16,
                        0.05 * wiggle,
                    ),
                    pw,
                );
                frame.face[3] = (gaze_yaw * 1.8).clamp(-1., 1.) * w;
                frame.face[4] = (-0.25 + gaze_pitch * 0.5).clamp(-1., 1.) * w;

                // 前爪贴地前撑伏低、左爪偶有轻试探；后爪收在翘起的臀下随扭动交替微蹬找抓地力。
                frame.paws[0] =
                    frame.paws[0].mix(Point(10.0, 1.8 * (t * 5.2).sin().max(0.).powi(2), 29.0), pw);
                frame.paws[1] = frame.paws[1].mix(Point(-10.0, 0., 29.0), pw);
                frame.curl[0] = frame.curl[0].max(0.24 * pw);
                frame.curl[1] = frame.curl[1].max(0.20 * pw);
                frame.paws[2] = frame.paws[2].mix(Point(10.5, 2.2 * wiggle.max(0.), -20.5), pw);
                frame.paws[3] = frame.paws[3].mix(Point(-10.5, 2.2 * (-wiggle).max(0.), -20.5), pw);

                frame.face[0] = (frame.face[0] + (1.18 - frame.face[0]) * w).min(1.22);
                frame.pupil = frame.pupil.max(0.95 * w);
                let twitch = (t * 9.5).sin().max(0.).powi(4) * 0.16;
                for (i, base) in [0.24, 0.08, 0.24, 0.08].into_iter().enumerate() {
                    frame.ears[i] += (base + if i % 2 == 0 { twitch } else { 0. }) * w;
                }
                frame.tail[0] += 0.35 * pw;
                frame.tail[1] -= 0.45 * wiggle * w;
                frame.tail[2] += 0.35 * pw;
                frame.tail[3] += 0.72 * (t * 8.5).sin() * w;
                None
            }
            CursorShape::Wait => {
                // 盯着转圈迷你毛线团：头画圈打量 + 每 1.4 秒左右爪交替轻拨一下。
                let period = 1.4;
                let cycle = (t / period).fract();
                let side = ((t / period) as usize) % 2;
                if cycle < 0.45 {
                    let bat = (PI * cycle / 0.45).sin();
                    let sign = if side == 0 { 1. } else { -1. };
                    frame.paws[side].1 += 12.5 * bat * pw;
                    frame.paws[side].2 += 15.5 * bat * pw;
                    frame.curl[side] = frame.curl[side].max(0.45 * bat * pw);
                    frame.chest.2 += 3.0 * bat * pw;
                    frame.chest_roll += sign * 0.08 * bat * pw;
                }
                frame.angles.0 += (gaze_yaw.clamp(-0.45, 0.45) + 0.14 * (t * 3.6).sin()) * w;
                frame.angles.1 += (-gaze_pitch * 0.15 + 0.07 * (t * 3.6).cos()) * w;
                frame.angles.2 += 0.12 * (t * 2.2).sin() * w;
                frame.face[3] = (gaze_yaw * 1.6).clamp(-1., 1.) * w;
                frame.face[4] = (gaze_pitch * 0.45).clamp(-1., 1.) * w;
                frame.pupil = frame.pupil.max(0.55 * w);
                for (i, base) in [0.16, 0.12, 0.16, 0.12].into_iter().enumerate() {
                    frame.ears[i] += base * w;
                }
                frame.tail[1] += 0.18 * (t * 3.8).sin() * w;
                frame.tail[3] += 0.30 * (t * 3.8).cos() * w;
                None
            }
            CursorShape::NotAllowed => {
                // 看到小黄瓜惊吓炸毛：收短弓背、压平飞机耳、瞪圆大眼紧盯黄瓜、缩爪后撤并高频微颤。
                frame.chest.1 += (5.8 + 0.8 * (t * 16.).sin()) * w;
                frame.pelvis.1 += (4.8 + 0.7 * (t * 16.).cos()) * w;
                frame.pelvis.2 += 3.5 * w;
                frame.root.1 += 2.2 * (t * 12.).sin().abs() * w;
                frame.chest.2 -= 4.5 * w;
                frame.head.2 -= 3.2 * w;
                for i in 0..2 {
                    frame.paws[i].2 -= 4.5 * pw;
                }
                let ear_shake = 0.06 * (t * 14.).sin();
                for ear in &mut frame.ears {
                    *ear -= (0.46 + ear_shake) * w;
                }
                frame.face[0] = (frame.face[0] + 0.28 * w).min(1.25);
                frame.pupil = frame.pupil.max(0.92 * w);
                frame.face[3] = (gaze_yaw * 1.7).clamp(-1., 1.) * w;
                frame.face[4] = (gaze_pitch * 0.45).clamp(-1., 1.) * w;
                frame.angles.0 += (gaze_yaw.clamp(-0.5, 0.5) + 0.08 * (t * 9.5).sin()) * w;
                frame.angles.2 -= 0.12 * w;
                frame.tail[0] -= 0.55 * w;
                frame.tail[1] += 0.22 * (t * 19.).sin() * w;
                frame.tail[3] += 0.36 * (t * 21.).cos() * w;
                let r = self.cucumber_retreat();
                if r > 0.01 {
                    let side = if gaze_yaw >= 0. { -1. } else { 1. };
                    frame.angles.0 += 0.34 * r * side;
                    frame.angles.2 += 0.16 * r * side;
                    frame.chest.2 -= 3.5 * r;
                }
                Some(Prop::Spook { phase: t, alpha: w })
            }
            CursorShape::ResizeEW
            | CursorShape::ResizeNS
            | CursorShape::ResizeNWSE
            | CursorShape::ResizeNESW
            | CursorShape::Move => {
                // 双爪扒住窗口边界，配合拖动速度明显侧倾与前后发力。
                let shift = (t * 4.5).sin();
                let lean_x = (self.velocity.0 / 340.).clamp(-1., 1.);
                let lean_z = (self.velocity.1 / 340.).clamp(-1., 1.);
                let pull = lean_x.hypot(lean_z).min(1.);
                for (i, sign) in [(0, 1.), (1, -1.)] {
                    frame.paws[i].1 += (11.5 + 1.5 * shift * sign) * pw;
                    frame.paws[i].2 += (14.0 + 2.0 * shift * sign + lean_z * 4.2) * pw;
                    frame.paws[i].0 += lean_x * 3.8 * pw;
                    frame.curl[i] = frame.curl[i].max((0.38 + 0.18 * pull) * pw);
                }
                frame.pelvis.1 -= 2.2 * w;
                frame.pelvis.2 -= lean_z * 2.4 * w;
                frame.chest.0 += lean_x * 3.6 * w;
                frame.chest.2 += (4.0 + 1.2 * shift + lean_z * 4.2) * w;
                frame.chest_roll += lean_x * 0.24 * w;
                frame.angles.2 += lean_x * 0.20 * w;
                frame.angles.1 += lean_z * 0.14 * w;
                for (i, base) in [0.15, 0.1, 0.15, 0.1].into_iter().enumerate() {
                    frame.ears[i] += base * w;
                }
                frame.tail[2] += 0.16 * (t * 4.0).sin() * w;
                frame.tail[3] += (0.25 * (t * 4.0).cos() - lean_x * 0.55) * w;
                None
            }
            CursorShape::Default | CursorShape::Crosshair => None,
        };
        // 叠加特殊光标专属原地点击反馈（零水平前扑）。
        if let Some((fx_shape, elapsed, duration)) = self.click_fx
            && fx_shape == self.active
        {
            let p = (elapsed / duration).clamp(0., 1.);
            let env = smooth(p / 0.14) * (1. - smooth((p - 0.72) / 0.28)) * w;
            let penv = env * paw_fade;
            match fx_shape {
                CursorShape::Text => {
                    // 方案 A：原地单爪高抬前伸偷够不到，随后委屈缩爪撇耳舔嘴并啪啪甩尾。
                    let side = self.reach_paw % 2;
                    let sign = if side == 0 { 1. } else { -1. };
                    let reach = smooth(p / 0.20) * (1. - smooth((p - 0.42) / 0.16));
                    let hook = (PI * ((p - 0.18) / 0.24).clamp(0., 1.)).sin();
                    frame.paws[side].1 += (22.0 + 6.0 * hook) * reach * penv;
                    frame.paws[side].2 += (28.0 + 6.0 * hook) * reach * penv;
                    frame.paws[side].0 -= sign * 3.5 * reach * penv;
                    frame.curl[side] = frame.curl[side].max((0.35 + 0.50 * hook) * reach * penv);
                    frame.chest.2 += 8.5 * reach * env;
                    frame.chest.1 += 2.0 * reach * env;
                    frame.chest_roll += sign * 0.18 * reach * env;
                    frame.head.2 += 8.5 * reach * env;
                    frame.angles.1 -= 0.14 * reach * env;
                    frame.pupil = frame.pupil.max(1.0 * reach * env);
                    for i in [0, 2] {
                        frame.ears[i] += 0.28 * reach * env;
                    }

                    let sulk = smooth((p - 0.46) / 0.12) * (1. - smooth((p - 0.80) / 0.20));
                    frame.chest.2 -= 2.5 * sulk * env;
                    frame.angles.2 -= sign * 0.24 * sulk * env;
                    frame.angles.1 += 0.14 * sulk * env;
                    for ear in &mut frame.ears {
                        *ear -= 0.30 * sulk * env;
                    }
                    let lick = (PI * ((p - 0.52) / 0.28).clamp(0., 1.)).sin();
                    frame.face[10] = frame.face[10].max(0.55 * lick * env);
                    let swish = ((p - 0.46).max(0.) * TAU * 3.8).sin();
                    frame.tail[2] += 0.25 * swish * sulk * env;
                    frame.tail[3] += 0.85 * swish * sulk * env;
                }
                CursorShape::Pointer => {
                    // 右键/中键逗弄小瓢虫：明显歪头挑耳 + 右爪虚晃试探。
                    frame.angles.2 += 0.34 * env;
                    frame.ears[2] += 0.30 * env;
                    frame.ears[0] -= 0.12 * env;
                    let tease = (p * 2. * PI).sin().abs();
                    frame.paws[1].1 += (9.0 + 4.0 * tease) * penv;
                    frame.paws[1].2 += 8.0 * penv;
                    frame.curl[1] = frame.curl[1].max(0.45 * penv);
                    frame.tail[3] += 0.50 * (p * 3. * PI).sin() * env;
                }
                CursorShape::NotAllowed => {
                    // 惊吓原地小弹 + 猛摇头拒绝 + 后缩，绝不往前扑向黄瓜。
                    let hop = (PI * (p / 0.55).min(1.)).sin();
                    frame.root.1 += 9.0 * hop * env;
                    frame.chest.2 -= 5.5 * env;
                    frame.head.2 -= 4.5 * env;
                    frame.chest.1 += 4.0 * env;
                    frame.pelvis.1 += 3.5 * env;
                    frame.angles.0 += 0.55 * (p * 3.5 * PI).sin() * env;
                    for ear in &mut frame.ears {
                        *ear -= 0.28 * env;
                    }
                    frame.tail[3] += 0.70 * (p * 4. * PI).cos() * env;
                }
                CursorShape::Wait => {
                    // 急着催促：左右双爪原地快速交替连拍两下。
                    let wave = (p * 2. * PI).sin();
                    let l = wave.max(0.);
                    let r = (-wave).max(0.);
                    for (i, lift) in [(0, l), (1, r)] {
                        frame.paws[i].1 += 15.0 * lift * penv;
                        frame.paws[i].2 += 17.0 * lift * penv;
                        frame.curl[i] = frame.curl[i].max(0.55 * lift * penv);
                    }
                    frame.chest.2 += 4.0 * penv;
                    frame.chest_roll += 0.14 * wave * penv;
                    frame.tail[3] += 0.55 * (p * 4. * PI).sin() * env;
                }
                CursorShape::ResizeEW
                | CursorShape::ResizeNS
                | CursorShape::ResizeNWSE
                | CursorShape::ResizeNESW
                | CursorShape::Move => {
                    // 双前爪用力扒紧蓄力、压低后臀。
                    for i in 0..2 {
                        frame.paws[i].1 += 5.5 * penv;
                        frame.paws[i].2 += 7.5 * penv;
                        frame.curl[i] = frame.curl[i].max(0.55 * penv);
                    }
                    frame.pelvis.1 -= 3.5 * env;
                    frame.chest.2 += 4.5 * env;
                    for ear in &mut frame.ears {
                        *ear -= 0.14 * env;
                    }
                }
                CursorShape::Default | CursorShape::Crosshair => {}
            }
        }
        prop
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Clip;

    #[test]
    fn each_cursor_shape_animates_continuously_and_emits_props() {
        let chase = Chase::new(400., 300., 0.78);
        let base = Clip::Idle.frame(0.);

        for shape in [
            CursorShape::Text,
            CursorShape::Pointer,
            CursorShape::Wait,
            CursorShape::NotAllowed,
            CursorShape::ResizeEW,
        ] {
            let mut interact = Interact::default();
            for _ in 0..35 {
                interact.update(shape, &chase, 1. / 60., true);
            }
            assert!(interact.animating(), "{shape:?} should be active");
            let mut f1 = base;
            let p1 = interact.apply(&mut f1, &chase, (0., 0.), 1.);
            for _ in 0..18 {
                interact.update(shape, &chase, 1. / 60., true);
            }
            let mut f2 = base;
            let p2 = interact.apply(&mut f2, &chase, (0., 0.), 1.);
            assert_ne!(
                f1.channels(),
                f2.channels(),
                "{shape:?} must keep animating, not freeze"
            );
            match shape {
                CursorShape::Text => {
                    assert!(matches!(p1, Some(Prop::Drool { .. })));
                    assert!(matches!(p2, Some(Prop::Drool { .. })));
                    assert!(f1.pupil > 0.5);
                    // 持续盯着小鱼干数秒后，地上口水潭应不断变大。
                    let mut early_pool = 0.;
                    let mut late_pool = 0.;
                    for i in 0..220 {
                        interact.update(CursorShape::Text, &chase, 1. / 60., true);
                        let mut tmp = base;
                        if let Some(Prop::Drool { puddle, .. }) =
                            interact.apply(&mut tmp, &chase, (0., 0.), 1.)
                        {
                            if i == 80 {
                                early_pool = puddle;
                            }
                            late_pool = puddle;
                        }
                    }
                    assert!(
                        late_pool > early_pool && early_pool > 0.,
                        "drool puddle should grow over time: early={early_pool} late={late_pool}"
                    );
                    // 持续停留后应突破 1.0 上限，且移出再回到输入框时应清零重新开始。
                    for _ in 0..3000 {
                        interact.update(CursorShape::Text, &chase, 1. / 60., true);
                    }
                    let mut tmp = base;
                    let grown_pool = match interact.apply(&mut tmp, &chase, (0., 0.), 1.) {
                        Some(Prop::Drool { puddle, .. }) => puddle,
                        other => panic!("expected drool prop, got {other:?}"),
                    };
                    assert!(
                        grown_pool > 1.0,
                        "drool puddle should exceed 1.0 cap: grown={grown_pool}"
                    );
                    for _ in 0..50 {
                        interact.update(CursorShape::Default, &chase, 1. / 60., true);
                    }
                    assert!(!interact.animating());
                    for _ in 0..35 {
                        interact.update(CursorShape::Text, &chase, 1. / 60., true);
                    }
                    let mut tmp = base;
                    let resumed_pool = match interact.apply(&mut tmp, &chase, (0., 0.), 1.) {
                        Some(Prop::Drool { puddle, .. }) => puddle,
                        other => panic!("expected drool prop after return, got {other:?}"),
                    };
                    assert_eq!(
                        resumed_pool, 0.,
                        "drool puddle must clear cleanly on leave: grown={grown_pool} resumed={resumed_pool}"
                    );
                }
                CursorShape::Pointer => {
                    assert!(f1.pelvis.1 > base.pelvis.1 + 4.);
                    assert!(f1.chest.1 < base.chest.1 - 14. && f1.head.1 < base.head.1 - 20.);
                    assert!(
                        f1.head.2 - f1.pelvis.2 > 42.,
                        "head and cocked butt must stay clearly separated: head_z={} pelvis_z={}",
                        f1.head.2,
                        f1.pelvis.2
                    );
                    assert!(f1.pupil > 0.7);
                    assert_ne!(f1.pelvis.0, f2.pelvis.0);
                }
                CursorShape::Wait => {
                    assert!(f1.paws[0].1 > base.paws[0].1 || f2.paws[0].1 > base.paws[0].1);
                }
                CursorShape::NotAllowed => {
                    assert!(matches!(p1, Some(Prop::Spook { .. })));
                    assert!(f1.ears[0] < base.ears[0] - 0.25);
                    assert!(f1.chest.1 > base.chest.1 + 2.5);
                }
                CursorShape::ResizeEW => {
                    assert!(f1.paws[0].1 > base.paws[0].1 + 5.);
                    assert!(f1.paws[1].1 > base.paws[1].1 + 5.);
                }
                _ => {}
            }

            // 切回 Default 后平滑收拢归零。
            for _ in 0..50 {
                interact.update(CursorShape::Default, &chase, 1. / 60., true);
            }
            assert!(!interact.animating());
        }
    }

    #[test]
    fn special_cursor_click_reactions_animate_and_finish() {
        let chase = Chase::new(400., 300., 0.78);
        let base = Clip::Idle.frame(0.);
        let dt = 1. / 60.;

        for shape in [
            CursorShape::Text,
            CursorShape::Pointer,
            CursorShape::NotAllowed,
            CursorShape::Wait,
            CursorShape::ResizeEW,
        ] {
            let mut plain = Interact::default();
            let mut clicked = Interact::default();
            for _ in 0..40 {
                plain.update(shape, &chase, dt, true);
                clicked.update(shape, &chase, dt, true);
            }
            clicked.trigger_click(shape);
            assert!(clicked.click_fx.is_some());

            let mut max_hop = 0.0_f32;
            let mut max_head_yaw_diff = 0.0_f32;
            let mut max_mouth_diff = 0.0_f32;
            let mut max_paw_diff = 0.0_f32;
            let mut max_paw_z_diff = 0.0_f32;
            let mut min_ear_diff = 0.0_f32;
            let mut max_tilt_diff = 0.0_f32;
            let mut min_chest_z_diff = 0.0_f32;
            let mut max_chest_z_diff = 0.0_f32;

            for _ in 0..40 {
                plain.update(shape, &chase, dt, true);
                clicked.update(shape, &chase, dt, true);
                let mut f_plain = base;
                let mut f_click = base;
                plain.apply(&mut f_plain, &chase, (0., 0.), 1.);
                clicked.apply(&mut f_click, &chase, (0., 0.), 1.);
                max_hop = max_hop.max(f_click.root.1 - f_plain.root.1);
                max_head_yaw_diff =
                    max_head_yaw_diff.max((f_click.angles.0 - f_plain.angles.0).abs());
                max_mouth_diff = max_mouth_diff.max(f_click.face[10] - f_plain.face[10]);
                max_paw_diff = max_paw_diff.max(
                    (f_click.paws[0].1 - f_plain.paws[0].1)
                        .max(f_click.paws[1].1 - f_plain.paws[1].1),
                );
                max_paw_z_diff = max_paw_z_diff.max(
                    (f_click.paws[0].2 - f_plain.paws[0].2)
                        .max(f_click.paws[1].2 - f_plain.paws[1].2),
                );
                for i in 0..4 {
                    min_ear_diff = min_ear_diff.min(f_click.ears[i] - f_plain.ears[i]);
                }
                max_tilt_diff = max_tilt_diff.max((f_click.angles.2 - f_plain.angles.2).abs());
                min_chest_z_diff = min_chest_z_diff.min(f_click.chest.2 - f_plain.chest.2);
                max_chest_z_diff = max_chest_z_diff.max(f_click.chest.2 - f_plain.chest.2);
            }

            assert!(
                clicked.click_fx.is_none(),
                "{shape:?} click reaction should finish within 40 frames"
            );
            match shape {
                CursorShape::Text => {
                    assert!(
                        max_paw_diff > 14.0
                            && max_paw_z_diff > 18.0
                            && min_ear_diff < -0.10
                            && max_mouth_diff > 0.10,
                        "Text click should sneak-reach, droop ears and lick: paw_y={max_paw_diff:.2} paw_z={max_paw_z_diff:.2} min_ear={min_ear_diff:.2} mouth={max_mouth_diff:.2}"
                    );
                }
                CursorShape::Pointer => {
                    assert!(
                        max_tilt_diff > 0.15 && max_paw_diff > 4.0,
                        "Pointer click should tilt head and tease paw: tilt={max_tilt_diff:.2} paw={max_paw_diff:.2}"
                    );
                }
                CursorShape::NotAllowed => {
                    assert!(
                        max_hop > 4.0 && max_head_yaw_diff > 0.2 && min_chest_z_diff < -2.0,
                        "NotAllowed click should hop, shake head and recoil: hop={max_hop:.2} yaw={max_head_yaw_diff:.2} min_cz={min_chest_z_diff:.2}"
                    );
                }
                CursorShape::Wait => {
                    assert!(
                        max_paw_diff > 6.0,
                        "Wait click should briskly double-pat paws: paw={max_paw_diff:.2}"
                    );
                }
                CursorShape::ResizeEW => {
                    assert!(
                        max_paw_diff > 2.5 && max_chest_z_diff > 2.0,
                        "Resize click should brace paws firmly: paw={max_paw_diff:.2} cz={max_chest_z_diff:.2}"
                    );
                }
                _ => {}
            }
        }
    }
}
