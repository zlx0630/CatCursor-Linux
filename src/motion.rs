//! 以逻辑像素和秒推进动画。鼠标移动、托盘设置、绘制各自独立调度。
use crate::chase::Chase;
use crate::cursor::CursorShape;
use crate::details::Details;
use crate::easter::Easter;
use crate::gait::Gait;
use crate::gesture::{Center, Gesture};
use crate::hunt::Hunt;
use crate::interact::Interact;
use crate::layers::{Follow, Layers};
use crate::pet::Pet;
use crate::rest::Rest;
use crate::rig::{
    Clip::{self, *},
    Frame, Point, Pose, Prop, SIN, Transition, smooth,
};
use std::f32::consts::{FRAC_PI_4, PI};

/// 原版趴下动作与坐姿最接近的采样点，以及起身时骨盆达到站姿高度 80% 的采样点。
const SIT_AT: f32 = 0.2775;
const RISE_AT: f32 = 0.36;
/// 点击小瓢虫时双爪飞扑、按住及轻跳回退的总时长（秒）。
const BUG_POUNCE_DUR: f32 = 0.56;

/// 托盘分别控制六种行为，关闭后仍保留原有的追赶和输入响应。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Behaviors {
    /// 清醒状态下的眼睛、耳朵、尾尖微动作与粉色肉垫。
    pub details: bool,
    /// 缓慢移动后停住时允许猫飞扑。
    pub hunt: bool,
    /// 坐下后允许猫整理毛发或伸展。
    pub rest: bool,
    /// 快速甩出毛线球后允许追球。
    pub fetch: bool,
    /// 鼠标在猫头附近轻柔来回蹭时触发抚摸互动。
    pub pet: bool,
    /// 连续转晕生气、追蝴蝶、追尾巴、打喷嚏和睡觉做梦彩蛋。
    pub easter: bool,
}

impl Default for Behaviors {
    fn default() -> Self {
        Self {
            details: true,
            hunt: true,
            rest: true,
            fetch: true,
            pet: true,
            easter: true,
        }
    }
}

#[derive(Default)]
struct ScrollReact {
    /// 平滑后的垂直滚动方向与强度（正=向上滚，负=向下滚），范围 [-1, 1]。
    pitch: f32,
    /// 平滑后的水平滚动方向与强度，范围 [-1, 1]。
    yaw: f32,
    /// 近期累计滚动强度，用于控制动作持续时长与划爪速度。
    energy: f32,
    /// 抬头低头、眼神跟随与前爪帮划的整体权重，范围 [0, 1]。
    weight: f32,
    /// 双前爪交替帮划的混合权重，范围 [0, 1]。
    paw_weight: f32,
    /// 前爪交替划动相位（弧度），随滚动方向反转。
    paw_phase: f32,
    /// 睡着时收到滚轮仅做一次极轻的耳尖颤动，不吵醒猫咪。
    sleep_ear: f32,
}

impl ScrollReact {
    /// @return 当前是否存在需要平滑刷新的滚轮跟随或帮划动画
    pub fn active(&self) -> bool {
        self.weight > 0.015 || self.paw_weight > 0.015
    }

    /// 记录一次鼠标滚轮刻度；睡眠或趴下时只轻微颤耳，不打断休息。
    /// @param x 水平滚轮刻度
    /// @param y 垂直滚轮刻度（正=向上滚，负=向下滚）
    /// @param sleeping 当前是否处于睡眠或趴下状态
    pub fn push(&mut self, x: i32, y: i32, sleeping: bool) {
        if sleeping {
            self.sleep_ear = 1.0;
            return;
        }
        let dx = x.clamp(-6, 6) as f32;
        let dy = y.clamp(-6, 6) as f32;
        let step = dy.abs().max(dx.abs());
        self.energy = (self.energy + step).min(12.0);
        if dy != 0. {
            let dir_y = dy.signum() * (0.72 + 0.28 * ((dy.abs() - 1.) / 2.).clamp(0., 1.));
            self.pitch = (self.pitch * 0.25 + dir_y * 0.85).clamp(-1., 1.);
        }
        if dx != 0. {
            let dir_x = dx.signum() * (0.72 + 0.28 * ((dx.abs() - 1.) / 2.).clamp(0., 1.));
            self.yaw = (self.yaw * 0.25 + dir_x * 0.85).clamp(-1., 1.);
        }
        self.weight = 1.0;
    }

    /// 推进滚轮反应衰减与前爪划动相位。
    /// @param dt 本帧间隔（秒）
    /// @param awake_allowed 当前状态是否允许叠加清醒滚轮动作
    /// @param paw_allowed 当前状态是否允许抬起前爪帮划（特殊光标互动中禁用避免动作打架）
    pub fn update(&mut self, dt: f32, awake_allowed: bool, paw_allowed: bool) {
        self.sleep_ear = (self.sleep_ear - dt / 0.35).max(0.);
        if !awake_allowed {
            let decay = (-dt / 0.08).exp();
            self.weight *= decay;
            self.paw_weight *= decay;
            self.energy *= decay;
            self.pitch *= decay;
            self.yaw *= decay;
            if self.weight < 0.005 {
                self.weight = 0.;
            }
            if self.paw_weight < 0.005 {
                self.paw_weight = 0.;
            }
            if self.energy < 0.02 {
                self.energy = 0.;
            }
            return;
        }
        self.energy *= (-dt / 0.35).exp();
        if self.energy < 0.02 {
            self.energy = 0.;
        }
        if self.energy <= 0.15 {
            self.weight *= (-dt / 0.22).exp();
        }
        if self.weight < 0.005 {
            self.weight = 0.;
        }
        self.pitch *= (-dt / 0.48).exp();
        self.yaw *= (-dt / 0.48).exp();
        let paw_target = if paw_allowed { self.weight } else { 0. };
        let tau = if paw_target > self.paw_weight {
            0.045
        } else {
            0.16
        };
        self.paw_weight += (paw_target - self.paw_weight) * (1. - (-dt / tau).exp());
        if self.paw_weight < 0.005 {
            self.paw_weight = 0.;
        }
        if self.paw_weight > 0.01 {
            let dir = if self.pitch < -0.05 || (self.pitch.abs() <= 0.05 && self.yaw < -0.05) {
                -1.
            } else {
                1.
            };
            self.paw_phase += dt * (10.5 + 1.6 * self.energy.min(8.0)) * dir;
        }
    }

    /// 将滚轮眼神点头、双前爪交替帮划或睡梦轻颤耳叠加到局部骨架。
    /// @param frame 本帧局部骨架副本
    /// @param clip 当前底层动作
    /// @param speed 当前移动速度，高速跑动时自动收起抬爪动作
    /// @param gaze_scale 眼神与点头跟随权重，避免抢走注视瓢虫/黄瓜的视线
    pub fn apply(&self, frame: &mut Frame, clip: Clip, speed: f32, gaze_scale: f32) {
        if matches!(clip, Sleep | LieDown) {
            if self.sleep_ear > 0.01 {
                let e = (PI * self.sleep_ear).sin() * 0.28;
                frame.ears[1] += e;
                frame.ears[3] -= e * 0.6;
            }
            return;
        }
        if self.weight <= 0.01 && self.paw_weight <= 0.01 {
            return;
        }
        // 1. 抬头/低头眼神跟随：驱动头部与眼球顺着滚动方向明显追看。
        let w = smooth(self.weight) * gaze_scale.clamp(0., 1.);
        if w > 0.01 {
            frame.angles.1 += (-0.48 * self.pitch) * w;
            frame.angles.0 += (0.38 * self.yaw) * w;
            frame.head.1 += (6.5 * self.pitch) * w;
            frame.chest.1 += (3.2 * self.pitch) * w;
            frame.face[4] = (frame.face[4] + 0.90 * self.pitch * w).clamp(-1., 1.);
            frame.face[3] = (frame.face[3] + 0.85 * self.yaw * w).clamp(-1., 1.);
            frame.ears[0] += (0.24 * self.pitch.abs()) * w;
            frame.ears[2] += (0.24 * self.pitch.abs()) * w;
            frame.pupil = frame.pupil.max(0.75 * w);
        }

        // 2. 双前爪交替帮划：无论轻滚还是快滚均高抬前爪扒拉（露出粉肉垫），停滚平滑收爪。
        let pw = smooth(self.paw_weight) * (1. - smooth((speed - 35.) / 80.));
        if pw > 0.01 {
            for i in 0..2 {
                let (s, c) = (self.paw_phase + if i == 0 { 0. } else { PI }).sin_cos();
                let lift = 0.5 + 0.5 * s;
                frame.paws[i].1 += (15.5 + 16.5 * lift) * pw;
                frame.paws[i].2 += (19.0 + 7.5 * c) * pw;
                frame.curl[i] = frame.curl[i].max((0.42 + 0.40 * lift) * pw);
            }
            frame.chest.2 += 5.5 * pw;
            frame.chest.1 += 2.5 * pw;
            frame.chest_roll += 0.14 * self.paw_phase.sin() * pw;
            frame.tail[3] += 0.55 * self.paw_phase.cos() * pw;
        }
    }
}

#[derive(Default)]
struct TurnMotion {
    /// 头部领转偏航（弧度，与实际转身同向），实现“先回头看，身子再跟上”。
    head_lead: f32,
    /// 原地小碎步混合权重，范围 [0, 1]。
    step_weight: f32,
    /// 原地小碎步交替踩踏相位（弧度）。
    step_phase: f32,
    /// 平滑后的当前转身角速度（弧度/秒），用于驱动轻微晃肩与甩尾平衡。
    turn_rate: f32,
}

impl TurnMotion {
    /// @return 当前是否存在需要满帧刷新的回头领转或原地小碎步动画
    pub fn active(&self) -> bool {
        self.step_weight > 0.015 || self.head_lead.abs() > 0.015
    }

