//! 以逻辑像素和秒推进动画。鼠标移动、托盘设置、绘制各自独立调度。
use crate::chase::Chase;
use crate::gait::Gait;
use crate::gesture::{Center, Gesture};
use crate::layers::{Follow, Layers};
use crate::rig::{
    Clip::{self, *},
    Frame, Pose, SIN, Transition, smooth,
};
use std::f32::consts::FRAC_PI_4;

/// 原版趴下动作与坐姿最接近的采样点，以及起身时骨盆达到站姿高度 80% 的采样点。
const SIT_AT: f32 = 0.2775;
const RISE_AT: f32 = 0.36;

#[derive(Default)]
struct Rolling {
    /// 本帧累计滚动像素、平滑后的像素速度和滚动方向。
    delta: f32,
    speed: f32,
    direction: f32,
    /// 停滚倒计时（秒）、每秒翻滚圈数和累计圈数。
    remaining: f32,
    rate: f32,
    turns: f32,
}

impl Rolling {
    /// 连续滚动随输入速度加速，停止后从当前方向补到站立姿势。
    fn step(&mut self, dt: f32, phase: &mut f32) -> bool {
        // 1. 平滑滚轮脉冲，松手后保持足够的收尾速度。
        let scrolling = self.remaining > 0.;
        self.speed += (self.delta.abs() / dt - self.speed) * (1. - (-dt / 0.14).exp());
        self.delta = 0.;
        let target = if scrolling {
            self.direction * (1.15 + 1.85 * smooth((self.speed - 250.) / 4250.))
        } else {
            self.direction * self.rate.abs().max(3.3)
        };
        self.remaining -= dt;
        self.rate += (target - self.rate) * (1. - (-dt / 0.07).exp());
        // 2. 正向和反向都在经过 0.9 相位且至少滚过 0.6 圈时收尾。
        let before = *phase - 0.9;
        *phase += self.rate * dt;
        self.turns += self.rate.abs() * dt;
        !scrolling && self.turns > 0.6 && before.floor() != (*phase - 0.9).floor()
    }
}

pub struct Cat {
    pub chase: Chase,
    /// 猫图层相对追赶位置的留白，单位为缩放前的屏幕像素。
    /// 单独保存偏移，拍击和拖动仍然瞄准真实的指针位置。
    clearance: (f32, f32),
    /// 转晕期间独立调整显示朝向，恢复后再交给追踪器。
    yaw: f32,
    pub clip: Clip,
    pub phase: f32,
    pose: Frame,
    previous: Frame,
    last_dt: f32,
    transition: Option<Transition>,
    /// 启动动画独立淡出，不向下一次走跑的支撑爪写入坐姿落点。
    intro: Option<(Frame, Transition)>,
    idle: f64,
    /// 当帧有效移动后从零开始记静止时间。
    moved_this_frame: bool,
    target: (f32, f32),
    pub layers: Layers,
    feet: Gait,
    follow: Follow,
    /// 快速起身的剩余弹跳权重，0.3 秒内衰减到零。
    wake_jump: f32,
    /// 保留原版特效循环相位，避免切换动作时重置。
    effects: f32,
    eye_angle: f32,
    roll: Rolling,
    gesture: Gesture,
    /// 转晕后所有手势冷却，撒娇后仅轻摇冷却。使用单调时间，单位秒。
    spin_until: f64,
    purr_until: f64,
    /// 撒娇期间固定的摇动中心，以及指针连续远离中心的秒数。
    center: Center,
    far: f32,
    /// 走停和起跑的持续确认时间，单位秒。
    slow: f64,
    fast: f32,
    /// 大幅移动时只播放快速起身，保留起身前的位置用于判断累计位移。
    fast_wake: bool,
    anchor: (f32, f32),
}

impl Cat {
    pub fn new(x: f32, y: f32, scale: f32) -> Self {
        let pose = Idle.frame(0.);
        let mut gesture = Gesture::default();
        gesture.moved(x, y, 0.);
        Self {
            chase: Chase::new(x, y, scale),
            clearance: Self::pointer_clearance(-FRAC_PI_4),
            yaw: -FRAC_PI_4,
            clip: Loading,
            phase: 0.,
            pose,
            previous: pose,
            last_dt: 1. / 60.,
            transition: None,
            intro: None,
            idle: 0.,
            moved_this_frame: false,
            target: (x, y),
            layers: Default::default(),
            feet: Default::default(),
            follow: Default::default(),
            wake_jump: 0.,
            effects: 0.,
            eye_angle: 0.,
            roll: Default::default(),
            gesture,
            spin_until: 0.,
            purr_until: 0.,
            center: Center::default(),
            far: 0.,
            slow: 0.,
            fast: 0.,
            fast_wake: false,
            anchor: (x, y),
        }
    }

