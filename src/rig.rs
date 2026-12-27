//! 关节动画采样。动作资源来自 CatCursor (MIT)，格式见 tools/export-rig.cjs。
mod solve;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
    Idle,
    Walk,
    Run,
    Sit,
    LieDown,
    Sleep,
    Wake,
    Left,
    Right,
    Both,
    Stretch,
    /// 保留占位以对齐 assets/cat.rig 的枚举下标。
    #[cfg_attr(not(test), allow(dead_code))]
    Roll,
    Spin,
    Purr,
    Loading,
    Meow,
}

/// 俯角 22°，和毛线球使用相同的地面坐标系。
pub const SIN: f32 = 0.3746066;
pub const COS: f32 = 0.92718387;

#[derive(Clone, Copy, Default, Debug)]
pub struct Point(pub f32, pub f32, pub f32);

impl Point {
    /// 关节在两帧之间线性插值，也用于计算肢体中点。
    pub fn mix(self, other: Self, t: f32) -> Self {
        Self(
            self.0 + (other.0 - self.0) * t,
            self.1 + (other.1 - self.1) * t,
            self.2 + (other.2 - self.2) * t,
        )
    }

    /// 沿局部轴移动，生成耳根和五官的位置。
    pub fn along(self, axis: Self, distance: f32) -> Self {
        Self(
            self.0 + axis.0 * distance,
            self.1 + axis.1 * distance,
            self.2 + axis.2 * distance,
        )
    }

    /// 先绕竖轴转向，再投影为屏幕横纵坐标和朝向观察者的深度。
    fn project(self, (s, c): (f32, f32)) -> Self {
        let z = self.2 * c - self.0 * s;
        Self(
            self.0 * c + self.2 * s,
            z * SIN - self.1 * COS,
            z * COS + self.1 * SIN,
        )
    }
}

/// 湿脚印或泥土脚印类型，分别对应流口水后与刨土后跑开留下的小梅花印。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PawPrintKind {
    Wet,
    Dirt,
}

/// 相对于当前猫图层的单个地面脚印数据（逻辑像素坐标偏移）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PawPrint {
    pub dx: f32,
    pub dy: f32,
    pub yaw: f32,
    pub alpha: f32,
    /// 落印瞬间爪子的湿润/沾土饱和度（0.28..=1.0），越往后越干越小。
    pub strength: f32,
    pub kind: PawPrintKind,
}

/// 与猫同屏绘制的轻量漫画道具，不参与骨骼求解和点击拦截。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prop {
    /// 在猫身前飞舞的蝴蝶，坐标为相对于猫原点的骨架单位。
    Butterfly {
        x: f32,
        y: f32,
        wing: f32,
        alpha: f32,
    },
    /// 深夜待机时在猫身前缓慢飘浮的微光萤火虫，坐标为骨架单位。
    Firefly {
        x: f32,
        y: f32,
        glow: f32,
        alpha: f32,
    },
    /// 打喷嚏时从鼻尖喷出的气流线条，进度范围 0 到 1。
    Sneeze { progress: f32 },
    /// 连续转晕生气时浮在头顶的红色井字怒气符号，进度范围 0 到 1。
    Anger { progress: f32 },
    /// 盯着小鱼干馋到流口水的晶莹水滴与地上越积越大的水潭。
    Drool {
        phase: f32,
        alpha: f32,
        /// 地上口水潭的累计量，停留在输入框时持续增长，移开后清零。
        puddle: f32,
    },
    /// 看到小黄瓜炸毛弓背时的抖动炸毛刺与惊吓线条。
    Spook { phase: f32, alpha: f32 },
    /// 滚轮挖坑挖深后刨出的小宝贝：常规为小鱼骨头，青耳小黑模式为发光薄荷灵珠。
    Treasure { progress: f32, yaw: f32, orb: bool },
}

/// 青耳小黑专属 MTJJ 简笔表情态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum XiaoheiMood {
    #[default]
    Normal,
    /// 嫌弃/静音飞机耳时的经典「— —」死鱼眼。
    Deadpan,
    /// 歪头疑惑或久坐提醒时的豆豆白眼 + 「ω」猫嘴。
    DotEyes,
    /// 摸头、蹭手撒娇或呼噜时的腮红「///」。
    Blush,
}

/// 青耳小黑专属尾巴分身“嘿咻”参数：`(dx, dy, squash, progress, size, behind)`。
/// `progress` 为 `0..=1` 出场/收回进度，`size` 为体积守恒缩放倍率。
pub type Heixiu = (f32, f32, f32, f32, f32, bool);