    /// 根据本帧显示朝向变化量与目标角差推进“先回头 + 原地小碎步”。
    /// @param dt 本帧间隔（秒）
    /// @param delta_yaw 本帧显示朝向的实际变化量（弧度）
    /// @param lead_err 距离当前转身目标的剩余有符号角差（弧度）
    /// @param allow 当前状态是否允许叠加原地转身动作
    pub fn update(&mut self, dt: f32, delta_yaw: f32, lead_err: f32, allow: bool) {
        if !allow {
            let decay = (-dt / 0.07).exp();
            self.head_lead *= decay;
            self.step_weight *= decay;
            self.turn_rate *= decay;
            if self.head_lead.abs() < 0.005 {
                self.head_lead = 0.;
            }
            if self.step_weight < 0.005 {
                self.step_weight = 0.;
            }
            if self.turn_rate.abs() < 0.02 {
                self.turn_rate = 0.;
            }
            return;
        }
        let omega = (delta_yaw / dt.max(1e-4)).clamp(-8.0, 8.0);
        // 1. 头部领转：叠加目标角差与瞬时角速度，先露出半张脸和视线再带身体转正。
        let raw_lead = (lead_err * 0.55 + omega * 0.16).clamp(-0.62, 0.62);
        let lead_tau = if raw_lead.abs() > self.head_lead.abs() {
            0.045
        } else {
            0.14
        };
        self.head_lead += (raw_lead - self.head_lead) * (1. - (-dt / lead_tau).exp());
        if self.head_lead.abs() < 0.005 {
            self.head_lead = 0.;
        }
        // 2. 原地小碎步：转身角速度较快时交替轻踩四爪，消除“转盘滑转”质感。
        let ang_speed = omega.abs();
        let step_target = smooth((ang_speed - 0.45) / 1.8);
        let step_tau = if step_target > self.step_weight {
            0.05
        } else {
            0.14
        };
        self.step_weight += (step_target - self.step_weight) * (1. - (-dt / step_tau).exp());
        if self.step_weight < 0.005 {
            self.step_weight = 0.;
        }
        if self.step_weight > 0.01 {
            self.step_phase += dt * (14.0 + 3.5 * ang_speed.min(5.0));
        }
        self.turn_rate += (omega.clamp(-5., 5.) - self.turn_rate) * (1. - (-dt / 0.08).exp());
        if self.turn_rate.abs() < 0.02 && self.step_weight == 0. {
            self.turn_rate = 0.;
        }
    }

    /// 将先回头领转、原地小碎步、轻微晃肩与甩尾平衡叠加到局部骨架，不改动 root 纵坐标。
    /// @param frame 本帧局部骨架副本
    /// @param head_scale 头部领转权重，悬停特殊光标时适当收敛以免与 Interact 注视叠加过度
    /// @param front_paws_busy 前爪正在执行滚轮大幅帮划时跳过前爪踩步以免动作打架
    pub fn apply(&self, frame: &mut Frame, head_scale: f32, front_paws_busy: bool) {
        if self.head_lead.abs() > 0.01 && head_scale > 0.01 {
            let hl = self.head_lead * head_scale;
            frame.angles.0 += hl;
            frame.angles.2 += hl * 0.14;
            frame.face[3] = (frame.face[3] + hl * 1.45).clamp(-1., 1.);
            frame.ears[0] += hl * 0.22;
            frame.ears[2] -= hl * 0.22;
        }
        if self.step_weight > 0.01 {
            let sw = smooth(self.step_weight);
            let s = self.step_phase.sin().max(0.);
            let c = (-self.step_phase.sin()).max(0.);
            let turn_sign = self.turn_rate.signum();
            for (i, lift) in [(0, s), (3, s), (1, c), (2, c)] {
                if front_paws_busy && i < 2 {
                    continue;
                }
                frame.paws[i].1 += 5.2 * lift * sw;
                frame.paws[i].0 += turn_sign * 2.2 * (lift - 0.3) * sw;
                frame.curl[i] = frame.curl[i].max(0.32 * lift * sw);
            }
            frame.chest_roll += (0.09 * self.step_phase.sin() + 0.035 * self.turn_rate) * sw;
            frame.tail[3] +=
                (-0.42 * (self.turn_rate / 4.0).clamp(-1., 1.) + 0.22 * self.step_phase.cos()) * sw;
        }
    }
}

pub struct Cat {
    pub chase: Chase,
    /// 当前启用的动画和交互，修改后下一帧生效。
    pub behaviors: Behaviors,
    /// 猫的显示强度，保持为 1，不再做半透明发虚。
    pub opacity: f32,
    /// 局部姿态、捕猎、待机、抚摸和彩蛋动作各自拥有独立的时钟。
    details: Details,
    hunt: Hunt,
    rest: Rest,
    pet: Pet,
    easter: Easter,
    /// 当前悬停光标形态及对应的活态骨架互动器。
    cursor_shape: CursorShape,
    clearance_sync: bool,
    /// 猫相对指针的当前所在方向（单位向量）与点击前留白长度，退让时沿来路原侧退回不换边。
    side_dir: (f32, f32),
    side_len: f32,
    interact: Interact,
    /// 上一帧渲染的猫头屏幕中心（逻辑像素），供抚摸判定使用。
    last_head: (f32, f32),
    /// 被动避让退回时的交替小碎步相位。
    avoid_step: f32,
    /// 点击后原地停留，直至指针明显移动或再次开始走跑才重新拉开距离。
    post_click_hold: bool,
    /// 最近一次点击时的指针位置（本屏逻辑像素），用于判断何时结束原地停留。
    click_anchor: (f32, f32),
    /// 14 秒内连续转晕次数及上次转晕结束时刻，用于触发短暂生气。
    recent_spins: u8,
    last_spin_end: f64,
    /// 短暂生气的剩余秒数，零表示正常。
    grumpy: f32,
    /// 追逐松手后的毛线球时为真，期间不响应指针追赶、手势或避让淡化。
    fetching: bool,
    /// 追球期间毛线球心在屏幕内的逻辑坐标，用于让毛线球始终保持在猫身前不重合。
    ball_target: Option<(f32, f32)>,
    /// 点击小瓢虫时的双爪飞扑计时（秒）及起跳前相对目标的未缩放原点坐标。
    bug_pounce: Option<(f32, Option<(f32, f32)>)>,
    /// 悬停小瓢虫/小鱼干原地注视时的独立显示朝向，不改写 Chase 内部航向以免打乱留白方向。
    stare_yaw: Option<f32>,
    /// 向上走停稳处于背影时锁定的侧身斜刹显示朝向，完成后清零。
    brake_pivot: Option<f32>,
    /// 原地转身时的先回头领转与小碎步动作器。
    turn_motion: TurnMotion,
    /// 悬停特殊光标且处于正下方纯背影盲区时，锁定往左(-1)或往右(+1)挪到 3/4 侧身位的方向。
    back_sidestep: Option<f32>,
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
    scroll_react: ScrollReact,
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
        let base_clearance = Self::pointer_clearance(-FRAC_PI_4);
        let base_len = base_clearance.0.hypot(base_clearance.1).max(1.);
        Self {
            chase: Chase::new(x, y, scale),
            behaviors: Behaviors::default(),
            opacity: 1.,
            details: Details::default(),
            hunt: Hunt::default(),
            rest: Rest::default(),
            pet: Pet::default(),
            easter: Easter::default(),
            cursor_shape: CursorShape::Default,
            clearance_sync: false,
            side_dir: (base_clearance.0 / base_len, base_clearance.1 / base_len),
            side_len: 0.,
            interact: Interact::default(),
            last_head: (x, y - 35. * scale),
            avoid_step: 0.,
            post_click_hold: false,
            click_anchor: (x, y),
            recent_spins: 0,
            last_spin_end: f64::NEG_INFINITY,
            grumpy: 0.,
            fetching: false,
            ball_target: None,
            bug_pounce: None,
            stare_yaw: None,
            brake_pivot: None,
            turn_motion: TurnMotion::default(),
            back_sidestep: None,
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
            scroll_react: ScrollReact::default(),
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
        let scale = scale * (1. - self.hunt.approach());
        (
            self.chase.x + self.clearance.0 * scale,
            self.chase.y + self.clearance.1 * scale,
        )
    }

    /// 记录猫当前相对指针的所在方向，保证静止退让时沿来路后退而不主动换边。
    fn update_side_dir(&mut self) {
        let len = self.clearance.0.hypot(self.clearance.1);
        if len > 4.0 {
            self.side_dir = (self.clearance.0 / len, self.clearance.1 / len);
        } else {
            let (dx, dy) = (self.chase.x - self.target.0, self.chase.y - self.target.1);
            let dist = dx.hypot(dy);
            if dist > 4.0 {
                self.side_dir = (dx / dist, dy / dist);
            }
        }
    }

    /// 计算特殊光标形态下猫原点相对指针的最小防重合距离（缩放前单位）。
    /// 综合头耳在下方视角时的向上伸出、伏击前探以及固定像素光标在当前缩放下的占比。
    fn min_shape_distance(ny: f32, shape: CursorShape, scale: f32) -> f32 {
        let icon_pad = 16.0 / scale.max(0.35);
        let below_head = 58.0 * ny.max(0.).powf(1.5);
        let shape_body = match shape {
            CursorShape::Pointer => 56.0,
            CursorShape::Text => 46.0,
            CursorShape::NotAllowed => 58.0,
            CursorShape::Wait => 44.0,
            CursorShape::ResizeEW
            | CursorShape::ResizeNS
            | CursorShape::ResizeNWSE
            | CursorShape::ResizeNESW
            | CursorShape::Move => 40.0,
            CursorShape::Default | CursorShape::Crosshair => 0.0,
        };
        shape_body + below_head + icon_pad
    }

    /// 计算追球期间猫原点相对毛线球心的最小防重合距离（缩放前单位），让毛线球始终保持在猫身前。
    fn min_ball_distance(ny: f32) -> f32 {
        62.0 + 48.0 * ny.max(0.).powf(1.5)
    }

    /// 更新当前悬停的光标形态；已在安全距离外则原地不动，绝不刻意换边。
    /// @param shape 合成器推送的光标形态
    pub fn set_cursor_shape(&mut self, shape: CursorShape) {
        if self.cursor_shape != shape {
            self.cursor_shape = shape;
            if !matches!(
                shape,
                CursorShape::Text | CursorShape::Pointer | CursorShape::NotAllowed
            ) {
                self.back_sidestep = None;
            }
            if Interact::extra_clearance(shape) > 0. {
                self.clearance_sync = true;
            }
        }
    }

    /// @return 猫是否正在蹲下蓄力、尚未起跳盯住光标
    pub fn stalking(&self) -> bool {
        self.hunt.active() && self.hunt.locked().is_none()
    }

    /// @return 猫飞扑是否刚刚落地
    pub fn hunt_landed(&self) -> bool {
        self.hunt.landed()
    }

    /// @return 猫是否处于撒娇呼噜或被抚摸状态
    pub fn affectionate(&self) -> bool {
        self.clip == Purr || self.pet.active()
    }