    /// 按朝向给指针留出空间。
    /// @param yaw 追赶朝向，单位为弧度
    /// @return 猫图层在屏幕上的偏移，尚未乘以猫的缩放比例
    fn pointer_clearance(yaw: f32) -> (f32, f32) {
        // 朝屏幕上方走时，头和耳朵会投影到爪子前面，额外让出头部高度。
        let (sin, cos) = yaw.sin_cos();
        let head = 60. * (-cos).max(0.).powi(2);
        (-sin * (26. + head * 0.75), -cos * (26. + head))
    }

    /// 计算猫与其特效共用的绘制原点。
    /// @param scale 猫的缩放比例
    /// @return 当前屏幕内的逻辑像素坐标
    pub fn position(&self, scale: f32) -> (f32, f32) {
        (
            self.chase.x + self.clearance.0 * scale,
            self.chase.y + self.clearance.1 * scale,
        )
    }

    /// 保留进屏动画的最后一帧，在绘制副本上完成短过渡。
    fn finish_intro(&mut self) {
        let mut pose = Loading.frame(self.phase);
        pose.yaw -= 0.47;
        self.intro = Some((pose, Transition::new(0.12)));
    }

    /// 按动作指定过渡秒数，保留上一动作在切换瞬间的姿态和速度。
    fn switch(&mut self, next: Clip, duration: f32) {
        if self.clip == Loading {
            self.finish_intro();
        }
        self.transition = Some(Transition::new(duration));
        if matches!(self.clip, Spin | Purr | LieDown) {
            // 退出旋转动作时将局部偏航转给身体，避免突然回转。
            let turn = self.pose.yaw;
            self.yaw = (self.yaw + turn).sin().atan2((self.yaw + turn).cos());
            self.chase.yaw = self.yaw;
            self.previous.yaw -= turn;
            self.pose.yaw = 0.;
            self.chase.stop();
        }
        if self.clip == Wake || self.clip == Spin || self.clip == Purr {
            self.anchor = self.target;
        }
        self.phase = match next {
            LieDown => SIT_AT,
            Walk | Run => self.feet.match_phase(next, &self.chase),
            _ => 0.,
        };
        self.clip = next;
        if matches!(next, Spin | Purr) {
            self.layers = Layers::default();
            self.chase.cancel_turn();
        }
        if !matches!(next, Idle | Walk | Run) {
            self.slow = 0.;
            self.fast = 0.;
        }
    }

    /// 每个输入点都更新追赶目标，转晕期间只记位置，恢复后再追。
    pub fn moved(&mut self, x: f32, y: f32, pressed: bool, now: f64) {
        let (u, v) = self.target;
        if (x, y) == (u, v) {
            return;
        }
        // 1. 细小移动也要送入手势识别，避免丢掉缓慢起步时的首段折返。
        self.target = (x, y);
        self.chase.moved(x, y, now);
        if self.clip == Spin {
            return;
        }
        // 2. 重摇可以覆盖撒娇，拖拽和晕倒冷却期的坐标不参与下一次手势。
        if pressed || now < self.spin_until {
            self.gesture.reset();
        } else if let Some(next) = self.gesture.moved(x, y, now) {
            if next == Spin {
                self.gesture.reset();
                self.switch(Spin, 0.1);
                return;
            }
            if self.clip != Purr
                && now >= self.purr_until
                && let Some((center, _)) = self.gesture.center
            {
                self.center = center;
                self.far = 0.;
                self.switch(Purr, 0.1);
                return;
            }
        }
        // 3. 刚开始趴下时直接站回去，深睡时按累计移动距离决定是否加快起身。
        let distance = (x - self.anchor.0).hypot(y - self.anchor.1);
        let threshold = match self.clip {
            Sleep | LieDown => 5.,
            Sit => 3.5,
            _ => 2.5,
        };
        if !pressed && distance <= threshold {
            return;
        }
        self.moved_this_frame = true;
        self.idle = 0.;
        match self.clip {
            Sit | Loading => self.switch(Idle, 0.17),
            LieDown if self.phase < SIT_AT + 0.12 => self.switch(Idle, 0.17),
            Sleep | LieDown => {
                self.fast_wake = distance > 26.;
                self.wake_jump = if self.fast_wake { 1. } else { 0. };
                self.switch(Wake, if self.clip == Sleep { 0.05 } else { 0.12 });
            }
            Wake if !self.fast_wake => {
                self.fast_wake = distance > 26.;
                if self.fast_wake && self.phase < RISE_AT {
                    self.wake_jump = 1.;
                }
            }
            _ => {}
        }
        if self.clip != Wake {
            self.anchor = self.target;
        }
    }