/// 青耳小黑空间传送门视觉参数（远距闪现与追球换位共用）。
#[derive(Clone, Copy, Debug)]
pub struct Portal {
    /// 传送门张开程度，范围 0..=1.1（驱动门体缩放与透明过渡）。
    pub open: f32,
    /// 内部空间涡旋旋转相位（弧度）。
    pub phase: f32,
    /// true 为起点钻入门，false 为终点钻出门。
    pub entering: bool,
    /// 追球换位时的成对副传送门相对偏移（以猫脚底 ORIGIN 为原点、缩放前局部坐标）。
    pub twin: Option<(f32, f32)>,
}

#[derive(Clone, Copy)]
pub struct Pose {
    pub joints: [Point; 43],
    /// 末三项为螺旋眼角度（弧度）、特效周期进度和呼噜强度。
    pub face: [f32; 16],
    /// 瞳孔相对放大程度，范围 (0, 1]。
    /// 零表示保留动作原有的眼部轮廓，不绘制高光。
    pub pupil: f32,
    /// 为真时在抬起的爪底绘制粉色肉垫。
    pub pads: bool,
    /// 当前叠加的漫画道具（蝴蝶、喷嚏气流或怒气符号）。
    pub prop: Option<Prop>,
    /// 滚轮刨坑时在猫前方的土坑与飞溅土块星子：Some((phase, alpha, intensity))。
    pub scroll_dig: Option<(f32, f32, f32)>,
    /// 滚轮刨坑在猫身后慢慢堆起的小土堆：Some((mound_volume, alpha))。
    pub dig_mound: Option<(f32, f32)>,
    /// 滚轮刨坑飞溅到猫毛上的土星子与闪光：Some((coat_amount, twinkle_phase))。
    pub dig_coat: Option<(f32, f32)>,
    /// 深夜睡眠时在 Zzz 旁绘制迷你弯月标记。
    pub night_moon: bool,
    /// 波浪抖毛期间在头侧闪现的抖动线：Some((进度, 透明度))。
    pub shake_lines: Option<(f32, f32)>,
    /// 切换特殊形态歪头观望时浮在头顶的小问号：Some((透明度, 偏头方向 -1/1))。
    pub question: Option<(f32, f32)>,
    /// 本帧求解使用的水平显示朝向（弧度），供地面特效对齐前后方向。
    pub yaw: f32,
    /// 全速奔跑或急停斜刹时的脚边轻尘：Some((phase, intensity))。
    pub run_dust: Option<(f32, f32)>,
    /// 踩完口水或刨完土跑开后留下的渐淡地面小梅花脚印。
    pub paw_prints: [Option<PawPrint>; 12],
    /// 复制事件后嘴边叼着或甩头抛出的迷你白纸条：Some((flutter_phase, progress, tossed))。
    pub carry_note: Option<(f32, f32, bool)>,
    /// 久坐温柔提醒时浮在头顶的小茶杯气泡：Some((alpha, steam_phase))。
    pub break_tea: Option<(f32, f32)>,
    /// 桌面通知到达瞬间头顶浮现的白边感叹号：Some((alpha, phase))。
    pub notify_alert: Option<(f32, f32)>,
    /// 整点轻报时浮在头顶的迷你时钟气泡：Some((alpha, phase, hour_12))。
    pub hour_chime: Option<(f32, f32, u8)>,
    /// 深睡鼻尖呼吸小鼻涕泡或猛醒破裂水珠：Some((size_norm, pop_progress))。
    pub sleep_bubble: Option<(f32, f32)>,
    /// 青耳小黑专属尾巴分身“嘿咻”：最多 2 颗无五官圆团。
    pub heixiu: [Option<Heixiu>; 2],
    /// 青耳小黑弹吓或飞扑腾空时的迷你黑小翅膀：Some((flap_phase, alpha))。
    pub xiaohei_wings: Option<(f32, f32)>,
    /// 青耳小黑专属简笔表情态。
    pub xiaohei_mood: XiaoheiMood,
    /// 青耳小黑空间能力环：Some((progress 0..=1, intensity))。
    pub space_ring: Option<(f32, f32)>,
    /// 青耳小黑空间传送门（远距闪现与追球换位）。
    pub portal: Option<Portal>,
    /// 插上电源瞬间头顶闪现的充能闪电微光：Some(progress 0..=1)。
    pub power_spark: Option<f32>,
    /// 躯干、耳朵、阴影和特效的绘制参数。
    pub shape: [f32; 12],
}

impl Pose {
    pub fn project(mut self, yaw: f32) -> Self {
        let rotation = yaw.sin_cos();
        for point in &mut self.joints {
            *point = point.project(rotation);
        }
        self
    }
}

