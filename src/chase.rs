//! 移植自 CatController (MIT)。指针历史用屏幕像素，追赶和转向在去掉缩放与透视的地面上积分。
use std::collections::VecDeque;
use std::f64::consts::{FRAC_PI_4, PI, TAU};

/// 相机俯角为 22°；速度感知只部分抵消透视压缩，避免上下移动时步态过快。
const SIN: f64 = 0.374606593415912;
/// sin(22°) 的 0.62 次幂，用于地面速度的纵向权重。
const DEPTH: f64 = 0.5440223706223251;
/// 原始拍击姿势中前爪伸出 40 单位，加上爪尖到黑点的距离。
const REACH: f64 = 41.8;

#[derive(Clone, Copy)]
struct Sample {
    x: f64,
    y: f64,
    time: f64,
}

struct Dash {
    speed: f64,
    limit: f64,
    /// 仅桌面快速甩动保留惯性，追球和结束原地动作仍沿用原来的冲刺
    flick: Option<Flick>,
}

/// 黑点的高速位移只决定目标。身体以屏幕逻辑像素积分，避免竖向追逐比横向慢数倍。
struct Flick {
    /// 从发觉目标到蹬地起跑的时间，单位秒
    age: f64,
    /// 当前屏幕速度，单位逻辑像素每秒，折返时先消掉原方向的惯性
    velocity: (f64, f64),
}

/// 从静止发现猎物后，前半段转头，后半段屈腿蓄力，单位秒。
const COIL: f64 = 0.115;
/// 蹬地后重心与视线回归正常步态的时刻，单位秒。
const WINDUP_END: f64 = 0.26;

pub struct Chase {
    /// 本屏逻辑坐标和朝向角，零弧度指向观察者。
    pub x: f32,
    pub y: f32,
    pub yaw: f32,
    scale: f64,
    /// 保留地面坐标的小数精度，避免高刷下细小步长被像素舍入吞掉。
    body: (f64, f64),
    pointer: Sample,
    history: VecDeque<Sample>,
    previous: (f64, f64),
    /// 切换大小时地面坐标原点的累计偏移，足底锚点同步换算。
    origin: (f64, f64),
    drag_offset: f64,
    movement: (f32, f32),
    look: (f32, f32),
    heading: f64,
    angular_speed: f64,
    turn_sign: f64,
    /// 倒退行程、绕开指针的方向，以及是否已转身顺着指针走。
    retreat: f64,
    sidestep: f64,
    reversed: bool,
    /// 静止转身的目标角度和绕爪尖旋转的线速度。
    facing: Option<(f64, f64)>,
    dash: Option<Dash>,
    /// 冲刺中原版将休息计时上限设为 50 毫秒，结束后仍需至少 450 毫秒才能转身。
    face_after: f64,
    /// 上一帧是否被原地动作冻结；恢复时若离目标较远则平滑起跑而非瞬移。
    frozen: bool,
    speed: f64,
    forward: f64,
    /// 摇动时的平滑中心（屏幕像素）和中心权重，零表示正常追踪。
    focus: (f64, f64, f64),
    /// 追球期间使用平滑速度限制追踪，避免单帧截断跳变与起冲顿挫。
    smooth_follow: bool,
    fetch_speed: f64,
}

/// 使用最短圆弧跨过正负 π 的接缝。
fn wrap(angle: f64) -> f64 {
    angle.sin().atan2(angle.cos())
}