    /// 喵叫保留当前的走跑、拍击和坐姿，只在趴下或睡眠时起身。
    pub fn meow(&mut self) {
        if self.clip == Spin {
            return;
        }
        self.idle = 0.;
        if matches!(self.clip, Sleep | LieDown | Wake | Loading) {
            self.switch(Idle, 0.16);
        }
        self.layers.meow();
    }

    /// 拍击作为独立动作叠加，冲刺时先排队，接近指针再抬爪。
    pub fn press(&mut self, paw: Clip) {
        if self.clip == Spin {
            return;
        }
        self.idle = 0.;
        self.gesture.reset();
        self.chase.cancel_turn();
        if !matches!(self.clip, Idle | Walk | Run) {
            self.switch(Idle, 0.13);
        }
        self.layers.press(paw);
    }

    /// 拖拽开始时释放拍击队列，将球的大小转换为前爪抬起高度。
    pub fn grab(&mut self, height: f64, dy: f64) {
        self.idle = 0.;
        self.gesture.reset();
        self.chase.cancel_turn();
        if !matches!(self.clip, Idle | Walk | Run) {
            self.switch(Idle, 0.16);
        }
        self.layers.grab(height, dy);
    }

    /// evdev 每格折算为原桌面版的 100 像素，保留主滚动轴的方向。
    pub fn scroll(&mut self, x: i32, y: i32) {
        if self.clip == Spin || self.layers.busy() || (x, y) == (0, 0) {
            return;
        }
        self.idle = 0.;
        if self.clip != Roll {
            self.roll = Rolling::default();
            self.chase.face_roll();
            self.switch(Roll, 0.15)
        }
        let delta = if y.unsigned_abs() >= x.unsigned_abs() {
            y
        } else {
            x
        };
        self.roll.delta += -100. * delta.clamp(-6, 6) as f32;
        self.roll.direction = -delta.signum() as f32;
        self.roll.remaining = 0.16;
    }

    /// 低占用选项只限制活动帧率，睡眠总是优先降帧。
    pub fn fps(&self, hz: u32, limited: bool) -> u32 {
        let limit = match self.clip {
            Sleep => 12,
            Sit | Idle
                if self.idle > 0.45
                    && self.transition.is_none()
                    && self.intro.is_none()
                    && !self.chase.turning() =>
            {
                30
            }
            _ if limited => 60,
            _ => hz,
        };
        hz.clamp(1, limit.max(1))
    }

    /// 走停、走跑采用不同进出阈值，短暂的速度变化不反复切动作。
    fn gait(&mut self, elapsed: f64, speed: f32, held: bool) {
        let dt = elapsed as f32;
        self.slow = if speed < 9. { self.slow + elapsed } else { 0. };
        self.fast = if speed > 185. { self.fast + dt } else { 0. };
        let next = match self.clip {
            Run if held => Walk,
            Run if speed < 20. => Idle,
            Run if speed < 130. => Walk,
            Run => Run,
            _ if !held && self.fast > 0.07 * (1. - smooth((speed - 190.) / 100.)) => Run,
            Walk if self.slow > 0.05 => Idle,
            Idle if speed > 20. && !self.chase.turning() => Walk,
            Idle if self.idle > 1. && !self.chase.turning() && !self.chase.dashing() => Sit,
            _ => self.clip,
        };
        if next != self.clip {
            let duration = match next {
                Sit => 0.34,
                Idle => 0.17,
                _ if self.clip == Idle => 0.13,
                _ => 0.11,
            };
            self.switch(next, duration);
        }
        if self.clip == Sit {
            return;
        }
        let rate = if matches!(self.clip, Walk | Run) {
            self.feet.rate(self.clip, self.phase, &self.chase)
        } else {
            1. / self.clip.duration()
        };
        self.phase += dt * rate;
    }