/// 各关节求解前的局部姿态。距离按未缩放的地面单位，角度为弧度。
#[derive(Clone, Copy, Default, Debug)]
pub struct Frame {
    pub root: Point,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub pivot: f32,
    pub squash: f32,
    pub pelvis: Point,
    pub pelvis_roll: f32,
    pub chest: Point,
    pub chest_roll: f32,
    pub head: Point,
    /// 头部偏航、俯仰、侧倾，左右耳分别为俯仰和外展。
    pub angles: Point,
    pub ears: [f32; 4],
    /// 顺序为左前、右前、左后、右后。
    pub paws: [Point; 4],
    pub curl: [f32; 4],
    /// 抬起、侧摆、向上弯、侧弯、波幅、相位和贴地程度。
    pub tail: [f32; 7],
    pub face: [f32; 16],
    /// 运行时叠加的瞳孔相对大小，不属于骨架的 69 个通道。
    /// 零表示未叠加眼部细节。
    pub pupil: f32,
    /// 运行时尾巴长度倍率（零表示 1.0，青耳小黑设为 1.38），不属于 69 个通道。
    pub tail_scale: f32,
    pub shadow: [f32; 2],
    pub spinner: f32,
    pub loud: f32,
}

const CHANNELS: usize = 69;
type Channels = [f32; CHANNELS];
impl Frame {
    /// 从资源的固定通道布局恢复有名称的动作参数。
    pub fn from_channels(a: Channels) -> Self {
        let point = |i: usize| Point(a[i], a[i + 1], a[i + 2]);
        Self {
            root: point(0),
            yaw: a[3],
            pitch: a[4],
            roll: a[5],
            pivot: a[6],
            squash: a[7],
            pelvis: point(8),
            pelvis_roll: a[11],
            chest: point(12),
            chest_roll: a[15],
            head: point(16),
            angles: point(19),
            ears: a[22..26].try_into().unwrap(),
            paws: std::array::from_fn(|i| point(26 + i * 3)),
            curl: a[38..42].try_into().unwrap(),
            tail: a[42..49].try_into().unwrap(),
            face: a[49..65].try_into().unwrap(),
            pupil: 0.,
            tail_scale: 0.,
            shadow: [a[65], a[66]],
            spinner: a[67],
            loud: a[68],
        }
    }

    /// 按导出顺序展开，便于在同一组通道上做动作叠加和惯性过渡。
    pub fn channels(self) -> Channels {
        let mut a = [0.; CHANNELS];
        for (i, Point(x, y, z)) in [
            (0, self.root),
            (8, self.pelvis),
            (12, self.chest),
            (16, self.head),
            (19, self.angles),
            (26, self.paws[0]),
            (29, self.paws[1]),
            (32, self.paws[2]),
            (35, self.paws[3]),
        ] {
            a[i..i + 3].copy_from_slice(&[x, y, z]);
        }
        a[3..8].copy_from_slice(&[self.yaw, self.pitch, self.roll, self.pivot, self.squash]);
        a[11] = self.pelvis_roll;
        a[15] = self.chest_roll;
        a[22..26].copy_from_slice(&self.ears);
        a[38..42].copy_from_slice(&self.curl);
        a[42..49].copy_from_slice(&self.tail);
        a[49..65].copy_from_slice(&self.face);
        a[65..].copy_from_slice(&[self.shadow[0], self.shadow[1], self.spinner, self.loud]);
        a
    }
}

/// 以切换瞬间的位移和速度差为起点，让新动作从第一帧起就按自身节奏播放。
pub struct Transition {
    offset: Channels,
    speed: Channels,
    duration: f32,
    elapsed: f32,
}
impl Transition {
    pub fn new(duration: f32) -> Self {
        Self {
            offset: [0.; CHANNELS],
            speed: [0.; CHANNELS],
            duration,
            elapsed: 0.,
        }
    }