    /// 维护猫与指针或毛线球之间的留白、防重合退让、背影侧移、静止冻结以及拍击扑入曲线。
    /// @param grab 抓球拖拽期间需贴近目标
    /// @param strike 当前拍击进度及是否有后续连击，用于 S 曲线扑入
    /// @param scale 当前猫的缩放比例，用于换算固定像素光标与身体的最小间距
    /// @param width 当前屏幕逻辑宽度，用于在贴边时选择向内侧绕开背影盲区
    /// @param dt 本帧间隔，单位秒
    fn avoid(&mut self, grab: bool, strike: Option<(f32, bool)>, scale: f32, width: f32, dt: f32) {
        // 1. 计算猫原点相对真实指针（或追球时的毛线球）的距离，重合或纯背影时沿安全弧线让开。
        let moving = matches!(self.clip, Walk | Run) || self.chase.dashing();
        let pounce_contact = self.bug_pounce.is_some_and(|(pt, _)| pt < 0.38);
        let pounce_retreat = self.bug_pounce.is_some_and(|(pt, _)| pt >= 0.38);
        let strike_approach = strike.is_some() && (self.fetching || moving);
        let contact = grab || strike_approach || pounce_contact;
        self.opacity = 1.;
        let s = scale.max(0.35);
        let ref_pt = if self.fetching {
            self.ball_target.unwrap_or(self.target)
        } else {
            self.target
        };
        let chase_dx = (self.chase.x - ref_pt.0) / s;
        let chase_dy = (self.chase.y - ref_pt.1) / s;
        let cur_x = chase_dx + self.clearance.0;
        let cur_y = chase_dy + self.clearance.1;
        let actual_dist = cur_x.hypot(cur_y);
        let actual_dir = if actual_dist > 4.0 {
            (cur_x / actual_dist, cur_y / actual_dist)
        } else if self.fetching {
            let (sin, cos) = self.chase.yaw.sin_cos();
            (-sin, -cos)
        } else {
            self.side_dir
        };
        let pounce_home = if let Some((_, home_slot)) = &mut self.bug_pounce {
            Some(*home_slot.get_or_insert((cur_x, cur_y)))
        } else {
            None
        };
        let push_dir = if let Some(home) = pounce_home {
            let len = home.0.hypot(home.1).max(1.);
            (home.0 / len, home.1 / len)
        } else if !self.fetching && self.clearance_sync && self.side_len > 0. {
            self.side_dir
        } else {
            actual_dir
        };
        let face_shape = matches!(
            self.cursor_shape,
            CursorShape::Text | CursorShape::Pointer | CursorShape::NotAllowed
        );
        if !face_shape
            || contact
            || self.fetching
            || self.post_click_hold
            || moving
            || matches!(self.clip, Spin | Purr | Roll)
        {
            self.back_sidestep = None;
        } else if self.back_sidestep.is_none()
            && !moving
            && self.chase.speed() < 45.
            && actual_dir.1 > 0.22
        {
            let mut sign = if cur_x < -2.0 {
                -1.0_f32
            } else if cur_x > 2.0 {
                1.0
            } else if self.side_dir.0 < 0. {
                -1.0
            } else {
                1.0
            };
            if sign < 0. && self.target.0 < 100. * s {
                sign = 1.0;
            } else if sign > 0. && width - self.target.0 < 100. * s {
                sign = -1.0;
            }
            self.back_sidestep = Some(sign);
        }
        let sidestepping = self.back_sidestep.is_some();
        let min_dist = if !contact && self.fetching {
            Self::min_ball_distance(push_dir.1)
        } else if !contact && Interact::extra_clearance(self.cursor_shape) > 0. {
            Self::min_shape_distance(push_dir.1, self.cursor_shape, s)
        } else {
            0.
        };
        let overlap = min_dist > 0. && !self.post_click_hold && actual_dist + 1.5 < min_dist;
        if self.bug_pounce.is_none()
            && (matches!(self.clip, Spin | Purr | Roll)
                || (!(overlap || sidestepping)
                    && (matches!(self.clip, LieDown | Sleep)
                        || self.pet.active()
                        || self.easter.active()
                        || (self.chase.turning() && !contact)
                        || (!contact && !self.clearance_sync && !moving))))
        {
            self.avoid_step = 0.;
            return;
        }

        // 2. 抓球和默认光标点击后停留期间贴近目标；追球期间保持毛线球在猫身前不重合。
        if !self.fetching && !contact && !self.clearance_sync && !sidestepping && actual_dist > 8.0
        {
            self.side_dir = actual_dir;
        }
        let (mut dx, mut dy) = if grab || (self.post_click_hold && strike.is_none()) {
            (0., 0.)
        } else if pounce_contact {
            // 按起跳方向透视折算双前爪落点距离，让前爪精准按在小瓢虫上。
            let reach = (30.0 * push_dir.0).hypot(30.0 * SIN * push_dir.1);
            (push_dir.0 * reach - chase_dx, push_dir.1 * reach - chase_dy)
        } else if pounce_retreat {
            let home = pounce_home.unwrap_or((cur_x, cur_y));
            (home.0 - chase_dx, home.1 - chase_dy)
        } else if let Some(sign) = self.back_sidestep {
            // 沿外圈圆弧就近挪到 3/4 侧身位，避免直穿光标图标或跨中线横跳。
            let cur_a = actual_dir.1.atan2(actual_dir.0);
            let target_a = (-0.08_f32).atan2(sign * 0.996);
            let da = (target_a - cur_a).sin().atan2((target_a - cur_a).cos());
            let next_a = cur_a + da.clamp(-0.65, 0.65);
            let (adx, ady) = (next_a.cos(), next_a.sin());
            let arc_dist = Self::min_shape_distance(ady, self.cursor_shape, s);
            (adx * arc_dist - chase_dx, ady * arc_dist - chase_dy)
        } else if !self.fetching && self.clearance_sync {
            if self.side_len > 0. {
                let cur_len = self.clearance.0.hypot(self.clearance.1);
                let dist = cur_len.max(self.side_len);
                (self.side_dir.0 * dist, self.side_dir.1 * dist)
            } else {
                (self.clearance.0, self.clearance.1)
            }
        } else if !moving && !self.fetching {
            // 静止状态下只保持当前位置（仅由下方 min_dist 推开重合），绝不拉回 pointer_clearance 导致上下漂移。
            (self.clearance.0, self.clearance.1)
        } else {
            if !contact && !self.post_click_hold {
                self.side_len = 0.;
            }
            let (base_x, base_y) = Self::pointer_clearance(self.chase.yaw);
            let extra = if self.fetching {
                0.
            } else {
                Interact::extra_clearance(self.cursor_shape)
            };
            if extra > 0. {
                let factor = 1. + extra / base_x.hypot(base_y).max(1.);
                (base_x * factor, base_y * factor)
            } else {
                (base_x, base_y)
            }
        };
        if !contact && !sidestepping && min_dist > 0. && !self.post_click_hold {
            let (res_x, res_y) = (chase_dx + dx, chase_dy + dy);
            if res_x.hypot(res_y) < min_dist {
                dx = push_dir.0 * min_dist - chase_dx;
                dy = push_dir.1 * min_dist - chase_dy;
            }
        }
        // 3. 追球回拍或奔跑中挥爪时贴近目标（追球仅前探 45%）；静止点击一律原地挥爪不前扑。
        let tau = if let Some((phase, _queued)) = strike.filter(|_| self.fetching || moving) {
            let approach = smooth(phase / 0.28) * if self.fetching { 0.45 } else { 1.0 };
            dx *= 1. - approach;
            dy *= 1. - approach;
            0.014
        } else if pounce_contact {
            0.032
        } else if pounce_retreat {
            0.06
        } else if grab {
            0.03
        } else if sidestepping {
            0.09
        } else if overlap {
            if self.fetching { 0.06 } else { 0.08 }
        } else {
            let walk_rate = smooth((self.chase.speed() - 18.) / 120.);
            0.16 + 0.34 * (1. - walk_rate)
        };
        let blend = 1. - (-dt / tau).exp();
        let step_x = (dx - self.clearance.0) * blend;
        let step_y = (dy - self.clearance.1) * blend;
        self.clearance.0 += step_x;
        self.clearance.1 += step_y;
        if let Some(sign) = self.back_sidestep {
            let end_dir = (sign * 0.996, -0.08_f32);
            let end_a = end_dir.1.atan2(end_dir.0);
            let new_x = chase_dx + self.clearance.0;
            let new_y = chase_dy + self.clearance.1;
            let new_a = new_y.atan2(new_x);
            let rem_a = (end_a - new_a).sin().atan2((end_a - new_a).cos()).abs();
            if rem_a < 0.06 && (dx - self.clearance.0).hypot(dy - self.clearance.1) < 2.5 {
                self.back_sidestep = None;
                self.side_dir = end_dir;
                self.clearance_sync = false;
                self.side_len = 0.;
            }
        } else if self.clearance_sync && (dx - self.clearance.0).hypot(dy - self.clearance.1) < 0.8
        {
            self.clearance_sync = false;
            self.side_len = 0.;
        }
        let clearance_speed = step_x.hypot(step_y) / dt.max(0.004);
        if !contact && !moving && clearance_speed > 26. {
            self.avoid_step += dt * 9.0;
        } else {
            self.avoid_step = 0.;
        }
    }

    /// 为被动避让退回叠加轻盈的交替小碎步，避免静止平滑动。
    /// @param frame 本帧局部骨架副本
    fn apply_avoid_step(&self, frame: &mut Frame) {
        if self.avoid_step > 0. && matches!(self.clip, Idle | Sit) {
            let s = self.avoid_step.sin().max(0.);
            let c = (-self.avoid_step.sin()).max(0.);
            for (i, lift) in [(0, s), (3, s), (1, c), (2, c)] {
                frame.paws[i].1 += 3.8 * lift;
                frame.curl[i] = frame.curl[i].max(0.24 * lift);
            }
        }
    }