    /// 转三圈、跌倒、爬起均由原版骨架驱动。底座停在原地，只调整最终朝向。
    fn spin(&mut self, dt: f32, now: f64) {
        self.phase += dt / Spin.duration();
        if self.phase > 0.05 && self.phase < 0.4 {
            let turn = -FRAC_PI_4 - self.yaw;
            self.yaw += turn.sin().atan2(turn.cos())
                * (dt / ((0.4 - self.phase) * Spin.duration())).min(1.);
        }
        if self.phase >= 1. {
            self.spin_until = now + 1.2;
            self.switch(Idle, 0.12);
        }
    }

    /// 以渲染间隔推进姿态，用输入时钟查询追踪速度和手势冷却时间。
    pub fn advance(
        &mut self,
        elapsed: f64,
        now: f64,
        width: f32,
        height: f32,
        scale: f32,
        held: bool,
    ) -> Pose {
        // 1. 拖拽、喵叫和拍击有独立时钟，不阻塞底层步态或彼此重置。
        let elapsed = elapsed.clamp(0.001, 0.05);
        let dt = elapsed as f32;
        self.chase
            .set_drag_offset(if held { self.layers.offset() } else { 0. }, dt);
        self.idle = if std::mem::take(&mut self.moved_this_frame)
            || held
            || self.layers.busy()
            || self.layers.meowing()
            || self.chase.dashing()
            || matches!(self.clip, Spin | Purr | Roll | Wake)
        {
            0.
        } else {
            self.idle + elapsed
        };
        // 2. 轻摇时盯住摇动中心。移出范围超过 140 毫秒才打断，避免正常折返误触。
        let distance = |c: Center| (self.target.0 - c.x).hypot((self.target.1 - c.y) / SIN);
        if self.clip == Purr {
            self.far = if distance(self.center) > (80. * scale).max(1.2 * self.center.length) {
                self.far + dt
            } else {
                0.
            };
        }
        let focus = if self.clip == Purr {
            Some((self.center.x, self.center.y))
        } else {
            self.gesture
                .center
                .filter(|(c, until)| now < *until && distance(*c) <= c.length * 1.25 + 40. * scale)
                .map(|(c, _)| (c.x, c.y))
        };
        self.chase.focus(focus, self.clip == Purr, dt);
        if self.layers.calling() && !self.layers.busy() {
            self.chase.face_meow(width, height);
        }
        let speed = if matches!(self.clip, Spin | Sleep | LieDown | Sit)
            || self.clip == Wake && !self.fast_wake
        {
            self.chase.freeze(dt, now, scale);
            0.
        } else {
            self.chase.advance(
                dt,
                now,
                width,
                height,
                scale,
                self.idle > 0.5 && self.clip == Idle,
            )
        };
        // 3. 走跑由实际位移驱动，独立动作使用各自的收尾和衔接时长。
        match self.clip {
            Spin => self.spin(dt, now),
            Idle | Walk | Run => self.gait(elapsed, speed, held),
            Roll => {
                if self.roll.step(dt, &mut self.phase) {
                    self.switch(Idle, 0.26);
                }
            }
            _ => {
                self.phase += dt
                    * if self.clip == Wake && self.fast_wake {
                        RISE_AT / 0.26
                    } else {
                        1. / self.clip.duration()
                    };
                let done = self.phase >= 1.;
                match self.clip {
                    Loading if self.phase >= 0.25 => {
                        self.finish_intro();
                        self.clip = Idle;
                        self.phase = self.idle as f32 / Idle.duration();
                    }
                    Purr if done || self.far > 0.14 => {
                        self.purr_until = now + 1.2;
                        self.switch(Idle, if done { 0.1 } else { 0.14 });
                    }
                    Sit if self.idle > 2.2 => self.switch(LieDown, 0.12),
                    LieDown if done => self.switch(Sleep, 0.05),
                    Wake if self.fast_wake && self.phase >= RISE_AT => self.switch(Idle, 0.18),
                    Wake if done => self.switch(Idle, 0.05),
                    _ => {}
                }
            }
        }
        // 4. 在局部姿态上叠加动作，再根据腰、背、头、尾原有速度进行过渡。
        self.phase = self.phase.rem_euclid(1.);
        // 进屏的等待动画只覆盖显示，避免坐姿的后脚锁定干扰第一次起跑。
        let mut frame = if self.clip == Loading {
            Idle.frame(self.idle as f32 / Idle.duration())
        } else {
            self.clip.frame(self.phase)
        };
        self.feet.stretch(&mut frame, self.clip);
        if self
            .layers
            .strike(&mut frame, &self.chase, matches!(self.clip, Walk | Run), dt)
        {
            self.transition = Some(Transition::new(0.07));
        }
        let active = self.layers.overlay(&mut frame, &self.chase, held, dt);
        if let Some(fade) = &mut self.transition
            && fade.apply(&mut frame, self.pose, self.previous, self.last_dt, dt)
        {
            self.transition = None;
        }
        self.previous = self.pose;
        self.pose = frame;
        self.last_dt = dt;
        if self.clip == Spin {
            self.eye_angle = frame.face[13];
        }
        frame.face[13] = self.eye_angle;
        self.effects = if matches!(self.clip, Sleep | Spin | Purr) {
            frame.face[14]
        } else {
            (self.effects + dt * 0.35).fract()
        };
        frame.face[14] = self.effects;
        // 5. 先让头和尾巴响应惯性，再把爪子固定到地面、指针或球上，最后求解三维关节。
        self.follow.apply(
            &mut frame,
            &self.chase,
            self.clip,
            active != [false; 2] && !held,
            dt,
        );
        self.wake_jump = (self.wake_jump - dt / 0.3).max(0.);
        self.feet.plant(
            &mut frame,
            &self.chase,
            self.clip,
            dt,
            active,
            11. * (std::f32::consts::PI * self.wake_jump).sin(),
        );
        self.layers.reach(&mut frame, &self.chase, scale, active);
        if active != [false; 2] {
            self.feet.adjust_front(&frame, &self.chase);
        }
        // 6. 抬爪时靠近目标，收爪后平滑退回。转晕期间保持原地旋转。
        if self.clip != Spin {
            let ((dx, dy), tau) = if held || self.layers.busy() {
                ((0., 0.), 0.032)
            } else {
                (Self::pointer_clearance(self.chase.yaw), 0.08)
            };
            let blend = 1. - (-dt / tau).exp();
            self.clearance.0 += (dx - self.clearance.0) * blend;
            self.clearance.1 += (dy - self.clearance.1) * blend;
        }
        if self.clip == Loading {
            return Loading.frame(self.phase).solve().project(-0.47);
        }
        if self.clip != Spin {
            self.yaw = self.chase.yaw;
        }
        frame.yaw += self.yaw;
        if let Some((pose, fade)) = &mut self.intro
            && fade.apply(&mut frame, *pose, *pose, dt, dt)
        {
            self.intro = None;
        }
        frame.solve().project(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_then_volume_and_pointer_interrupts() {
        let mut c = Cat::new(450., 350., 0.78);
        let step = |c: &mut Cat| c.advance(1. / 60., 0., 900., 700., 0.78, false);
        assert_eq!(c.clip, Loading);
        assert_eq!(step(&mut c).face[11], 1.);
        for _ in 0..50 {
            step(&mut c);
        }
        assert_eq!(c.clip, Idle);
        c.meow();
        for _ in 0..45 {
            step(&mut c);
        }
        assert_eq!(c.layers.state(c.clip, false), Meow);
        c.meow();
        assert!(step(&mut c).face[12] > 0.9);
        for _ in 0..65 {
            step(&mut c);
        }
        assert_eq!(c.layers.state(c.clip, false), Idle);
        c.meow();
        c.press(Left);
        step(&mut c);
        assert_eq!(c.layers.state(c.clip, false), Left);
    }

    #[test]
    fn sleep_and_wake() {
        let mut c = Cat::new(400., 400., 0.78);
        let step = |c: &mut Cat| c.advance(1. / 60., 0., 1200., 800., 0.78, false);
        for _ in 0..90 {
            step(&mut c);
        }
        assert_eq!(c.clip, Sit);
        for _ in 0..220 {
            step(&mut c);
        }
        assert_eq!(c.clip, Sleep);
        for limited in [true, false] {
            assert_eq!(c.fps(240, limited), 12)
        }
        c.moved(400., 400., false, 5.2);
        assert_eq!(c.clip, Sleep);
        c.moved(520., 420., false, 5.3);
        assert_eq!(c.clip, Wake);
        assert_eq!(c.fps(240, true), 60);
    }

    #[test]
    fn original_shake_timing_and_purr_interruption() {
        for (hz, fast, soft) in [(60, 53, 48), (240, 208, 195)] {
            for (rx, ry, freq, expected, frame) in
                [(120., 48., 3., Spin, fast), (35., 0., 2., Purr, soft)]
            {
                let mut c = Cat::new(1200. + rx as f32, 700., 0.78);
                let dt = 1. / hz as f64;
                for i in 0..=hz + frame {
                    let now = i as f64 / hz as f64;
                    let (s, co) = ((now - 1.).max(0.) * std::f64::consts::TAU * freq).sin_cos();
                    c.moved(
                        1200. + (rx * co).round() as f32,
                        700. + (ry * s).round() as f32,
                        false,
                        now,
                    );
                    c.advance(dt, now, 2560., 1600., 0.78, false);
                    if i < hz + frame {
                        assert_ne!(c.clip, expected);
                    }
                }
                assert_eq!(c.clip, expected);
                if expected == Purr {
                    c.moved(1700., 700., false, 2.);
                    for i in 1..=hz / 5 {
                        c.advance(dt, 2. + i as f64 / hz as f64, 2560., 1600., 0.78, false);
                        if i <= hz / 10 {
                            assert_eq!(c.clip, Purr);
                        }
                    }
                    assert_ne!(c.clip, Purr);
                }
            }
        }
    }

    /// 原版 2560×1600、缩放 0.78，右移 1200 px/s 时左击，另一侧和后腿仍维持跑步。
    #[test]
    fn running_strike_preserves_other_legs() {
        for (hz, left, right, rear) in [
            (60, 55.6105, -8.2304, 7.9278),
            (240, 53.8996, 2.2562, 6.9884),
        ] {
            let mut c = Cat::new(1200., 700., 0.78);
            for i in 0..=hz * 9 / 5 {
                let t = i as f64 / hz as f64;
                c.moved(
                    1200. + ((t - 1.5).max(0.) * 1200.).round() as f32,
                    700.,
                    false,
                    t,
                );
                if i == hz * 33 / 20 {
                    // 平时猫与指针保持距离，挥爪时要回到原来的拍击位置。
                    let (x, y) = c.position(0.78);
                    assert!((c.chase.x - x).hypot(c.chase.y - y) > 10.);
                    c.press(Left);
                }
                let p = c.advance(1. / hz as f64, t, 2560., 1600., 0.78, false);
                if i == hz * 9 / 5 {
                    assert_eq!(c.clip, Run);
                    assert_eq!(c.layers.state(c.clip, false), Left);
                    let (x, y) = c.position(0.78);
                    assert!((c.chase.x - x).hypot(c.chase.y - y) < 0.5);
                    for (j, expected) in [(12, left), (17, right), (22, rear)] {
                        assert!(
                            (p.joints[j].0 - expected).abs() < 0.05,
                            "{hz} {j} {} {expected}",
                            p.joints[j].0
                        );
                    }
                }
            }
        }
    }

    /// 双爪靠近时接管球心，放下后释放锚点。
    #[test]
    fn grip_matches_original_drag_and_release() {
        let mut c = Cat::new(1200., 700., 0.78);
        for i in 0..=180 {
            let t = i as f64 / 60.;
            let held = (90..150).contains(&i);
            c.moved(
                1200. + ((t - 1.5).clamp(0., 0.4) * 300.).round() as f32,
                700.,
                held,
                t,
            );
            if i == 90 {
                c.grab(17. * 1.45, 17. * 0.78 * crate::rig::COS as f64);
            }
            let p = c.advance(1. / 60., t, 2560., 1600., 0.78, held);
            if i == 118 {
                assert_eq!(c.position(0.78), (c.chase.x, c.chase.y));
                let (x, y, g) = c.layers.grip.unwrap();
                assert!((x - 1320.).abs() < 0.01 && (y - 712.2906).abs() < 0.01 && g > 0.998);
                assert!((p.joints[12].1 + 26.2035).abs() < 0.05);
                assert!((p.joints[17].1 + 21.9492).abs() < 0.05);
            }
        }
        assert!(c.layers.grip.is_none());
    }
}