    /// 首帧计算补偿，随后按五次曲线衰减。尾巴的恢复时长是身体的 1.6 倍。
    pub fn apply(
        &mut self,
        next: &mut Frame,
        last: Frame,
        previous: Frame,
        last_dt: f32,
        dt: f32,
    ) -> bool {
        let mut a = next.channels();
        if self.elapsed == 0. {
            let from = last.channels();
            let prev = previous.channels();
            for i in 0..CHANNELS {
                if matches!(i, 60 | 62 | 63 | 67) {
                    continue;
                }
                let diff = |v: f32| {
                    if matches!(i, 3..=5 | 19 | 47) {
                        v.sin().atan2(v.cos())
                    } else {
                        v
                    }
                };
                let delta = diff(from[i] - a[i]);
                let speed = diff(from[i] - prev[i]) / last_dt;
                let limit = delta.abs() / self.duration * if speed * delta > 0. { 1.5 } else { 3. };
                self.offset[i] = delta;
                self.speed[i] = speed.clamp(-limit, limit);
            }
        }
        self.elapsed += dt;
        let weights = |duration: f32| {
            let t = (self.elapsed / duration).min(1.);
            let t3 = t * t * t;
            (
                1. + t3 * (-10. + t * (15. - 6. * t)),
                (t + t3 * (-6. + t * (8. - 3. * t))) * duration,
            )
        };
        let body = weights(self.duration);
        let tail = weights(self.duration * 1.6);
        for (i, v) in a.iter_mut().enumerate() {
            let (pos, vel) = if (42..49).contains(&i) { tail } else { body };
            *v += self.offset[i] * pos + self.speed[i] * vel;
            if matches!(i,38..=41|49..=51|54..=58|61|64|68) {
                *v = v.clamp(0., 1.);
            }
        }
        *next = Frame::from_channels(a);
        if next.roll == 0. {
            for paw in &mut next.paws {
                paw.1 = paw.1.max(0.);
            }
        }
        self.elapsed >= self.duration * 1.6
    }
}

const DATA: &[u8] = include_bytes!("../assets/cat.rig");
struct Record {
    start: usize,
    count: usize,
    seconds: f32,
}
fn read(i: usize) -> f32 {
    f32::from_le_bytes(DATA[i * 4..i * 4 + 4].try_into().unwrap())
}
static CLIPS: LazyLock<[Record; 18]> = LazyLock::new(|| {
    let mut offset = 0;
    let records = std::array::from_fn(|_| {
        let count = read(offset) as usize;
        let seconds = read(offset + 1);
        let start = offset + 2;
        offset = start + (count + 1) * CHANNELS;
        Record {
            start,
            count,
            seconds,
        }
    });
    assert_eq!(offset * 4, DATA.len());
    records
});

/// 只在特效相位回绕时跨越周期接缝，不把连续转身的角度折叠到单圈。
fn sample(index: usize, phase: f32) -> Channels {
    let r = &CLIPS[index];
    let pos = phase.clamp(0., 1.) * r.count as f32;
    let first = (pos as usize).min(r.count - 1);
    let weight = pos - first as f32;
    std::array::from_fn(|i| {
        let offset = r.start + first * CHANNELS + i;
        let start = read(offset);
        let d = read(offset + CHANNELS) - start;
        if matches!(i, 63 | 67) && d < -0.5 {
            (start + (d + 1.) * weight).rem_euclid(1.)
        } else if matches!(i, 3..=5 | 19 | 47) && d.abs() > std::f32::consts::PI {
            start + d.sin().atan2(d.cos()) * weight
        } else {
            start + d * weight
        }
    })
}
impl Clip {
    pub fn duration(self) -> f32 {
        CLIPS[self as usize].seconds
    }
    pub fn frame(self, phase: f32) -> Frame {
        self.oriented(phase, 0.)
    }
    /// 根据面向观察者的角度在两种挥爪姿态间插值，支撑腿保持原来的世界朝向。
    pub fn oriented(self, phase: f32, yaw: f32) -> Frame {
        let mut a = sample(self as usize, phase);
        let mut planted = [false; 4];
        if matches!(self, Self::Left | Self::Right) {
            let right = self == Self::Right;
            let side = if right { 1. } else { -1. };
            let mix = smooth((side * yaw.sin() + 0.6) / 1.2).max(smooth((0.1 - yaw.cos()) / 0.7));
            let b = sample(16 + usize::from(right), phase);
            for (x, y) in a.iter_mut().zip(b) {
                *x += (y - *x) * mix;
            }
            planted = [right, !right, true, true];
        } else if self == Self::Both {
            a[3] -= 38_f32.to_radians()
                * yaw.sin()
                * smooth((phase - 0.04) / 0.2)
                * (1. - smooth((phase - 0.28) / 0.12));
            planted = [false, false, true, true];
        }
        let mut p = Frame::from_channels(a);
        if planted[2] {
            let (s, c) = p.yaw.sin_cos();
            for (foot, down) in p.paws.iter_mut().zip(planted) {
                if down {
                    (foot.0, foot.2) = (foot.0 * c - foot.2 * s, foot.2 * c + foot.0 * s);
                }
            }
        }
        p
    }
    #[cfg(test)]
    pub fn sample(self, phase: f32) -> Pose {
        self.frame(phase).solve()
    }
}
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