    /// 为点击小瓢虫叠加双爪飞扑、落地按住与轻跳回退动作。
    /// @param frame 本帧局部骨架副本
    fn apply_bug_pounce(&self, frame: &mut Frame) {
        let Some((pt, _)) = self.bug_pounce else {
            return;
        };
        // 1. 起跳扑空阶段（0.00..0.22s）：伸展身体与前爪扑向小瓢虫。
        if pt < 0.22 {
            let air = (PI * (pt / 0.22).clamp(0., 1.)).sin();
            frame.root.1 += 24. * air;
            frame.shadow[0] *= 1. - 0.34 * air;
            frame.shadow[1] *= 1. - 0.26 * air;
            frame.pelvis = frame.pelvis.mix(Point(0., 28., -16.), air);
            frame.chest = frame.chest.mix(Point(0., 18., 16.), air);
            frame.head = frame.head.mix(Point(0., 34., 34.), air);
            frame.paws[0] = frame.paws[0].mix(Point(8.0, 15. * air, 38.), air);
            frame.paws[1] = frame.paws[1].mix(Point(-8.0, 15. * air, 38.), air);
            frame.paws[2].2 -= 14. * air;
            frame.paws[2].1 += 8. * air;
            frame.paws[3].2 -= 14. * air;
            frame.paws[3].1 += 8. * air;
            frame.ears[0] += 0.38 * air;
            frame.ears[2] += 0.38 * air;
            frame.face[0] = (frame.face[0] + (1.2 - frame.face[0]) * air).min(1.22);
            frame.pupil = frame.pupil.max(air);
        }
        // 2. 落地按住阶段（0.18..0.43s）：双前爪并拢按在瓢虫位置、低头紧盯。
        let pin = smooth((pt - 0.18) / 0.06) * (1. - smooth((pt - 0.34) / 0.09));
        if pin > 0.005 {
            frame.pelvis = frame.pelvis.mix(Point(0., 21., -13.), pin);
            frame.chest = frame.chest.mix(Point(0., 12.5, 13.), pin);
            frame.head = frame.head.mix(Point(0., 26., 29.), pin);
            frame.angles = frame.angles.mix(Point(0., 0.22, 0.), pin);
            frame.paws[0] = frame.paws[0].mix(Point(5.5, 0., 31.), pin);
            frame.paws[1] = frame.paws[1].mix(Point(-5.5, 0., 31.), pin);
            frame.curl[0] = frame.curl[0].max(0.35 * pin);
            frame.curl[1] = frame.curl[1].max(0.35 * pin);
            frame.face[4] = -0.45 * pin;
            frame.pupil = frame.pupil.max(0.95 * pin);
        }
        // 3. 回退轻跳阶段（0.38..0.56s）：轻盈弹回原侧观赏距离。
        if pt >= 0.38 {
            let hop = (PI * ((pt - 0.38) / 0.18).clamp(0., 1.)).sin();
            frame.root.1 += 6. * hop;
        }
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
            self.stare_yaw = None;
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

    /// 追逐松手后的毛线球，保持清醒并跳过手势识别。
    /// @param x 毛线球屏幕逻辑横坐标
    /// @param y 毛线球屏幕逻辑纵坐标
    /// @param now 单调时钟秒数
    pub fn chase_ball(&mut self, x: f32, y: f32, now: f64) {
        self.fetching = true;
        self.back_sidestep = None;
        self.easter.cancel();
        self.ball_target = Some((x, y));
        self.idle = 0.;
        self.gesture.reset();
        self.chase.moved(x, y, now);
        if !matches!(self.clip, Idle | Walk | Run | Spin) {
            self.switch(Idle, 0.13);
        }
    }

    /// 结束追球并恢复追踪最近一次记录的真实指针位置。
    /// @param now 单调时钟秒数
    pub fn end_fetch(&mut self, now: f64) {
        if std::mem::take(&mut self.fetching) {
            self.ball_target = None;
            self.post_click_hold = false;
            self.chase.moved(self.target.0, self.target.1, now);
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
        if self.fetching {
            return;
        }
        let distance = (x - self.anchor.0).hypot(y - self.anchor.1);
        let threshold = match self.clip {
            Sleep | LieDown => 5.,
            Sit | Idle => 4.5,
            _ => 2.5,
        };
        if pressed
            || matches!(self.clip, Walk | Run)
            || self.chase.dashing()
            || distance > threshold
        {
            self.chase.moved(x, y, now);
        }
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
        if self.post_click_hold && (x - self.click_anchor.0).hypot(y - self.click_anchor.1) > 14. {
            self.post_click_hold = false;
        }
        if self.grumpy > 0.
            && (distance > 150. || (x - self.chase.x).hypot(y - self.chase.y) > 150.)
        {
            self.grumpy = 0.;
        }
        if !pressed && distance <= threshold {
            return;
        }
        self.easter.cancel();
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
        self.easter.cancel();
        self.idle = 0.;
        if matches!(self.clip, Sleep | LieDown | Wake | Loading) {
            self.switch(Idle, 0.16);
        }
        self.layers.meow();
    }

    /// 点击互动：左键小瓢虫保留双爪飞扑，其余特殊光标播放原地专属反馈，默认黑点原地挥爪不再前扑。
    pub fn press(&mut self, paw: Clip) {
        if self.clip == Spin {
            return;
        }
        self.easter.cancel();
        self.back_sidestep = None;
        if paw == Left && self.cursor_shape == CursorShape::Pointer && !self.fetching {
            if self.bug_pounce.is_none() && !self.layers.busy() {
                self.side_len = self.clearance.0.hypot(self.clearance.1);
            }
            self.idle = 0.;
            self.grumpy = 0.;
            self.post_click_hold = false;
            self.gesture.reset();
            self.chase.cancel_turn();
            if !matches!(self.clip, Idle | Walk | Run) {
                self.switch(Idle, 0.12);
            }
            self.bug_pounce = Some((0., None));
            return;
        }
        if !self.fetching
            && !matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
        {
            self.idle = 0.;
            self.grumpy = 0.;
            self.gesture.reset();
            self.chase.cancel_turn();
            if matches!(self.clip, Sleep | LieDown) {
                self.switch(Idle, 0.13);
            }
            self.interact.trigger_click(self.cursor_shape);
            return;
        }
        self.update_side_dir();
        if !self.layers.busy() {
            self.side_len = self.clearance.0.hypot(self.clearance.1);
        }
        self.idle = 0.;
        self.grumpy = 0.;
        self.gesture.reset();
        self.chase.cancel_turn();
        if !matches!(self.clip, Idle | Walk | Run) {
            self.switch(Idle, 0.13);
        }
        self.layers.press(paw);
    }

    /// 拖拽开始时释放拍击队列，将球的大小转换为前爪抬起高度。
    pub fn grab(&mut self, height: f64, dy: f64) {
        self.easter.cancel();
        self.bug_pounce = None;
        self.back_sidestep = None;
        self.idle = 0.;
        self.grumpy = 0.;
        self.gesture.reset();
        self.chase.cancel_turn();
        if !matches!(self.clip, Idle | Walk | Run) {
            self.switch(Idle, 0.16);
        }
        self.layers.grab(height, dy);
    }

    /// 滚轮互动：统一触发抬头/低头眼神跟随与双前爪交替帮划；睡眠/趴下时仅轻颤耳尖不吵醒。
    pub fn scroll(&mut self, x: i32, y: i32) {
        if self.clip == Spin || self.layers.busy() || (x, y) == (0, 0) {
            return;
        }
        if matches!(self.clip, Sleep | LieDown) {
            self.scroll_react.push(x, y, true);
            return;
        }
        self.easter.cancel();
        self.idle = 0.;
        self.grumpy = 0.;
        self.scroll_react.push(x, y, false);
    }

    /// 低占用选项只限制活动帧率，睡眠总是优先降帧。
    pub fn fps(&self, hz: u32, limited: bool) -> u32 {
        let limit = match self.clip {
            Sleep => 12,
            Sit | Idle
                if self.idle > 0.45
                    && self.transition.is_none()
                    && self.intro.is_none()
                    && !self.pet.active()
                    && !self.easter.active()
                    && !self.interact.animating()
                    && !self.scroll_react.active()
                    && !self.turn_motion.active()
                    && self.bug_pounce.is_none()
                    && self.grumpy <= 0.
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
            if self.behaviors.easter && now - self.last_spin_end <= 14. {
                self.recent_spins = self.recent_spins.saturating_add(1);
                if self.recent_spins >= 2 {
                    self.grumpy = 3.2;
                    self.recent_spins = 0;
                }
            } else {
                self.recent_spins = 1;
            }
            self.last_spin_end = now;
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
        self.grumpy = if self.behaviors.easter {
            (self.grumpy - dt).max(0.)
        } else {
            0.
        };
        if held || self.fetching || self.clip == Spin {
            self.bug_pounce = None;
        } else if let Some((t, _)) = &mut self.bug_pounce {
            *t += dt;
            if *t >= BUG_POUNCE_DUR {
                self.bug_pounce = None;
                self.clearance_sync = true;
            }
        }
        let swat = self.pet.update(
            self.target,
            self.last_head,
            scale,
            dt,
            self.behaviors.pet
                && !held
                && !self.fetching
                && !self.layers.busy()
                && !self.layers.meowing()
                && !self.hunt.active()
                && !self.easter.active()
                && self.bug_pounce.is_none()
                && matches!(
                    self.cursor_shape,
                    CursorShape::Default | CursorShape::Crosshair
                )
                && self.grumpy <= 0.
                && matches!(self.clip, Idle | Sit | Walk),
        );
        if swat {
            self.press(Left);
        }
        self.chase
            .set_drag_offset(if held { self.layers.offset() } else { 0. }, dt);
        let moved = std::mem::take(&mut self.moved_this_frame);
        self.idle = if moved
            || held
            || self.fetching
            || self.hunt.active()
            || self.pet.active()
            || self.easter.active()
            || self.bug_pounce.is_some()
            || self.scroll_react.active()
            || self.grumpy > 0.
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
        let free = !held
            && !self.fetching
            && !self.layers.busy()
            && !self.layers.meowing()
            && !self.pet.active()
            && !self.easter.active()
            && self.grumpy <= 0.;
        let prev_chase = (self.chase.x, self.chase.y);
        let was_turning = self.chase.turning();
        let speed = if matches!(self.clip, Spin | Sleep | LieDown | Sit)
            || self.clip == Wake && !self.fast_wake
            || self.hunt.locked().is_some() && free
            || self.pet.active()
            || self.easter.active()
            || self.bug_pounce.is_some()
            || (self.grumpy > 0.
                && (self.target.0 - self.chase.x).hypot(self.target.1 - self.chase.y) < 150.)
        {
            self.chase.freeze(dt, now, scale);
            0.
        } else {
            let speed = self.chase.advance(
                dt,
                now,
                width,
                height,
                scale,
                self.idle > 0.5
                    && self.clip == Idle
                    && !matches!(
                        self.cursor_shape,
                        CursorShape::Pointer
                            | CursorShape::Text
                            | CursorShape::NotAllowed
                            | CursorShape::Wait
                    ),
            );
            if (was_turning || self.chase.turning())
                && !self.fetching
                && !held
                && !self.layers.busy()
            {
                // 抵消休息转身或喵叫转身时身体绕指针公转的位移，避免猫原地转身时自己上下漂移。
                self.clearance.0 -= (self.chase.x - prev_chase.0) / scale;
                self.clearance.1 -= (self.chase.y - prev_chase.1) / scale;
            }
            speed
        };
        // 悬停小瓢虫、小鱼干、小黄瓜或毛线团时仅转动显示朝向盯住目标，不改写 Chase 内部航向。
        // 休息转身期间 Chase 返回的是绕指针公转的虚拟线速度，显示层判定需排除该公转速度。
        let move_speed = if self.chase.turning() { 0. } else { speed };
        let prev_display_yaw = self.yaw;
        let mut turn_lead_err = 0.0_f32;
        let mut gaze = (0., 0.);
        if free
            && matches!(
                self.cursor_shape,
                CursorShape::Pointer
                    | CursorShape::Text
                    | CursorShape::NotAllowed
                    | CursorShape::Wait
            )
            && matches!(self.clip, Idle | Sit)
            && move_speed < 45.
        {
            self.brake_pivot = None;
            let (cat_x, cat_y) = self.position(scale);
            let (gx, gy) = (self.target.0 - cat_x, (self.target.1 - cat_y) / SIN);
            if gx.hypot(gy) > 16.0 {
                let mut aim = gx.atan2(gy);
                if self.cursor_shape == CursorShape::Text && self.scroll_react.active() {
                    // 在输入框悬停小鱼干时滚轮，把朝向收拢到前侧 ±60°，让眼神和帮划前爪不被背影遮挡；停滚后恢复盯住小鱼干。
                    aim = aim.clamp(-1.05, 1.05);
                }
                let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
                let diff = (aim - cur).sin().atan2((aim - cur).cos());
                if self.bug_pounce.is_none_or(|(pt, _)| pt < 0.08) {
                    let tau = if self.bug_pounce.is_some() {
                        0.04
                    } else {
                        0.085
                    };
                    let step = diff * (1. - (-dt / tau).exp());
                    cur = (cur + step).sin().atan2((cur + step).cos());
                }
                self.stare_yaw = Some(cur);
                let rem = (aim - cur).sin().atan2((aim - cur).cos());
                turn_lead_err = rem;
                let dy_screen = self.target.1 - cat_y;
                let pitch = (-dy_screen / (100. * scale.max(0.35))).clamp(-0.8, 0.8);
                gaze = (rem, pitch);
            }
        } else if free
            && self.scroll_react.active()
            && matches!(self.clip, Idle | Sit)
            && move_speed < 45.
        {
            self.brake_pivot = None;
            // 滚轮互动时若正背对屏幕，原地平滑转到前侧 3/4 视角，不改写 Chase 内部航向也不触发位移漂移。
            let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
            if cur.cos() < 0.55 {
                let side = if PI - cur.abs() > 0.12 {
                    cur.signum()
                } else if self.position(scale).0 < width * 0.25 {
                    1.0
                } else {
                    -1.0
                };
                let aim = side * 0.72_f32;
                let diff = (aim - cur).sin().atan2((aim - cur).cos());
                let step = diff * (1. - (-dt / 0.095).exp());
                cur = (cur + step).sin().atan2((cur + step).cos());
                self.stare_yaw = Some(cur);
                turn_lead_err = (aim - cur).sin().atan2((aim - cur).cos());
            }
        } else if free
            && matches!(self.clip, Idle | Sit)
            && move_speed < 45.
            && !self.hunt.active()
            && self.bug_pounce.is_none()
            && (self.brake_pivot.is_some()
                || self.stare_yaw.unwrap_or(self.chase.yaw).cos() < -0.15)
        {
            // 向上走停稳仍处于纯背影时，顺势在显示层斜刹到 3/4 侧身位，露出半张脸和耳朵。
            let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
            let cat_x = self.position(scale).0;
            let aim = *self.brake_pivot.get_or_insert_with(|| {
                let side = if PI - cur.abs() > 0.12 {
                    cur.signum()
                } else if cat_x < width * 0.25 {
                    1.0
                } else {
                    -1.0
                };
                side * 1.10
            });
            let diff = (aim - cur).sin().atan2((aim - cur).cos());
            let step = diff * (1. - (-dt / 0.13).exp());
            cur = (cur + step).sin().atan2((cur + step).cos());
            self.stare_yaw = Some(cur);
            turn_lead_err = (aim - cur).sin().atan2((aim - cur).cos());
            if turn_lead_err.abs() < 0.04 {
                self.brake_pivot = None;
            }
        } else {
            self.brake_pivot = None;
            if let Some(mut cur) = self.stare_yaw {
                let should_restore = matches!(self.clip, Walk | Run)
                    || self.chase.dashing()
                    || move_speed > 20.
                    || self.chase.yaw.cos() >= cur.cos() - 0.05;
                if should_restore {
                    let diff = (self.chase.yaw - cur)
                        .sin()
                        .atan2((self.chase.yaw - cur).cos());
                    if diff.abs() < 0.02 {
                        self.stare_yaw = None;
                    } else {
                        let step = diff * (1. - (-dt / 0.14).exp());
                        cur = (cur + step).sin().atan2((cur + step).cos());
                        self.stare_yaw = Some(cur);
                    }
                }
            }
        }
        let next_display_yaw = if self.clip == Spin {
            self.yaw
        } else {
            self.stare_yaw.unwrap_or(self.chase.yaw)
        };
        let delta_yaw = (next_display_yaw - prev_display_yaw)
            .sin()
            .atan2((next_display_yaw - prev_display_yaw).cos());
        let allow_turn_motion = free
            && matches!(self.clip, Idle | Sit)
            && move_speed < 45.
            && !self.hunt.active()
            && self.bug_pounce.is_none();
        self.turn_motion
            .update(dt, delta_yaw, turn_lead_err, allow_turn_motion);
        // 3. 给飞扑留出着陆空间，离地后允许指针移走。悬停特殊光标时不触发突兀飞扑。
        let (x, y) = self.target;
        let room = x.min(width - x).min(y).min(height - y) > 70. * scale;
        self.hunt.update(
            &self.chase,
            self.target,
            scale,
            dt,
            self.behaviors.hunt
                && free
                && self.cursor_shape == CursorShape::Default
                && matches!(self.clip, Idle | Walk | Run)
                && focus.is_none()
                && (room || self.hunt.active()),
        );
        self.interact.update(
            self.cursor_shape,
            &self.chase,
            dt,
            free && !self.hunt.active() && matches!(self.clip, Idle | Sit | Walk | Run),
        );
        let busy_interact = self.interact.suppresses_idle()
            || !matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            );
        let scroll_paws_ok = matches!(
            self.cursor_shape,
            CursorShape::Default | CursorShape::Crosshair | CursorShape::Text
        );
        self.scroll_react.update(
            dt,
            free && self.bug_pounce.is_none()
                && !self.hunt.active()
                && matches!(self.clip, Idle | Sit | Walk | Run),
            scroll_paws_ok,
        );
        let grooming = self.rest.update(
            self.behaviors.rest && free && !busy_interact && self.clip == Sit,
            dt,
        );
        let easter_busy = self.easter.update(
            self.clip,
            self.idle,
            dt,
            self.behaviors.easter
                && !held
                && !self.fetching
                && !self.layers.busy()
                && !self.layers.meowing()
                && !self.pet.active()
                && !self.hunt.active()
                && !busy_interact
                && !grooming
                && !moved
                && self.grumpy <= 0.,
        );
        // 4. 走跑由实际位移驱动，独立动作使用各自的收尾和衔接时长。
        match self.clip {
            Spin => self.spin(dt, now),
            Idle | Walk | Run => self.gait(elapsed, speed, held),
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
                    Sit if self.idle > 2.2 && !grooming && !easter_busy && !busy_interact => {
                        self.switch(LieDown, 0.12)
                    }
                    LieDown if done => self.switch(Sleep, 0.05),
                    Wake if self.fast_wake && self.phase >= RISE_AT => self.switch(Idle, 0.18),
                    Wake if done => self.switch(Idle, 0.05),
                    _ => {}
                }
            }
        }
        // 5. 在局部姿态上叠加动作，再根据腰、背、头、尾原有速度进行过渡。
        self.phase = self.phase.rem_euclid(1.);
        // 进屏的等待动画只覆盖显示，避免坐姿的后脚锁定干扰第一次起跑。
        let mut frame = if self.clip == Loading {
            Idle.frame(self.idle as f32 / Idle.duration())
        } else {
            self.clip.frame(self.phase)
        };
        self.rest.apply(&mut frame);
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
        // 6. 先让头和尾巴响应惯性，再把爪子固定到地面、指针或球上。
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
        // 7. 飞扑、扑入、抚摸、彩蛋、生气和微动作只应用于绘制副本，不写回足底或步态。
        let strike = self.layers.strike_progress();
        if matches!(self.clip, Walk | Run) && self.chase.speed() > 30. && strike.is_none() {
            self.post_click_hold = false;
        }
        // 在输入框/链接等特殊光标上点击后，拍完立即退回观赏间距，避免压住小鱼干或铃铛。
        if self.post_click_hold && strike.is_none() && self.cursor_shape != CursorShape::Default {
            self.post_click_hold = false;
            self.clearance_sync = true;
        }
        self.avoid(
            held || (self.layers.busy() && strike.is_none()),
            strike,
            scale,
            width,
            dt,
        );
        if self.clip == Loading {
            return Loading.frame(self.phase).solve().project(-0.47);
        }
        if self.clip != Spin {
            self.yaw = self.stare_yaw.unwrap_or(self.chase.yaw);
        }
        frame.yaw += self.yaw;
        if let Some((pose, fade)) = &mut self.intro
            && fade.apply(&mut frame, *pose, *pose, dt, dt)
        {
            self.intro = None;
        }
        self.apply_avoid_step(&mut frame);
        self.apply_bug_pounce(&mut frame);
        self.pet.apply(&mut frame);
        self.hunt.apply(&mut frame);
        if self.hunt.landed() && (self.clearance.0 != 0. || self.clearance.1 != 0.) {
            self.clearance = (0., 0.);
            self.post_click_hold = true;
            self.click_anchor = self.target;
        }
        let mut prop = self.easter.apply(&mut frame, self.yaw);
        if self.grumpy > 0. {
            let p = 1. - self.grumpy / 3.2;
            let w = smooth(p / 0.12) * (1. - smooth((p - 0.82) / 0.18));
            frame.angles.0 += 0.45 * w;
            frame.angles.2 -= 0.12 * w;
            frame.ears[0] -= 0.45 * w;
            frame.ears[1] -= 0.40 * w;
            frame.ears[2] -= 0.45 * w;
            frame.ears[3] -= 0.40 * w;
            frame.face[0] *= 1. - 0.42 * w;
            frame.tail[3] += 0.72 * (p * 18.).sin() * w;
            prop = Some(Prop::Anger { progress: p });
        }
        let interact_blend = if let Some((pt, _)) = self.bug_pounce {
            (1. - smooth(pt / 0.07)).max(smooth((pt - 0.42) / 0.14))
        } else {
            1.0
        };
        let interact_prop = self
            .interact
            .apply(&mut frame, &self.chase, gaze, interact_blend);
        if prop.is_none() {
            prop = interact_prop;
        }
        self.details.apply(
            &mut frame,
            &self.chase,
            self.clip,
            dt,
            self.behaviors.details
                && !held
                && !self.layers.busy()
                && !self.layers.meowing()
                && !grooming
                && !self.hunt.active()
                && !self.pet.active()
                && !self.easter.active()
                && self.bug_pounce.is_none()
                && (!busy_interact || self.cursor_shape == CursorShape::Text)
                && self.grumpy <= 0.,
        );
        if !held && !self.layers.busy() && self.bug_pounce.is_none() {
            let scroll_paws_ok = matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair | CursorShape::Text
            );
            let gaze_scale = if matches!(
                self.cursor_shape,
                CursorShape::Pointer | CursorShape::NotAllowed
            ) {
                0.
            } else if scroll_paws_ok {
                1.0
            } else {
                0.45
            };
            self.scroll_react
                .apply(&mut frame, self.clip, move_speed, gaze_scale);
        }
        if !held
            && !self.layers.busy()
            && self.bug_pounce.is_none()
            && matches!(self.clip, Idle | Sit)
        {
            let head_scale = if matches!(
                self.cursor_shape,
                CursorShape::Pointer
                    | CursorShape::Text
                    | CursorShape::NotAllowed
                    | CursorShape::Wait
            ) {
                0.35
            } else {
                1.0
            };
            let front_paws_busy = self.scroll_react.paw_weight > 0.25;
            self.turn_motion
                .apply(&mut frame, head_scale, front_paws_busy);
        }
        let mut pose = frame.solve().project(0.);
        pose.pads = self.behaviors.details;
        pose.prop = prop;
        let (cat_x, cat_y) = self.position(scale);
        self.last_head = (
            cat_x + pose.joints[4].0 * scale,
            cat_y + pose.joints[4].1 * scale,
        );
        pose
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
            // 关闭随机待机动作，保证与原版基线轨迹的对照可复现。
            c.behaviors.rest = false;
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