/// 在两个阈值之间平滑切换预测和退让权重。
fn smooth(lo: f64, hi: f64, v: f64) -> f64 {
    let t = ((v - lo) / (hi - lo)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl Chase {
    /// 让前爪在首帧就对准指针，避免进屏时从屏幕原点追过来。
    pub fn new(x: f32, y: f32, scale: f32) -> Self {
        let scale = scale as f64;
        let pointer = Sample {
            x: x as f64,
            y: y as f64,
            time: f64::NEG_INFINITY,
        };
        let (px, pz) = (pointer.x / scale, pointer.y / (scale * SIN));
        let (sin, cos) = (-FRAC_PI_4).sin_cos();
        let body = (px - REACH * sin, pz - REACH * cos);
        Self {
            x: (body.0 * scale) as f32,
            y: (body.1 * scale * SIN) as f32,
            yaw: -FRAC_PI_4 as f32,
            scale,
            body,
            pointer,
            history: VecDeque::new(),
            previous: (px, pz),
            origin: (0., 0.),
            drag_offset: 0.,
            movement: (0., 0.),
            look: (0., 0.),
            heading: -FRAC_PI_4,
            angular_speed: 0.,
            turn_sign: 0.,
            retreat: 0.,
            sidestep: 0.,
            reversed: false,
            facing: None,
            dash: None,
            face_after: f64::NEG_INFINITY,
            frozen: false,
            speed: 0.,
            forward: 0.,
            focus: (0., 0., 0.),
            smooth_follow: false,
            fetch_speed: 0.,
        }
    }

    /// 切换追球专用平滑跟随模式；开启时继承当前速度并清掉旧冲刺，关闭时归零。
    /// @param enabled 是否启用平滑跟随
    pub fn set_smooth_follow(&mut self, enabled: bool) {
        if self.smooth_follow == enabled {
            return;
        }
        self.smooth_follow = enabled;
        if enabled {
            self.fetch_speed = self.speed;
            self.dash = None;
        } else {
            self.fetch_speed = 0.;
        }
    }

    /// 远离目标后设定自然的奔跑速度上限，从当前速度平滑加速与减速，避免跨屏瞬移。
    fn start_dash(&mut self, excess: f64, initial_speed: f64) {
        let limit = (excess * 1.30)
            .clamp(520., 1080.)
            .max(initial_speed.min(1080.));
        self.dash = Some(Dash {
            speed: initial_speed.clamp(0., limit),
            limit,
            flick: None,
        });
    }

    /// 在普通跟随消除距离之前识别连续甩动。已在跑时继承速度，避免每个输入点都重新蓄力。
    /// @param dt 相邻两帧的时间差，单位秒
    /// @param running 此前是否已持续奔跑，排除刚被这次甩动带起的短暂加速
    pub fn anticipate_flick(&mut self, dt: f32, running: bool) {
        // 1. 合并同一帧的输入，避免不同轮询率下单个采样的距离决定是否起跑。
        if self
            .dash
            .as_ref()
            .is_some_and(|d| d.flick.is_some() || self.frozen)
            || self.focus.2 > 0.
        {
            return;
        }
        let dx = self.pointer.x - self.previous.0 * self.scale;
        let dy = self.pointer.y - self.previous.1 * self.scale * SIN;
        let stride = dx.hypot(dy);
        let previous = self.history.iter().rev().nth(1);
        let sample_dt = previous.map_or(0., |p| (self.pointer.time - p.time).clamp(0., 0.016));
        if stride < (f64::from(dt).max(sample_dt) * 1300.).max(5.5) {
            return;
        }
        // 过滤高刷新率下孤立的微小跳点，避免轻挪鼠标就屈腿。
        if stride < 8.
            && self
                .history
                .front()
                .is_none_or(|a| (self.pointer.x - a.x).hypot(self.pointer.y - a.y) < 8.)
        {
            return;
        }
        // 2. 静止时先观察，已经奔跑时延续身体的速度，不借用黑点瞬间的速度。
        let vx = self.movement.0 as f64 * self.scale;
        let vy = self.movement.1 as f64 * self.scale * SIN;
        let keep = if running {
            (520. / vx.hypot(vy).max(1.)).min(1.)
        } else {
            0.
        };
        self.dash = Some(Dash {
            speed: vx.hypot(vy / SIN) * keep / self.scale,
            limit: 0.,
            flick: Some(Flick {
                age: if running { WINDUP_END } else { 0. },
                velocity: (vx * keep, vy * keep),
            }),
        });
    }

    /// @return 起跑经过的秒数与头部还需转向的弧度，进入正常跑步后为空
    pub fn windup(&self) -> Option<(f32, f32)> {
        let flick = self.dash.as_ref()?.flick.as_ref()?;
        (flick.age < WINDUP_END).then(|| {
            (
                flick.age as f32,
                wrap(self.heading - self.yaw as f64) as f32,
            )
        })
    }

    /// 退出原地动作时保留朝向和最新目标，清除动作之前的转向与指针惯性。
    pub fn stop(&mut self) {
        self.history.clear();
        self.heading = self.yaw as f64;
        self.angular_speed = 0.;
        self.turn_sign = 0.;
        self.retreat = 0.;
        self.sidestep = 0.;
        self.reversed = false;
        self.facing = None;
        self.dash = None;
        self.face_after = f64::NEG_INFINITY;
        self.frozen = false;
        self.speed = 0.;
        self.fetch_speed = 0.;
        self.forward = 0.;
        self.movement = (0., 0.);
        self.look = (0., 0.);
        self.focus.2 = 0.;
        self.previous = (
            self.pointer.x / self.scale,
            self.pointer.y / (self.scale * SIN),
        );
        let excess = (self.previous.0 - self.body.0).hypot(self.previous.1 - self.body.1) - REACH;
        if excess > 30. {
            self.start_dash(excess, 0.);
        }
    }

    /// 按单调秒记录本屏指针。长间隔的位置跳变单独冲刺，不能算成持续的高速运动。
    pub fn moved(&mut self, x: f32, y: f32, now: f64) {
        let (x, y) = (x as f64, y as f64);
        let prev = self.pointer;
        self.pointer = Sample {
            x,
            y,
            time: now.max(prev.time),
        };
        self.facing = None;
        if !self.smooth_follow && (x - prev.x).hypot(y - prev.y) > 150. && now - prev.time > 0.07 {
            let dist = (x / self.scale - self.body.0).hypot(y / (self.scale * SIN) - self.body.1);
            if self.dash.as_ref().is_none_or(|d| d.flick.is_none()) {
                self.start_dash(dist - REACH, self.speed);
            }
            self.history.clear();
        }
        self.history.push_back(self.pointer);
        if self.history.len() > 400 {
            self.history.drain(..200);
        }
    }

    /// 最近 50 毫秒的平均速度；窗口起点插值，超过 120 毫秒的空档不推断移动。
    fn pointer_velocity(&mut self, now: f64) -> (f64, f64) {
        let end = self.pointer;
        let cutoff = now.max(end.time) - 0.05;
        while self.history.len() > 1 && self.history[1].time <= cutoff {
            self.history.pop_front();
        }
        if self.history.len() < 2 {
            return (0., 0.);
        }
        let mut start = self.history[0];
        if start.time < cutoff {
            let next = self.history[1];
            let gap = next.time - start.time;
            let t = if gap > 0.12 {
                1.
            } else {
                ((cutoff - start.time) / gap.max(0.001)).clamp(0., 1.)
            };
            start.x += (next.x - start.x) * t;
            start.y += (next.y - start.y) * t;
        }
        let unit = 0.05 * self.scale;
        ((end.x - start.x) / unit, (end.y - start.y) / (unit * SIN))
    }

    /// 本帧融合手势中心、毛线球偏移后的目标地面坐标。
    pub fn ground(&self) -> (f32, f32) {
        (self.previous.0 as f32, self.previous.1 as f32)
    }

    /// 去掉缩放与透视的身体位置。
    pub fn body(&self) -> (f32, f32) {
        (self.body.0 as f32, self.body.1 as f32)
    }

    /// 空间互换瞬移：同步平移足底原点以保持步态相位连续，并立刻面向目标点。
    /// @param x 目标屏幕逻辑横坐标
    /// @param y 目标屏幕逻辑纵坐标
    /// @param face_x 朝向目标屏幕逻辑横坐标
    /// @param face_y 朝向目标屏幕逻辑纵坐标
    pub fn teleport_to(&mut self, x: f32, y: f32, face_x: f32, face_y: f32) {
        let new_body = (x as f64 / self.scale, y as f64 / (self.scale * SIN));
        self.origin.0 += new_body.0 - self.body.0;
        self.origin.1 += new_body.1 - self.body.1;
        self.body = new_body;
        self.x = x;
        self.y = y;
        self.dash = None;
        self.retreat = 0.;
        self.sidestep = 0.;
        self.facing = None;
        self.fetch_speed = self.fetch_speed.min(180.);
        let dx = face_x as f64 / self.scale - self.body.0;
        let dz = face_y as f64 / (self.scale * SIN) - self.body.1;
        if dx.hypot(dz) > 1.0 {
            self.heading = dx.atan2(dz);
            self.yaw = self.heading as f32;
            self.angular_speed = 0.;
        }
    }

    /// 跨屏只平移原点，保留追赶速度、朝向和四足支撑相位。
    /// @param dx 旧屏原点相对新屏的横向逻辑像素
    /// @param dy 旧屏原点相对新屏的纵向逻辑像素
    pub fn rebase(&mut self, dx: f32, dy: f32) {
        // 1. 同步移动指针历史，避免折返时把两屏的宽度算成瞬间加速。
        self.x += dx;
        self.y += dy;
        let (dx, dy) = (f64::from(dx), f64::from(dy));
        for sample in std::iter::once(&mut self.pointer).chain(&mut self.history) {
            sample.x += dx;
            sample.y += dy;
        }
        self.focus.0 += dx;
        self.focus.1 += dy;

        // 2. 地面纵轴需反算透视，身体与足底原点的相对距离保持不变。
        for point in [&mut self.body, &mut self.previous, &mut self.origin] {
            point.0 += dx / self.scale;
            point.1 += dy / (self.scale * SIN);
        }
    }

    /// 脚步使用固定原点，切换大小不触发额外迈步。
    pub fn foot_origin(&self) -> (f32, f32) {
        (
            (self.body.0 - self.origin.0) as f32,
            (self.body.1 - self.origin.1) as f32,
        )
    }

    pub fn velocity(&self) -> (f32, f32) {
        self.movement
    }
    pub fn look_velocity(&self) -> (f32, f32) {
        self.look
    }
    pub fn angular_speed(&self) -> f32 {
        self.angular_speed as f32
    }
    pub fn speed(&self) -> f32 {
        self.speed as f32
    }
    pub fn forward(&self) -> f32 {
        self.forward as f32
    }
    pub fn turning(&self) -> bool {
        self.facing.is_some()
    }
    pub fn dashing(&self) -> bool {
        self.dash.is_some()
    }

    /// 冲刺中延后拍击，剩余行程不足 70 毫秒时允许抬爪。
    pub fn can_hit(&self) -> bool {
        self.dash.as_ref().is_none_or(|dash| {
            let dx = self.pointer.x / self.scale - self.body.0;
            let dz = (self.pointer.y + self.drag_offset) / (self.scale * SIN) - self.body.1;
            (dx.hypot(dz) - REACH) / dash.speed.max(1.) < 0.07
        })
    }

    /// 喵叫前半段若背对观察者，向可见的一侧转头和转身。
    pub fn face_meow(&mut self, width: f32, height: f32) {
        if self.yaw.cos() < 0.45 && self.facing.is_none() && self.dash.is_none() {
            self.facing = Some((self.front_facing_angle(width as f64, height as f64), 330.));
        }
    }

    pub fn cancel_turn(&mut self) {
        self.facing = None;
    }

    /// 拖动时目标从指针逐渐移向球底，放开后按同一时间常数回到指针。
    pub fn set_drag_offset(&mut self, dy: f32, dt: f32) {
        self.drag_offset += (dy as f64 - self.drag_offset) * (1. - (-(dt as f64) / 0.06).exp());
    }

    /// 缩放以指针为支点，身体、插值起点和足底锁定坐标同步移动。
    fn resize(&mut self, scale: f64) {
        if scale == self.scale {
            return;
        }
        let dx = self.pointer.x / scale - self.pointer.x / self.scale;
        let dz = self.pointer.y / (scale * SIN) - self.pointer.y / (self.scale * SIN);
        self.origin.0 += dx;
        self.origin.1 += dz;
        self.body.0 += dx;
        self.body.1 += dz;
        self.previous.0 += dx;
        self.previous.1 += dz;
        self.scale = scale;
    }

    /// 原地动作期间仍跟踪指针并衰减惯性，结束时从最新坐标继续追赶。
    pub fn freeze(&mut self, dt: f32, now: f64, scale: f32) {
        let dt = dt as f64;
        self.resize(scale as f64);
        let (cx, cy, weight) = self.focus;
        let (x, y) = (self.pointer.x, self.pointer.y + self.drag_offset);
        self.previous = (
            (x + (cx - x) * weight) / self.scale,
            (y + (cy - y) * weight) / (self.scale * SIN),
        );
        let (vx, vz) = self.pointer_velocity(now);
        self.look = ((vx * (1. - weight)) as f32, (vz * (1. - weight)) as f32);
        self.x = (self.body.0 * self.scale) as f32;
        self.y = (self.body.1 * self.scale * SIN) as f32;
        self.movement = (0., 0.);
        self.forward = 0.;
        self.angular_speed *= (-dt / 0.05).exp();
        self.speed *= (-dt / 0.045).exp();
        self.frozen = true;
    }

    /// 计算给定朝向下猫头和身体超出屏幕边缘的惩罚值，零表示完整留在屏内。
    fn edge_penalty(&self, angle: f64, width: f64, height: f64) -> f64 {
        let x = self.pointer.x / self.scale - REACH * angle.sin();
        let y = self.pointer.y / self.scale - REACH * angle.cos() * SIN;
        let side = (20. - x).max(x - width / self.scale + 20.).max(0.);
        0.06 * side
            + if y > 60. && y < height / self.scale {
                0.
            } else {
                50.
            }
    }

    /// 静止时保留当前朝向；仅在猫头或身体快超出屏幕边缘时就近微调回屏内。
    fn edge_safe_angle(&self, width: f64, height: f64) -> f64 {
        let yaw = self.yaw as f64;
        if self.edge_penalty(yaw, width, height) == 0. {
            return yaw;
        }
        let mut best = (f64::INFINITY, yaw);
        for i in -20..=20 {
            let angle = i as f64 * PI / 20.;
            let score = wrap(angle - yaw).abs() + self.edge_penalty(angle, width, height);
            if score < best.0 {
                best = (score, angle);
            }
        }
        best.1
    }

    /// 喵叫时选择最近且留在屏内的前侧朝向（cos >= 0.45）。
    fn front_facing_angle(&self, width: f64, height: f64) -> f64 {
        let yaw = self.yaw as f64;
        let mut best = (f64::INFINITY, yaw);
        for i in -20..=20 {
            let angle = i as f64 * PI / 20.;
            let score = wrap(angle - yaw).abs()
                + 3. * (0.45 - angle.cos()).max(0.)
                + self.edge_penalty(angle, width, height);
            if score < best.0 {
                best = (score, angle);
            }
        }
        best.1
    }

    /// 摇动时逐渐瞄准中点，撒娇时锁定中心，避免在两端来回冲刺。
    pub fn focus(&mut self, center: Option<(f32, f32)>, locked: bool, dt: f32) {
        let (x, y, weight) = &mut self.focus;
        let dt = dt as f64;
        if let Some((cx, cy)) = center {
            let t = if *weight < 0.02 || locked {
                1.
            } else {
                1. - (-dt / 0.1).exp()
            };
            *x += (cx as f64 - *x) * t;
            *y += (cy as f64 - *y) * t;
        }
        *weight = if locked {
            1.
        } else {
            let goal = if center.is_some() { 1. } else { 0. };
            goal + (*weight - goal) * (-dt / 0.05).exp()
        };
        if *weight < 0.003 {
            *weight = 0.;
        }
    }

    /// 以秒为步长追赶指针，返回按朝向修正的地面速度，供走跑状态切换。
    pub fn advance(
        &mut self,
        dt: f32,
        now: f64,
        width: f32,
        height: f32,
        scale: f32,
        resting: bool,
    ) -> f32 {
        // 1. 缩放以指针为支点，同时平移插值起点，避免把缩放当成一次鼠标跳变。
        let dt = (dt as f64).clamp(0.0001, 0.05);
        let scale = scale as f64;
        let mut target = (
            self.pointer.x.clamp(0., width as f64) / scale,
            (self.pointer.y.clamp(0., height as f64) + self.drag_offset) / (scale * SIN),
        );
        self.resize(scale);
        if std::mem::take(&mut self.frozen) {
            let excess = (target.0 - self.body.0).hypot(target.1 - self.body.1) - REACH;
            if self.smooth_follow {
                self.fetch_speed = self.speed;
            } else if self.dash.is_none() && excess > 30. {
                self.start_dash(excess, 0.);
            }
        }
        if self.dash.is_some() {
            self.face_after = now + 0.45;
        }
        if resting && self.facing.is_none() && now > self.face_after && self.focus.2 == 0. {
            let angle = self.edge_safe_angle(width as f64, height as f64);
            if wrap(angle - self.yaw as f64).abs() > 0.25 {
                self.facing = Some((angle, 95.));
            }
        }
        if self
            .facing
            .is_some_and(|(a, _)| wrap(a - self.yaw as f64).abs() < 0.03)
        {
            self.facing = None;
        }
        // 2. 在两个渲染帧之间插值指针，每个子步最多 6 毫秒，稳定转向弹簧。
        let mut velocity = self.pointer_velocity(now);
        let (cx, cy, weight) = self.focus;
        if weight > 0. {
            target.0 += (cx / scale - target.0) * weight;
            target.1 += (cy / (scale * SIN) - target.1) * weight;
            velocity.0 *= 1. - weight;
            velocity.1 *= 1. - weight;
        }
        self.look = (velocity.0 as f32, velocity.1 as f32);
        let start = self.body;
        let steps = (dt / 0.006).ceil() as usize;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let x = self.previous.0 + (target.0 - self.previous.0) * t;
            let z = self.previous.1 + (target.1 - self.previous.1) * t;
            self.step(dt / steps as f64, x, z, velocity);
        }
        self.previous = target;
        self.x = (self.body.0 * scale) as f32;
        self.y = (self.body.1 * scale * SIN) as f32;
        // 3. 横移只部分计入步态，短暂急停靠 45 毫秒的惯性收步。
        let (sin, cos) = (self.yaw as f64).sin_cos();
        let vx = (self.body.0 - start.0) / dt;
        let vz = (self.body.1 - start.1) / dt;
        self.movement = (vx as f32, vz as f32);
        let forward = vx * sin + vz * cos;
        self.forward = if forward.abs() > 0.4 * vx.hypot(vz) {
            forward
        } else {
            0.
        };
        let speed = forward.hypot(0.45 * (vx * cos - vz * sin));
        self.speed += (speed - self.speed) * (1. - (-dt / 0.045).exp());
        (self.speed * sin.hypot(cos * 0.72)) as f32
    }

    /// 预测指针去向，积分朝向和身体位置。地面纵轴对应屏幕向下方向。
    fn step(&mut self, dt: f64, x: f64, z: f64, (vx, vz): (f64, f64)) {
        let dx = x - self.body.0;
        let dz = z - self.body.1;
        let distance = dx.hypot(dz);
        let speed = vx.hypot(vz * DEPTH);
        // 1. 连续倒退后才调头，速度降下或指针回到前方时恢复普通预测。
        let focus = self.focus.2;
        if self.retreat > 7. && speed > 110. && focus == 0. && self.facing.is_none() {
            self.reversed = true;
        }
        if speed < 70. || focus > 0. || dx * vx + dz * vz > 0.3 * REACH * vx.hypot(vz) {
            self.reversed = false;
        }
        let ease = smooth(150., 420., speed);
        let lead = ((0.045 + 0.07 * ease) * (1. - focus)).min(1.6 * REACH / vx.hypot(vz));
        let ahead = (dx + vx * lead, dz + vz * lead);
        if let Some((angle, rate)) = self.facing {
            let limit = rate / REACH * dt;
            self.heading = wrap(self.heading + wrap(angle - self.heading).clamp(-limit, limit));
        } else if self.reversed {
            self.heading = vx.atan2(vz);
        } else if focus < 0.3 && ahead.0.hypot(ahead.1) > (0.45 - 0.25 * ease) * REACH {
            self.heading = ahead.0.atan2(ahead.1);
        }
        // 2. 近乎反向时保持之前的旋转方向，防止左右来回抖动。
        let yaw = self.yaw as f64;
        let mut turn = wrap(self.heading - yaw);
        if turn.abs() > 2.6 && self.turn_sign == 0. {
            self.turn_sign = if yaw.sin() > 0. { -1. } else { 1. };
        }
        if turn.abs() > 2.4 && self.turn_sign != 0. && turn.signum() != self.turn_sign {
            turn += TAU * self.turn_sign;
        } else {
            self.turn_sign = if turn.abs() > 0.6 { turn.signum() } else { 0. };
        }
        // 视线先于肩胛转向，留下后脚换支点的时间。
        let follow = self
            .dash
            .as_ref()
            .and_then(|d| d.flick.as_ref())
            .map_or(1., |f| smooth(0.014, 0.091, f.age));
        let acceleration = 21. * 21. * turn * follow - 42. * self.angular_speed;
        self.angular_speed = (self.angular_speed + acceleration * dt).clamp(-17., 17.);
        let yaw = wrap(yaw + self.angular_speed * dt);
        self.yaw = yaw as f32;
        let (sin, cos) = yaw.sin_cos();

        // 3. 休息时绕指针转身；平时追到爪尖可及距离，突跳时按冲刺速度刹车。
        if self.facing.is_some() {
            let (u, v) = (dx - REACH * sin, dz - REACH * cos);
            let t = (700. * dt / u.hypot(v)).min(1.);
            self.body.0 += u * t;
            self.body.1 += v * t;
            return;
        }
        if let Some(dash) = &mut self.dash
            && let Some(flick) = &mut dash.flick
        {
            // 甩回原处时，没蹬地就不追；已起跑则先刹车，按最新位置改变方向。
            flick.age += dt;
            if flick.age < COIL {
                return;
            }
            let (x, y) = (dx * self.scale, dz * self.scale * SIN);
            let len = x.hypot(y);
            let gap = len * (1. - REACH / distance.max(REACH));
            let (vx, vy) = flick.velocity;
            if gap < 1.8 && vx.hypot(vy) < 95. {
                self.dash = None;
                return;
            }
            // 用剩余距离算制动速度，进出加速段都受地面推力限制。
            dash.limit = dash.limit.max((430. + gap * 0.62).min(1040.));
            let target = dash
                .limit
                .min((2. * 2850. * gap).sqrt())
                .min(12.5 * gap + 18.);
            let k = target / len.max(0.01);
            let (ax, ay) = (x * k - vx, y * k - vy);
            let force = if ax * vx + ay * vy < 0. { 4100. } else { 2900. };
            let gain = (force * dt / ax.hypot(ay).max(0.01)).min(1.);
            let next = (vx + gain * ax, vy + gain * ay);
            self.body.0 += (vx + next.0) * 0.5 * dt / self.scale;
            self.body.1 += (vy + next.1) * 0.5 * dt / (self.scale * SIN);
            // 抬爪时机按地面速度估算，屏幕上的纵向位移需要还原透视。
            dash.speed = next.0.hypot(next.1 / SIN) / self.scale;
            flick.velocity = next;
            return;
        }
        if self.smooth_follow {
            if distance > REACH {
                let excess = distance - REACH;
                let desired = (excess * 5.8).min(1050.).min((2. * 3000. * excess).sqrt());
                let rate = if desired > self.fetch_speed {
                    3400.
                } else {
                    4200.
                };
                let delta = desired - self.fetch_speed;
                self.fetch_speed += delta.clamp(-rate * dt, rate * dt);
                let step = (self.fetch_speed * dt).min(excess);
                self.body.0 += dx / distance * step;
                self.body.1 += dz / distance * step;
                return;
            }
            self.fetch_speed *= (-dt / 0.05).exp();
        } else if distance > REACH {
            let excess = distance - REACH;
            let remaining = if let Some(dash) = &mut self.dash {
                dash.limit = dash.limit.max((excess * 1.30).clamp(520., 1080.));
                let accel = (dash.limit * 3.1).clamp(1500., 3400.);
                dash.speed = (dash.speed + accel * dt)
                    .min(dash.limit)
                    .min(excess * 5.4 + 75.);
                let remaining = (excess - dash.speed * dt).max(0.);
                if remaining < 5. {
                    self.dash = None;
                }
                remaining
            } else if dx.hypot(dz * SIN) * self.scale > 175. {
                self.start_dash(excess, self.speed);
                excess
            } else {
                let persp = dx.hypot(dz * DEPTH).max(1e-6);
                let max_step = 1020. * (distance / persp) * dt;
                (excess * (-dt / 0.038).exp()).max(excess - max_step)
            };
            self.body.0 += dx / distance * (excess - remaining);
            self.body.1 += dz / distance * (excess - remaining);
        } else {
            self.dash = None;
        }
        if self.dash.is_some() {
            return;
        }

        // 4. 鼠标移到身体下方时退让并侧移，留出前爪的活动空间。
        let dx = x - self.body.0;
        let dz = z - self.body.1;
        let distance = dx.hypot(dz);
        let alignment = if distance < 0.45 * REACH {
            1.
        } else {
            smooth(-0.1, 0.7, (dx * sin + dz * cos) / distance)
        };
        let (u, v) = (dx - REACH * sin, dz - REACH * cos);
        let gap = u.hypot(v);
        let retreat = smooth(4., 13., self.retreat) * (1. - smooth(95., 125., speed));
        let forward = vx * sin + vz * cos;
        if gap > 1e-6 {
            let limit = 200. * gap / u.hypot(v * DEPTH)
                * alignment
                * (1. - 0.92 * smooth(260., 700., speed))
                * if distance < REACH + 0.5 { 1. } else { 0.4 }
                * if self.reversed { 0.15 } else { 1. };
            let step = (1. - 0.85 * retreat * smooth(4., 25., -forward))
                * (gap * (1. - (-dt / 0.06).exp())).min(limit * dt);
            self.body.0 += u / gap * step;
            self.body.1 += v / gap * step;
        }
        if forward < -4. {
            self.retreat = (self.retreat - forward * dt * sin.hypot(cos * DEPTH)).min(60.);
            let lateral = vx * cos - vz * sin;
            if lateral.abs() > 0.3 * speed {
                if self.retreat < 10. {
                    self.sidestep = -lateral.signum();
                }
            } else if self.sidestep == 0. {
                self.sidestep = if sin > 0. { 1. } else { -1. };
            }
            let step = (5.5 * retreat * -forward).min(430.) * dt * self.sidestep;
            self.body.0 += cos * step;
            self.body.1 -= sin * step;
        } else {
            self.retreat = (self.retreat - (40. + forward.max(0.)) * dt).max(0.);
            if self.retreat == 0. {
                self.sidestep = 0.;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gait::Gait, rig::Clip};

    #[test]
    fn chase_and_brake_match_original_controller() {
        // 2560×1600 桌面，以 1200 px/s 向右移动 0.4 秒后急停：验证帧率一致性与温和自然档速度上限。
        let mut results = Vec::new();
        for hz in [60, 240] {
            let mut c = Chase::new(1200., 700., 0.78);
            let dt = 1. / hz as f32;
            let mut moving_x = 0.;
            for i in 0..=hz * 2 {
                let now = i as f64 / hz as f64;
                if i == 0 || (i > hz && i <= hz * 7 / 5) {
                    let x = 1200. + (now - 1.).max(0.) * 1200.;
                    c.moved(x as f32, 700., now);
                }
                let speed = c.advance(dt, now, 2560., 1600., 0.78, now > 0.5 && now <= 1.);
                if i == hz * 7 / 5 {
                    moving_x = c.x;
                    let rate = Gait::default().rate(Clip::Run, 0.4, &c);
                    assert!(
                        c.x > 1400. && c.x < 1640.,
                        "{hz}Hz moving x out of range: {}",
                        c.x
                    );
                    assert!(
                        speed > 500. && speed < 1200.,
                        "{hz}Hz speed out of range: {speed}"
                    );
                    assert!(
                        rate <= 3.85,
                        "{hz}Hz run gait rate too high: {rate}"
                    );
                }
            }
            assert!(
                (c.x - 1647.2).abs() < 2.0 && (c.y - 700.).abs() < 0.2,
                "{hz}Hz final brake pos drifted: ({:.2}, {:.2})",
                c.x,
                c.y
            );
            results.push((moving_x, c.x));
        }
        assert!(
            (results[0].0 - results[1].0).abs() < 1.5
                && (results[0].1 - results[1].1).abs() < 1.5,
            "60Hz vs 240Hz diverged: {results:?}"
        );
    }

    #[test]
    fn resume_from_spin_accelerates_from_current_position() {
        let mut c = Chase::new(500., 500., 0.78);
        c.moved(540., 460., 0.1);
        c.advance(1. / 60., 0.1, 1600., 900., 0.78, false);
        let before = (c.x, c.y);
        c.moved(1200., 470., 1.);
        c.yaw = 0.;
        c.stop();
        assert_eq!((c.x, c.y, c.yaw), (before.0, before.1, 0.));
        assert_eq!(Gait::default().rate(Clip::Walk, 0., &c), 0.);
        c.advance(1. / 60., 1.1, 1600., 900., 0.78, false);
        assert!((0.1..20.).contains(&(c.x - before.0)));
        assert!(c.yaw > 0.);
    }

    #[test]
    fn resume_from_freeze_runs_smoothly_without_teleporting() {
        let mut c = Chase::new(200., 400., 0.78);
        let dt = 1. / 60.0_f32;
        let mut t = 0.0_f64;
        for i in 1..=50 {
            t += dt as f64;
            // 冻结期间以小步长把指针移到 1000px 外，不触发大跳变判断。
            c.moved(200. + i as f32 * 20., 400., t);
            c.freeze(dt, t, 0.78);
        }
        let mut prev = (c.x, c.y);
        let mut max_step = 0.0_f32;
        for _ in 0..180 {
            t += dt as f64;
            c.advance(dt, t, 2000., 1000., 0.78, false);
            let step = (c.x - prev.0).hypot(c.y - prev.1);
            max_step = max_step.max(step);
            prev = (c.x, c.y);
        }
        assert!(
            max_step < 30.0,
            "resuming after freeze teleported in one frame: max_step={max_step:.2}"
        );
        assert!(
            (c.x - 1200.).hypot(c.y - 400.) < 45.,
            "cat should smoothly reach target: ({:.1}, {:.1})",
            c.x,
            c.y
        );
    }

    #[test]
    fn smooth_follow_has_no_single_frame_teleport_or_stall() {
        let mut c = Chase::new(500., 400., 0.55);
        c.set_smooth_follow(true);
        let dt = 1. / 60.0_f32;
        let mut t = 0.0_f64;

        // 1. 纵向跳变 90px（小缩放下地面距离很大）：首帧即开始移动，且无单帧硬拉。
        let start_pos = (c.x, c.y);
        t += dt as f64;
        c.moved(500., 490., t);
        c.advance(dt, t, 2000., 1200., 0.55, false);
        let first_step = (c.x - start_pos.0).hypot(c.y - start_pos.1);
        assert!(
            first_step > 0.05,
            "smooth follow should move on the first frame without stalling: first_step={first_step:.3}"
        );

        let mut prev = (c.x, c.y);
        let mut max_step = first_step;
        for _ in 0..45 {
            t += dt as f64;
            c.advance(dt, t, 2000., 1200., 0.55, false);
            let step = (c.x - prev.0).hypot(c.y - prev.1);
            max_step = max_step.max(step);
            prev = (c.x, c.y);
        }

        // 2. 对角跳变 260px：同样无单帧顿挫与大跳变，并在合理时间内收敛到目标。
        let before_diag = (c.x, c.y);
        t += dt as f64;
        c.moved(700., 650., t);
        c.advance(dt, t, 2000., 1200., 0.55, false);
        let diag_first = (c.x - before_diag.0).hypot(c.y - before_diag.1);
        assert!(
            diag_first > 0.05,
            "smooth follow should move immediately on diagonal jump: diag_first={diag_first:.3}"
        );
        max_step = max_step.max(diag_first);
        prev = (c.x, c.y);
        for _ in 0..90 {
            t += dt as f64;
            c.advance(dt, t, 2000., 1200., 0.55, false);
            let step = (c.x - prev.0).hypot(c.y - prev.1);
            max_step = max_step.max(step);
            prev = (c.x, c.y);
        }
        assert!(
            max_step < 24.0,
            "smooth follow teleported in one frame: max_step={max_step:.2}"
        );
        assert!(
            (c.x - 700.).hypot(c.y - 650.) < 45.,
            "smooth follow should converge near target: ({:.1}, {:.1})",
            c.x,
            c.y
        );
    }
}