    #[test]
    fn stationary_click_swipes_in_place_without_lunging_forward() {
        let mut c = Cat::new(400., 300., 0.78);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let dt = 1. / 60.;
        let mut t = 0.;
        for _ in 0..50 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        let start_pos = c.position(0.78);
        let base_gap = (start_pos.0 - c.chase.x).hypot(start_pos.1 - c.chase.y);
        assert!(base_gap > 15., "base_gap={base_gap}");

        for paw in [Left, Right] {
            c.press(paw);
            let mut saw_strike = false;
            for _ in 0..35 {
                t += dt;
                c.advance(dt, t, 1200., 800., 0.78, false);
                if c.layers.strike_progress().is_some() {
                    saw_strike = true;
                }
                let pos = c.position(0.78);
                let drift = (pos.0 - start_pos.0).hypot(pos.1 - start_pos.1);
                assert!(
                    drift < 1.5,
                    "{paw:?} click should stay in place without lunging: drift={drift:.2}"
                );
            }
            assert!(saw_strike, "{paw:?} click should still swipe paw");
            // 点完后静置 30 帧也不得前扑或后滑。
            for _ in 0..30 {
                t += dt;
                c.advance(dt, t, 1200., 800., 0.78, false);
                let pos = c.position(0.78);
                let drift = (pos.0 - start_pos.0).hypot(pos.1 - start_pos.1);
                assert!(
                    drift < 1.5,
                    "cat drifted after {paw:?} click: drift={drift:.2}"
                );
            }
        }
    }

    #[test]
    fn special_cursor_clicks_play_in_place_reactions_without_lunging() {
        let scale = 0.55;
        let dt = 1. / 60.;
        for (shape, paw) in [
            (CursorShape::Text, Left),
            (CursorShape::Text, Right),
            (CursorShape::NotAllowed, Left),
            (CursorShape::Wait, Left),
            (CursorShape::Pointer, Right),
        ] {
            let mut c = Cat::new(300., 300., scale);
            c.behaviors.rest = false;
            c.behaviors.hunt = false;
            let mut t = 0.;
            for i in 1..=30 {
                t += dt;
                c.moved(300. + i as f32 * 4., 300., false, t);
                c.advance(dt, t, 1200., 800., scale, false);
            }
            c.set_cursor_shape(shape);
            for _ in 0..45 {
                t += dt;
                c.advance(dt, t, 1200., 800., scale, false);
            }
            let start_pos = c.position(scale);
            c.press(paw);
            assert!(
                c.interact.animating(),
                "{shape:?} {paw:?} click should trigger in-place reaction"
            );
            for _ in 0..35 {
                t += dt;
                c.advance(dt, t, 1200., 800., scale, false);
                assert!(
                    c.layers.strike_progress().is_none(),
                    "{shape:?} {paw:?} click must not trigger generic strike slap"
                );
                let pos = c.position(scale);
                let drift = (pos.0 - start_pos.0).hypot(pos.1 - start_pos.1);
                assert!(
                    drift < 1.5,
                    "{shape:?} {paw:?} click should not lunge or drift: drift={drift:.2}"
                );
            }
        }
    }

    #[test]
    fn double_spin_triggers_grumpy_and_far_move_forgives() {
        let mut c = Cat::new(400., 300., 0.78);
        c.clip = Spin;
        c.phase = 0.99;
        c.spin(0.05, 5.0);
        assert_eq!(c.grumpy, 0.);
        assert_eq!(c.recent_spins, 1);

        c.clip = Spin;
        c.phase = 0.99;
        c.spin(0.05, 10.0);
        assert!(c.grumpy > 3.0);
        let pose = c.advance(1. / 60., 10.1, 1200., 800., 0.78, false);
        assert!(matches!(pose.prop, Some(Prop::Anger { .. })));

        c.moved(700., 300., false, 10.2);
        assert_eq!(c.grumpy, 0.);
    }

    #[test]
    fn cat_pounce_hits_misses_and_yields_to_click_or_toggle() {
        for (missed, interrupt) in [
            (false, None),
            (true, None),
            (false, Some(true)),
            (false, Some(false)),
        ] {
            let mut c = Cat::new(400., 300., 0.78);
            let dt = 1. / 60.;
            let mut t = 0.;
            for _ in 0..40 {
                t += dt;
                c.advance(dt, t, 1200., 800., 0.78, false);
            }
            for i in 1..=60 {
                t += dt;
                let x = 400. + (80. * i as f32 / 60.).round();
                c.moved(x, 300., false, t);
                c.advance(dt, t, 1200., 800., 0.78, false);
            }
            let mut base_y = 0_f32;
            for _ in 0..10 {
                t += dt;
                base_y = c.advance(dt, t, 1200., 800., 0.78, false).joints[4].1;
            }
            assert!(c.hunt.active());
            if let Some(click) = interrupt {
                if click {
                    c.press(Left);
                } else {
                    c.behaviors.hunt = false;
                }
                t += dt;
                c.advance(dt, t, 1200., 800., 0.78, false);
                assert!(!c.hunt.active());
                continue;
            }
            let mut min_y = base_y;
            let mut moved = false;
            for _ in 0..80 {
                t += dt;
                if missed && c.hunt.locked().is_some() && !moved {
                    moved = true;
                    c.moved(560., 300., false, t);
                }
                let pose = c.advance(dt, t, 1200., 800., 0.78, false);
                min_y = min_y.min(pose.joints[4].1);
            }
            assert!(!c.hunt.active());
            assert!(min_y < base_y - 5., "min_y={min_y} base_y={base_y}");
        }
    }

    #[test]
    fn disabling_rest_transitions_sit_to_lie_down_without_grooming() {
        let mut c = Cat::new(400., 400., 0.78);
        c.behaviors.rest = false;
        let dt = 1. / 60.;
        let mut t = 0.;
        let mut sat_at = None;
        for i in 1..=260 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
            if c.clip == Sit && sat_at.is_none() {
                sat_at = Some(i);
            }
            if c.clip == LieDown {
                // Idle 满 1 秒坐下，满 2.2 秒立刻开始趴下，不触发待机延迟。
                assert!(sat_at.is_some());
                assert!(i <= 140, "LieDown started too late at frame {i}");
                return;
            }
        }
        panic!("expected Sit -> LieDown transition");
    }

    #[test]
    fn pounce_landing_holds_position_without_backward_slide() {
        let mut c = Cat::new(400., 300., 0.78);
        c.behaviors.rest = false;
        let dt = 1. / 60.;
        let mut t = 0.;
        for _ in 0..40 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        for i in 1..=60 {
            t += dt;
            let x = 400. + (80. * i as f32 / 60.).round();
            c.moved(x, 300., false, t);
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        for _ in 0..10 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert!(c.hunt.active());
        for _ in 0..80 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert!(!c.hunt.active());
        let gap = (c.position(0.78).0 - c.chase.x).hypot(c.position(0.78).1 - c.chase.y);
        assert!(gap < 1., "cat slid back after pounce landing: gap={gap}");
    }

    #[test]
    fn resting_turn_freezes_clearance() {
        let mut c = Cat::new(500., 500., 0.78);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let dt = 1. / 60.;
        let mut t = 0.;
        for i in 1..=35 {
            t += dt;
            c.moved(500., 500. - i as f32 * 5., false, t);
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        // 停下并经历面向观察者的休息转身直到坐下，视觉纵坐标不得自己大幅向上复位。
        let mut checked_turn = false;
        let mut stop_y = None;
        let mut min_y = f32::INFINITY;
        for _ in 0..140 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
            if c.chase.turning() && c.idle > 0.4 {
                checked_turn = true;
            }
            if c.idle > 0.2 && matches!(c.clip, Idle | Sit) {
                let y = c.position(0.78).1;
                if stop_y.is_none() {
                    stop_y = Some(y);
                }
                min_y = min_y.min(y);
            }
        }
        assert!(checked_turn, "expected resting turn to occur");
        let stop_y = stop_y.expect("expected cat to come to rest");
        assert!(
            stop_y - min_y < 1.5,
            "cat drifted upward after stopping: stop_y={stop_y} min_y={min_y}"
        );
    }

    #[test]
    fn cursor_shape_drives_live_cat_interaction_and_suppresses_text_pounce() {
        let mut c = Cat::new(400., 300., 0.78);
        c.behaviors.rest = true;
        let dt = 1. / 60.;
        let mut t = 0.;
        for _ in 0..40 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }

        // 1. 悬停文字（小鱼干）并点击后：应退回观赏间距、不舔爪不睡下、流口水且抑制飞扑。
        c.set_cursor_shape(CursorShape::Text);
        for i in 1..=60 {
            t += dt;
            let x = 400. + (80. * i as f32 / 60.).round();
            c.moved(x, 300., false, t);
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        c.press(Left);
        let mut last_prop = None;
        let mut last_pupil = 0.;
        for _ in 0..200 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            last_prop = pose.prop;
            last_pupil = pose.pupil;
        }
        assert!(matches!(last_prop, Some(Prop::Drool { .. })));
        assert!(
            last_pupil > 0.7,
            "Details must not shrink Text dilated pupil: {last_pupil}"
        );
        assert!(!c.hunt.active(), "Text hover must suppress Hunt pounce");
        assert_eq!(
            c.clip, Sit,
            "cat must stay seated instead of sleeping on fish"
        );
        let gap = (c.position(0.78).0 - c.target.0).hypot(c.position(0.78).1 - c.target.1);
        assert!(
            gap > 48.,
            "cat should keep comfortable gap from fish: {gap}"
        );

        // 悬停小黄瓜时应炸毛弓背并显示 Spook 道具。
        c.set_cursor_shape(CursorShape::NotAllowed);
        let mut saw_spook = false;
        for _ in 0..45 {
            t += dt;
            saw_spook |= matches!(
                c.advance(dt, t, 1200., 800., 0.78, false).prop,
                Some(Prop::Spook { .. })
            );
        }
        assert!(saw_spook, "NotAllowed cucumber should trigger Spook");

        // 悬停小铃铛时前爪应持续抬起微晃，保持 60Hz+ 活跃。
        c.set_cursor_shape(CursorShape::Pointer);
        for _ in 0..45 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert!(c.interact.animating());
        assert_eq!(c.fps(240, true), 60);
    }

    #[test]
    fn cursor_shape_and_click_keep_cat_on_arrival_side() {
        let mut c = Cat::new(300., 300., 0.78);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let dt = 1. / 60.;
        let mut t = 0.;
        // 1. 从左侧走过来停下并完成面向观察者的休息转身，猫应仍在指针左侧。
        for i in 1..=40 {
            t += dt;
            c.moved(300. + i as f32 * 5., 300., false, t);
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        for _ in 0..90 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        let before_text = c.position(0.78);
        assert!(
            before_text.0 < c.target.0,
            "cat should stay on arrival left side: pos={before_text:?} target={:?}",
            c.target
        );

        // 2. 切到小鱼干并点击，拍完后应严格沿着左侧退开，不得绕到右侧。
        c.set_cursor_shape(CursorShape::Text);
        for _ in 0..20 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        c.press(Left);
        for _ in 0..120 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        let after_text = c.position(0.78);
        assert!(
            after_text.0 < c.target.0 && after_text.0 <= before_text.0 + 1.0,
            "cat switched sides instead of staying left: before={before_text:?} after={after_text:?} target={:?}",
            c.target
        );

        // 3. 静止切回默认黑点时，不应主动往里滑或换边。
        c.set_cursor_shape(CursorShape::Default);
        for _ in 0..45 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        let after_default = c.position(0.78);
        assert!(
            (after_default.0 - after_text.0).hypot(after_default.1 - after_text.1) < 1.0,
            "cat moved on returning to Default: {after_text:?} -> {after_default:?}"
        );
    }

    #[test]
    fn special_cursor_shapes_never_overlap_cat_when_pointer_moves_back_or_above() {
        let scale = 0.55;
        let mut c = Cat::new(300., 300., scale);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 从左侧走近后将指针往猫身体回移并切换到 Pointer（小虫子）：猫应在左侧退开避免重合。
        for i in 1..=30 {
            t += dt;
            c.moved(300. + i as f32 * 4., 300., false, t);
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let cat_now = c.position(scale);
        t += dt;
        c.moved(cat_now.0 + 18., cat_now.1, false, t);
        c.set_cursor_shape(CursorShape::Pointer);
        for _ in 0..45 {
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let pos = c.position(scale);
        let dx = (pos.0 - c.target.0) / scale;
        let dy = (pos.1 - c.target.1) / scale;
        let dist = dx.hypot(dy);
        let min_dist = Cat::min_shape_distance(dy / dist.max(1.), CursorShape::Pointer, scale);
        assert!(
            pos.0 < c.target.0 && dist >= min_dist - 2.5,
            "cat overlapped Pointer bug: pos={pos:?} target={:?} dist={dist:.1} min={min_dist:.1}",
            c.target
        );

        // 2. 从正下方走上来并切换到 Text（小鱼干）：应就近绕到 3/4 侧身位露出正脸与口水，且不重合。
        let mut c2 = Cat::new(400., 400., scale);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for i in 1..=30 {
            t2 += dt;
            c2.moved(400., 400. - i as f32 * 4., false, t2);
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        c2.set_cursor_shape(CursorShape::Text);
        for _ in 0..60 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        let pos2 = c2.position(scale);
        let dx2 = (pos2.0 - c2.target.0) / scale;
        let dy2 = (pos2.1 - c2.target.1) / scale;
        let dist2 = dx2.hypot(dy2);
        let min_dist2 = Cat::min_shape_distance(dy2 / dist2.max(1.), CursorShape::Text, scale);
        assert!(
            dist2 >= min_dist2 - 2.5 && dx2.abs() > 55.0 && dy2 <= 10.0 && c2.yaw.cos() > 0.05,
            "cat should sidestep from pure back view to 3/4 front-side for Text: dx2={dx2:.1} dy2={dy2:.1} dist2={dist2:.1} min_dist2={min_dist2:.1} yaw={:.2}",
            c2.yaw
        );

        // 3. 从正下方走上来并切换到 Pointer（小瓢虫）：同样绕到 3/4 侧身位露出下腰与眼睛，且不重合。
        let mut c3 = Cat::new(400., 400., scale);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for i in 1..=30 {
            t3 += dt;
            c3.moved(400., 400. - i as f32 * 4., false, t3);
            c3.advance(dt, t3, 1200., 800., scale, false);
        }
        c3.set_cursor_shape(CursorShape::Pointer);
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., scale, false);
        }
        let pos3 = c3.position(scale);
        let dx3 = (pos3.0 - c3.target.0) / scale;
        let dy3 = (pos3.1 - c3.target.1) / scale;
        let dist3 = dx3.hypot(dy3);
        let min_dist3 = Cat::min_shape_distance(dy3 / dist3.max(1.), CursorShape::Pointer, scale);
        assert!(
            dist3 >= min_dist3 - 2.5 && dx3.abs() > 60.0 && dy3 <= 10.0 && c3.yaw.cos() > 0.05,
            "cat should sidestep from pure back view to 3/4 front-side for Pointer: dx3={dx3:.1} dy3={dy3:.1} dist3={dist3:.1} min_dist3={min_dist3:.1} yaw={:.2}",
            c3.yaw
        );
    }

    #[test]
    fn pointer_ladybug_stares_at_target_and_click_pounces_then_steps_back() {
        let scale = 0.55;
        let mut c = Cat::new(450., 300., scale);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 从右向左走到 (400, 300) 停下，使其初始面朝左方。
        for i in 1..=30 {
            t += dt;
            c.moved(450. - i as f32 * 2., 300., false, t);
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let cat_now = c.position(scale);
        t += dt;
        // 2. 将小瓢虫放到猫正下方并切为 Pointer，猫应原地转身盯住小瓢虫且不重合。
        c.moved(cat_now.0, cat_now.1 + 52., false, t);
        c.set_cursor_shape(CursorShape::Pointer);
        for _ in 0..35 {
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let pos = c.position(scale);
        let aim = (c.target.0 - pos.0).atan2((c.target.1 - pos.1) / SIN);
        let yaw_err = (aim - c.yaw).sin().atan2((aim - c.yaw).cos()).abs();
        assert!(
            yaw_err < 0.2,
            "cat should turn in place to stare at ladybug: aim={aim:.2} yaw={:.2} err={yaw_err:.2}",
            c.yaw
        );
        let start_dx = (pos.0 - c.target.0) / scale;
        let start_dy = (pos.1 - c.target.1) / scale;
        let start_dist = start_dx.hypot(start_dy);
        let start_min =
            Cat::min_shape_distance(start_dy / start_dist.max(1.), CursorShape::Pointer, scale);
        assert!(
            start_dist >= start_min - 2.5,
            "cat overlapped ladybug before click: dist={start_dist:.1} min={start_min:.1}"
        );

        // 3. 点击触发双爪飞扑按住，不走单爪 Left 挥拍，结束后退回安全间距。
        c.press(Left);
        let mut min_dist_to_bug = f32::MAX;
        for _ in 0..42 {
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
            assert_ne!(
                c.layers.state(c.clip, false),
                Left,
                "clicking ladybug must trigger two-paw pounce instead of Left slap"
            );
            let p = c.position(scale);
            let d = ((p.0 - c.target.0) / scale).hypot((p.1 - c.target.1) / scale);
            min_dist_to_bug = min_dist_to_bug.min(d);
        }
        assert!(
            min_dist_to_bug < 25.,
            "bug pounce should land on ladybug: min_dist_to_bug={min_dist_to_bug:.1}"
        );
        let after = c.position(scale);
        let adx = (after.0 - c.target.0) / scale;
        let ady = (after.1 - c.target.1) / scale;
        let adist = adx.hypot(ady);
        let amin = Cat::min_shape_distance(ady / adist.max(1.), CursorShape::Pointer, scale);
        assert!(
            adist >= amin - 2.5 && after.1 < c.target.1,
            "cat should step back above ladybug after pounce: pos={after:?} target={:?} dist={adist:.1} min={amin:.1}",
            c.target
        );
    }

    #[test]
    fn scroll_swipes_paws_on_any_step_and_keeps_sleep() {
        let mut c = Cat::new(400., 400., 0.78);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        let dt = 1. / 60.;
        let mut t = 0.;
        for _ in 0..90 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert_eq!(c.clip, Sit);

        // 1. 单格向上轻滚：保持坐姿不翻滚，抬头眼珠向上追并立即触发大幅度双前爪帮划。
        c.scroll(0, 1);
        t += dt;
        let up_pose = c.advance(dt, t, 1200., 800., 0.78, false);
        assert_eq!(c.clip, Sit);
        assert!(
            up_pose.face[4] > 0.15,
            "single scroll up should look up: {}",
            up_pose.face[4]
        );
        assert!(
            c.scroll_react.paw_weight > 0.2,
            "single scroll up should start lifting paws immediately: {}",
            c.scroll_react.paw_weight
        );
        for _ in 0..6 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert!(
            c.scroll_react.paw_weight > 0.7,
            "single scroll up should reach full paw swipe: {}",
            c.scroll_react.paw_weight
        );

        // 2. 单格向下滚：眼珠转向下方追看且保持抬爪帮划。
        for _ in 0..2 {
            c.scroll(0, -1);
            t += dt;
        }
        let down_pose = c.advance(dt, t, 1200., 800., 0.78, false);
        assert_eq!(c.clip, Sit);
        assert!(
            down_pose.face[4] < -0.15,
            "single scroll down should look down: {}",
            down_pose.face[4]
        );
        assert!(
            c.scroll_react.paw_weight > 0.4,
            "single scroll down should keep paws lifted: {}",
            c.scroll_react.paw_weight
        );

        // 3. 连续快滚：不翻滚，双前爪抬起交替帮划，停滚后平滑回落归零。
        for _ in 0..6 {
            c.scroll(0, -2);
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert_eq!(c.clip, Sit);
        assert!(
            c.scroll_react.paw_weight > 0.4,
            "brisk scroll should lift front paws: {}",
            c.scroll_react.paw_weight
        );
        for _ in 0..220 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert!(
            !c.scroll_react.active(),
            "scroll react should settle after idle"
        );

        // 4. 睡着时滚轮不吵醒，保持 Sleep 与 12 FPS。
        for _ in 0..220 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        assert_eq!(c.clip, Sleep);
        c.scroll(0, -3);
        t += dt;
        c.advance(dt, t, 1200., 800., 0.78, false);
        assert_eq!(c.clip, Sleep);
        assert_eq!(c.fps(240, false), 12);

        // 5. 悬停小瓢虫时快滚不应抬起帮划前爪打架；悬停小黄瓜时应原地盯住黄瓜。
        let mut c2 = Cat::new(450., 300., 0.55);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for i in 1..=30 {
            t2 += dt;
            c2.moved(450. - i as f32 * 2., 300., false, t2);
            c2.advance(dt, t2, 1200., 800., 0.55, false);
        }
        c2.set_cursor_shape(CursorShape::Pointer);
        for _ in 0..12 {
            c2.scroll(0, -2);
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.55, false);
        }
        assert!(
            c2.scroll_react.paw_weight < 0.05,
            "scroll paw swipe must stay disabled over Pointer interaction: {}",
            c2.scroll_react.paw_weight
        );
        let p2 = c2.position(0.55);
        t2 += dt;
        c2.moved(p2.0, p2.1 + 52., false, t2);
        c2.set_cursor_shape(CursorShape::NotAllowed);
        for _ in 0..35 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.55, false);
        }
        let pos_cuc = c2.position(0.55);
        let aim_cuc = (c2.target.0 - pos_cuc.0).atan2((c2.target.1 - pos_cuc.1) / SIN);
        let err_cuc = (aim_cuc - c2.yaw)
            .sin()
            .atan2((aim_cuc - c2.yaw).cos())
            .abs();
        assert!(
            err_cuc < 0.35,
            "cat should stare at cucumber: aim={aim_cuc:.2} yaw={:.2} err={err_cuc:.2}",
            c2.yaw
        );

        // 6. 默认光标下向上走停后：底层 Chase 仍在背身，显示层顺势侧身斜刹并叠加回头领转与小碎步，
        // 滚轮时继续原地转向正面且全程无垂直漂移，停滚后不重新背过身去并完全收势。
        let mut c3 = Cat::new(400., 400., 0.55);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for i in 1..=30 {
            t3 += dt;
            c3.moved(400., 400. - i as f32 * 4., false, t3);
            c3.advance(dt, t3, 1200., 800., 0.55, false);
        }
        let mut stop_pos = None;
        let mut max_head_lead = 0.0_f32;
        let mut max_step_weight = 0.0_f32;
        for _ in 0..42 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.55, false);
            if stop_pos.is_none() && matches!(c3.clip, Idle | Sit) && c3.chase.speed() < 45. {
                stop_pos = Some(c3.position(0.55));
            }
            max_head_lead = max_head_lead.max(c3.turn_motion.head_lead.abs());
            max_step_weight = max_step_weight.max(c3.turn_motion.step_weight);
        }
        let stop_pos = stop_pos.expect("cat should settle into Idle/Sit after walking up");
        assert!(
            c3.chase.yaw.cos() < -0.5,
            "precondition: Chase should still end facing away after walking up: chase_yaw={:.2} cos={:.2}",
            c3.chase.yaw,
            c3.chase.yaw.cos()
        );
        assert!(
            c3.yaw.cos() > 0.25,
            "brake pivot should turn display yaw out of pure back view: yaw={:.2} cos={:.2}",
            c3.yaw,
            c3.yaw.cos()
        );
        assert!(
            max_head_lead > 0.15,
            "turning out of back view should lead with head: max_head_lead={max_head_lead:.3}"
        );
        assert!(
            max_step_weight > 0.25,
            "turning out of back view should trigger in-place stepping: max_step_weight={max_step_weight:.3}"
        );
        assert!(
            (c3.position(0.55).1 - stop_pos.1).abs() < 1.5,
            "brake pivot must not drift vertically: stop_y={:.2} end_y={:.2}",
            stop_pos.1,
            c3.position(0.55).1
        );
        for _ in 0..25 {
            c3.scroll(0, -2);
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.55, false);
        }
        assert!(
            c3.yaw.cos() > 0.55,
            "scrolling while facing away should turn cat forward: yaw={:.2} cos={:.2}",
            c3.yaw,
            c3.yaw.cos()
        );
        for _ in 0..20 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.55, false);
        }
        assert!(
            c3.yaw.cos() > 0.55,
            "cat should stay facing forward after scrolling stops: yaw={:.2} cos={:.2}",
            c3.yaw,
            c3.yaw.cos()
        );
        assert!(
            (c3.position(0.55).1 - stop_pos.1).abs() < 1.5,
            "turning forward on scroll must not drift vertically: stop_y={:.2} end_y={:.2}",
            stop_pos.1,
            c3.position(0.55).1
        );
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.55, false);
        }
        assert!(
            !c3.turn_motion.active(),
            "turn motion should fully settle after stopping turn: head_lead={:.3} step_weight={:.3}",
            c3.turn_motion.head_lead,
            c3.turn_motion.step_weight
        );
    }

    #[test]
    fn easter_pet_grumpy_and_wake_never_get_stuck_or_teleport_on_move() {
        let dt = 1. / 60.;

        // 1. 清醒彩蛋触发后移动鼠标 600px：立即打断彩蛋、途经奔跑、单帧不瞬移且最终追上。
        let mut c = Cat::new(300., 400., 0.78);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.behaviors.easter = true;
        c.easter.skip_warmup();
        let mut t = 0.;
        for _ in 0..420 {
            t += dt;
            c.advance(dt, t, 1600., 900., 0.78, false);
            if c.easter.active() {
                break;
            }
        }
        assert!(c.easter.active(), "precondition: easter egg should trigger");
        let mut prev = c.position(0.78);
        let mut saw_run = false;
        let mut max_step = 0.0_f32;
        for i in 1..=200 {
            t += dt;
            if i == 1 {
                c.moved(900., 400., false, t);
            }
            c.advance(dt, t, 1600., 900., 0.78, false);
            if i == 1 {
                assert!(
                    !c.easter.active(),
                    "moving pointer must cancel easter egg immediately"
                );
            }
            saw_run |= c.clip == Run;
            let pos = c.position(0.78);
            max_step = max_step.max((pos.0 - prev.0).hypot(pos.1 - prev.1));
            prev = pos;
        }
        assert!(
            saw_run,
            "cat should run toward distant pointer after easter"
        );
        assert!(
            max_step < 32.0,
            "cat teleported after easter cancel: max_step={max_step:.2}"
        );
        assert!(
            (c.chase.x - 900.).hypot(c.chase.y - 400.) < 45.,
            "cat should reach pointer after easter cancel: ({:.1}, {:.1})",
            c.chase.x,
            c.chase.y
        );

        // 2. grumpy > 0 时平滑每次移走 15px 共 300px：解除生气并平滑追上，不卡住不瞬移。
        let mut c2 = Cat::new(300., 400., 0.78);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        c2.behaviors.easter = true;
        c2.grumpy = 3.0;
        let mut t2 = 0.;
        let mut prev2 = c2.position(0.78);
        let mut max_step2 = 0.0_f32;
        for i in 1..=20 {
            t2 += dt;
            c2.moved(300. + i as f32 * 15., 400., false, t2);
            c2.advance(dt, t2, 1600., 900., 0.78, false);
            let pos = c2.position(0.78);
            max_step2 = max_step2.max((pos.0 - prev2.0).hypot(pos.1 - prev2.1));
            prev2 = pos;
        }
        assert_eq!(c2.grumpy, 0., "smoothly moving away should clear grumpy");
        for _ in 0..120 {
            t2 += dt;
            c2.advance(dt, t2, 1600., 900., 0.78, false);
            let pos = c2.position(0.78);
            max_step2 = max_step2.max((pos.0 - prev2.0).hypot(pos.1 - prev2.1));
            prev2 = pos;
        }
        assert!(
            max_step2 < 32.0,
            "cat teleported after clearing grumpy: max_step2={max_step2:.2}"
        );
        assert!(
            (c2.chase.x - 600.).hypot(c2.chase.y - 400.) < 45.,
            "cat should catch up after clearing grumpy: ({:.1}, {:.1})",
            c2.chase.x,
            c2.chase.y
        );

        // 3. 睡觉 Wake 期间移远 600px：起身后平滑奔跑而非瞬移。
        let mut c3 = Cat::new(300., 400., 0.78);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for _ in 0..260 {
            t3 += dt;
            c3.advance(dt, t3, 1600., 900., 0.78, false);
        }
        assert_eq!(c3.clip, Sleep);
        let mut prev3 = c3.position(0.78);
        let mut max_step3 = 0.0_f32;
        for i in 1..=200 {
            t3 += dt;
            if i == 1 {
                c3.moved(900., 400., false, t3);
            }
            c3.advance(dt, t3, 1600., 900., 0.78, false);
            let pos = c3.position(0.78);
            max_step3 = max_step3.max((pos.0 - prev3.0).hypot(pos.1 - prev3.1));
            prev3 = pos;
        }
        assert!(
            max_step3 < 32.0,
            "cat teleported after waking up: max_step3={max_step3:.2}"
        );
        assert!(
            (c3.chase.x - 900.).hypot(c3.chase.y - 400.) < 45.,
            "cat should catch up after waking up: ({:.1}, {:.1})",
            c3.chase.x,
            c3.chase.y
        );
    }

    #[test]
    fn stationary_cat_never_bobs_vertically_on_scroll_easter_or_after_sidestep() {
        let scale = 0.55;
        let dt = 1. / 60.;

        // 1. 从下方走上来完成 3/4 侧移后，连续滚轮不应拉回 pointer_clearance 造成上下往复晃动。
        let mut c = Cat::new(400., 400., scale);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let mut t = 0.;
        for i in 1..=30 {
            t += dt;
            c.moved(400., 400. - i as f32 * 4., false, t);
            c.advance(dt, t, 1200., 800., scale, false);
        }
        c.set_cursor_shape(CursorShape::Text);
        for _ in 0..60 {
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let settled_y = c.position(scale).1;
        let mut min_y = settled_y;
        let mut max_y = settled_y;
        for i in 0..60 {
            if i < 8 {
                c.scroll(0, -2);
            }
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
            let py = c.position(scale).1;
            let dy_unsc = (py - c.target.1) / scale;
            assert!(
                dy_unsc <= 12.0,
                "cat dropped back below Text cursor after sidestep: frame={i} dy_unsc={dy_unsc:.1}"
            );
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
        assert!(
            max_y - min_y < 4.0,
            "cat bobbed vertically on scroll after sidestep: range={:.2}",
            max_y - min_y
        );

        // 2. 默认黑点静止完成休息转身后，滚轮、喵叫、3px 轻抖都不应引起明显上下漂移。
        let mut c2 = Cat::new(350., 350., scale);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for i in 1..=30 {
            t2 += dt;
            c2.moved(350. + i as f32 * 4., 350., false, t2);
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        for _ in 0..90 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        let rest_y = c2.position(scale).1;
        let base_target = c2.target;
        for i in 0..60 {
            if i < 6 {
                c2.scroll(0, -1);
            }
            if i == 15 {
                c2.meow();
            }
            if i == 30 {
                c2.moved(base_target.0 + 3.0, base_target.1, false, t2);
            }
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., scale, false);
            let py = c2.position(scale).1;
            assert!(
                (py - rest_y).abs() < 1.0,
                "stationary cat drifted vertically: frame={i} rest_y={rest_y:.2} py={py:.2}"
            );
        }

        // 3. 小瓢虫完成 3/4 侧移后点击飞扑，收尾应回到 3/4 侧而不掉回下方。
        let mut c3 = Cat::new(400., 400., scale);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for i in 1..=30 {
            t3 += dt;
            c3.moved(400., 400. - i as f32 * 4., false, t3);
            c3.advance(dt, t3, 1200., 800., scale, false);
        }
        c3.set_cursor_shape(CursorShape::Pointer);
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., scale, false);
        }
        c3.press(Left);
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., scale, false);
        }
        let after_pounce = c3.position(scale);
        let dy_after = (after_pounce.1 - c3.target.1) / scale;
        assert!(
            dy_after <= 12.0,
            "cat dropped back below Pointer cursor after sidestep pounce: dy_after={dy_after:.1}"
        );
    }
}
