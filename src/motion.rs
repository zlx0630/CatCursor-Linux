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
use crate::rest::Rest;
use crate::rig::{
    Clip::{self, *},
    Frame, PawPrint, PawPrintKind, Point, Portal, Pose, Prop, SIN, Transition, XiaoheiMood,
    smooth,
};
use std::f32::consts::{FRAC_PI_4, PI, TAU};

mod crossing;
#[path = "lock_pose.rs"]
mod lock_pose;
mod play;

/// 原版趴下动作与坐姿最接近的采样点，以及起身时骨盆达到站姿高度 80% 的采样点。
const SIT_AT: f32 = 0.2775;
const RISE_AT: f32 = 0.36;
/// 点击小瓢虫时双爪飞扑、按住及轻跳回退的总时长（秒）。
const BUG_POUNCE_DUR: f32 = 0.56;
/// 睡醒招牌“伸大懒腰”持续时长（秒）。
const CAT_STRETCH_DUR: f32 = 1.15;
/// 刨坑沾灰“阿嚏”打喷嚏并抹鼻子的持续时长（秒）。
const DUST_SNEEZE_DUR: f32 = 1.65;
/// 剪贴板复制后嘴边叼小纸条持续时长及尾部吐纸渐隐时长（秒）。
const CARRY_NOTE_DUR: f32 = 5.5;
const CARRY_DROP_TAIL: f32 = 0.65;
/// 久坐温柔提醒周期、离线归零间隔与茶杯气泡展示时长（秒）。
const BREAK_INTERVAL_SECS: f32 = 45.0 * 60.0;
const BREAK_IDLE_RESET_SECS: f32 = 180.0;
const BREAK_REMIND_DUR: f32 = 14.0;
/// 湿脚印 / 土脚印在地面留存并渐淡消失的时长（秒）及同屏最大显示槽位。
const PAW_PRINT_LIFE: f32 = 1.50;
const PAW_PRINT_SLOTS: usize = 12;
/// 离开超过 5 分钟回来动鼠标触发“久别重逢”欢喜迎驾。
const REUNION_GAP_SECS: f32 = 300.0;
const REUNION_DUR: f32 = 1.45;
/// 桌面通知到达感叹号与整点轻报时小圆钟持续时长（秒）。
const NOTIFY_ALERT_DUR: f32 = 1.35;
const HOUR_CHIME_DUR: f32 = 2.0;
/// 睡前真实小猫“原地踩窝转半圈”再趴下的持续时长（秒）。
const NESTLE_CIRCLE_DUR: f32 = 1.05;
/// 睡前/午后偶发打大哈欠、落地缓冲、奔跑后喘气平复与熟睡浅扰动参数。
const YAWN_DUR: f32 = 1.25;
const YAWN_COOLDOWN: f32 = 30.0;
const LANDING_SQUASH_DUR: f32 = 0.18;
const POST_SPRINT_DUR: f32 = 1.45;
const SLEEP_STIR_DUR: f32 = 0.62;
const SLEEP_WAKE_THRESHOLD: f32 = 8.5;

/// 按给定百分比概率随机掷签（每次使用独立随机种子）。
fn roll_pct(salt: u8, percent: u64) -> bool {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(salt) % 100 < percent
}

/// 为每次坐稳入睡随机抖动等待时长（-0.5s .. +1.5s），避免节奏千篇一律。
fn roll_jitter() -> f64 {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(7u8) % 201) as f64 / 100.0 - 0.5
}

/// 在 `0..n` 中随机挑选索引。
fn roll_usize(salt: u8, n: usize) -> usize {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(salt) as usize) % n
}

/// 在 `[lo, hi]` 区间内均匀随机取一个浮点值。
fn roll_range(salt: u8, lo: f32, hi: f32) -> f32 {
    use std::hash::{BuildHasher, RandomState};
    let u = (RandomState::new().hash_one(salt) % 1001) as f32 / 1000.0;
    lo + (hi - lo) * u
}

/// 3 态随机洗牌袋：在未播过的模式里随机挑下一个，全部播完后排除当前态重新开袋。
fn next_bag_mode(cur: u8, seen: &mut u8, salt: u8) -> u8 {
    let mut pool = [0u8; 3];
    let mut len = 0;
    for m in 0..3u8 {
        if (*seen & (1 << m)) == 0 {
            pool[len] = m;
            len += 1;
        }
    }
    if len == 0 {
        *seen = 1 << cur;
        for m in 0..3u8 {
            if m != cur {
                pool[len] = m;
                len += 1;
            }
        }
    }
    let next = pool[roll_usize(salt, len)];
    *seen |= 1 << next;
    next
}
/// 逗猫棒式小幅慢晃（扭屁股蓄力扑）、深挖刨出小宝贝与青耳小黑嘿咻戳黑点/点击助威参数。
const BUTT_WIGGLE_DUR: f32 = 1.05;
const WIGGLE_POUNCE_DUR: f32 = 0.34;
const TEASE_COOLDOWN: f32 = 8.0;
const DIG_TREASURE_DUR: f32 = 2.15;
const DIG_TREASURE_COOLDOWN: f32 = 22.0;
const HEIXIU_POKE_DUR: f32 = 1.45;
const HEIXIU_POKE_COOLDOWN: f32 = 14.0;
const HEIXIU_CHEER_DUR: f32 = 0.42;
/// 追球途中花式玩耍动作时长（秒）。
const BALL_POUNCE_DUR: f32 = 0.42;
const BALL_STALK_DUR: f32 = 0.46;
const BALL_SPIN_KICK_DUR: f32 = 0.48;
const BALL_BUNNY_KICK_DUR: f32 = 0.56;
const BALL_HEAD_BOOP_DUR: f32 = 0.40;
const BALL_RALLY_PERK_DUR: f32 = 0.28;
const BALL_CRAB_FEINT_DUR: f32 = 0.54;
const BALL_JUGGLE_TAP_DUR: f32 = 0.56;
const BALL_BACK_HEEL_DUR: f32 = 0.50;
const BALL_BACKFLIP_DUR: f32 = 0.54;
const BALL_WALL_DRIFT_DUR: f32 = 0.32;
const BALL_WATCH_ZIP_DUR: f32 = 0.34;
const BALL_HEIXIU_ASSIST_DUR: f32 = 0.56;
const BALL_HEIXIU_DOUBLE_DUR: f32 = 0.58;
const BALL_TAIL_WHIP_DUR: f32 = 0.46;
const HEIXIU_SWAP_DUR: f32 = 0.92;
const HEIXIU_SWAP_AT: f32 = 0.36;
const HEIXIU_SWAP_COOLDOWN: f32 = 7.0;
const SPATIAL_BLINK_DUR: f32 = 1.04;
const SPATIAL_BLINK_AT: f32 = 0.42;
const SPATIAL_BLINK_COOLDOWN: f32 = 12.0;
const DEVICE_ALERT_DUR: f32 = 1.35;
const FETCH_CELEBRATE_DUR: f32 = 0.55;
const POWER_PERK_DUR: f32 = 0.85;
const SULK_BACK_DUR: f32 = 2.6;
const CARRY_TOSS_DUR: f32 = 0.72;
const FULLSCREEN_IDLE_SECS: f64 = 2.5;
const PAW_POKE_DUR: f32 = 1.65;
const PAW_POKE_COOLDOWN: f32 = 16.0;
const WALL_KICK_DUR: f32 = 0.44;
const WALL_KICK_COOLDOWN: f32 = 1.6;
const DROP_LEAP_DUR: f32 = 0.52;
const DROP_LEAP_COOLDOWN: f32 = 3.2;

/// 追球互动期间的专属花式动作（彼此互斥，避免与挥爪或步态重叠打架）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FetchTrick {
    /// 起跳双爪扑拍
    Pounce,
    /// 中距刹停压身摇屁股小伏击
    Stalk,
    /// 原地轻跃 360° 旋风甩尾回旋踢（dir = ±1.0）
    SpinKick { dir: f32 },
    /// 真实猫咪招牌：侧身抱球后腿交替连蹬（side = ±1.0）
    BunnyKick { side: f32 },
    /// 先低头铲蓄力再猛然昂头顶球挑射
    HeadBoop,
    /// 玩家迎球回踢时的原地惊喜小蹦接招
    RallyPerk,
    /// 弓背螃蟹步侧跳虚晃后再顺势抽射（side = ±1.0）
    CrabFeint { side: f32 },
    /// 原地左右前爪轻垫三连拍后发力抽飞
    JuggleTap,
    /// 转身背对球翘臀双后腿驴踢妙传（side = ±1.0）
    BackHeel { side: f32 },
    /// 凌空 360° 后空翻倒挂抽射
    BackflipKick,
    /// 球撞墙反弹时的压低前肩急刹甩尾漂移（side = ±1.0）
    WallReboundDrift { side: f32 },
    /// 玩家回踢时交替触发的转头紧盯飞球反应（side = ±1.0）
    WatchZip { side: f32 },
    /// 青耳小黑专属：嘿咻先垫球、小黑随后扑上抽射
    HeixiuAssist,
    /// 青耳小黑专属：两颗嘿咻左右夹击双拍毛线球，小黑腾空穿心抽射
    HeixiuDoubleTeam,
    /// 青耳小黑专属：尾巴弹性拉长至 1.95× 像墨鞭一样回旋抽飞毛线球
    TailWhip { side: f32 },
}

impl FetchTrick {
    /// 返回该花式动作的完整持续时长（秒）。
    fn duration(self) -> f32 {
        match self {
            Self::Pounce => BALL_POUNCE_DUR,
            Self::Stalk => BALL_STALK_DUR,
            Self::SpinKick { .. } => BALL_SPIN_KICK_DUR,
            Self::BunnyKick { .. } => BALL_BUNNY_KICK_DUR,
            Self::HeadBoop => BALL_HEAD_BOOP_DUR,
            Self::RallyPerk => BALL_RALLY_PERK_DUR,
            Self::CrabFeint { .. } => BALL_CRAB_FEINT_DUR,
            Self::JuggleTap => BALL_JUGGLE_TAP_DUR,
            Self::BackHeel { .. } => BALL_BACK_HEEL_DUR,
            Self::BackflipKick => BALL_BACKFLIP_DUR,
            Self::WallReboundDrift { .. } => BALL_WALL_DRIFT_DUR,
            Self::WatchZip { .. } => BALL_WATCH_ZIP_DUR,
            Self::HeixiuAssist => BALL_HEIXIU_ASSIST_DUR,
            Self::HeixiuDoubleTeam => BALL_HEIXIU_DOUBLE_DUR,
            Self::TailWhip { .. } => BALL_TAIL_WHIP_DUR,
        }
    }

    /// @return 是否为与毛线球直接接触的拍踢动作（期间锁定避让偏移防止横向推扯）
    fn is_contact(self) -> bool {
        matches!(
            self,
            Self::Pounce
                | Self::SpinKick { .. }
                | Self::BunnyKick { .. }
                | Self::HeadBoop
                | Self::CrabFeint { .. }
                | Self::JuggleTap
                | Self::BackHeel { .. }
                | Self::BackflipKick
                | Self::HeixiuAssist
                | Self::HeixiuDoubleTeam
                | Self::TailWhip { .. }
        )
    }
}

/// 托盘分别控制六种行为，关闭后仍保留原有的追赶和输入响应。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TimePeriod {
    /// 清晨（05:00–10:00）：首次睡醒伸完懒腰后轻轻“喵”一声打招呼。
    Morning,
    /// 午后（13:00–15:00）：更易揣手犯困，睡眠时偶发轻柔小翻身。
    Afternoon,
    /// 常规白天与傍晚。
    #[default]
    Normal,
    /// 深夜（23:00–05:00）：更快犯困趴下并在睡眠时浮现小弯月。
    Night,
}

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
    /// 平滑后的滚轮刨坑猛烈程度（0..=1），随滚轮速度升高并驱动更多土星子。
    intensity: f32,
    /// 在猫身后慢慢累计堆起的小土堆体积，持续滚轮时增长，走开或睡下后清除。
    mound: f32,
    /// 身后小土堆的显示权重（0..=1）。
    mound_alpha: f32,
    /// 一旦走开或睡下就锁存淡出，避免停到新位置后旧土堆又突然复现。
    mound_leaving: bool,
    /// 飞溅到猫毛上的土星子附着度（0..=1），抖毛或奔跑时迅速抖落。
    dirt_coat: f32,
    /// 猫毛上小星子的闪烁时钟（秒）。
    coat_clock: f32,
    /// 睡着时收到滚轮仅做一次极轻的耳尖颤动，不吵醒猫咪。
    sleep_ear: f32,
}

impl ScrollReact {
    /// @return 当前是否存在需要平滑刷新的滚轮跟随或刨坑动画
    pub fn active(&self) -> bool {
        self.weight > 0.015 || self.paw_weight > 0.015
    }

    /// @return 当前平滑后的滚轮刨坑强度（0..=1）
    pub fn dig_intensity(&self) -> f32 {
        self.intensity
    }

    /// @return 猫身后小土堆的体积与透明度
    pub fn dig_mound(&self) -> Option<(f32, f32)> {
        (self.mound > 0.01 && self.mound_alpha > 0.02)
            .then_some((self.mound, smooth(self.mound_alpha)))
    }

    /// @return 溅在猫身上的土星子附着度与闪烁时钟
    pub fn dig_coat(&self) -> Option<(f32, f32)> {
        (self.dirt_coat > 0.02).then_some((smooth(self.dirt_coat), self.coat_clock))
    }

    /// @return 当前猫毛上附着的土星子程度（0..=1），用于触发停滚后的自动抖毛
    pub fn dirt_coat_level(&self) -> f32 {
        self.dirt_coat
    }

    /// 打喷嚏瞬间将沾在猫毛上的土星子快速震散。
    pub fn blast_dirt(&mut self, dt: f32) {
        self.dirt_coat = (self.dirt_coat - dt * 3.8).max(0.);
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

    /// 推进滚轮反应衰减、前爪划动相位、身后土堆累计以及溅毛土星子留存。
    /// @param dt 本帧间隔（秒）
    /// @param awake_allowed 当前状态是否允许叠加清醒滚轮动作
    /// @param paw_allowed 当前状态是否允许抬起前爪刨坑（特殊光标互动中禁用避免动作打架）
    /// @param stationary 当前猫是否静止停留在原地（决定土堆是否保留）
    /// @param pointer_slid 指针是否发生明显滑动（滑走即清掉旧土堆，下次滚轮重新堆）
    /// @param shaking_off 当前是否正在抖毛或奔跑（加速抖落毛上的土星子）
    pub fn update(
        &mut self,
        dt: f32,
        awake_allowed: bool,
        paw_allowed: bool,
        stationary: bool,
        pointer_slid: bool,
        shaking_off: bool,
    ) {
        self.sleep_ear = (self.sleep_ear - dt / 0.35).max(0.);
        let mut digging = false;
        if !awake_allowed {
            let decay = (-dt / 0.08).exp();
            self.weight *= decay;
            self.paw_weight *= decay;
            self.energy *= decay;
            self.intensity *= decay;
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
            if self.intensity < 0.005 {
                self.intensity = 0.;
            }
        } else {
            let energy_tau = if stationary { 0.35 } else { 0.08 };
            self.energy *= (-dt / energy_tau).exp();
            if self.energy < 0.02 {
                self.energy = 0.;
            }
            let target_intensity = if self.energy > 0.05 {
                (0.24 + 0.76 * ((self.energy - 0.5).max(0.) / 6.5).min(1.0)).clamp(0., 1.)
            } else {
                0.
            };
            let itau = if target_intensity > self.intensity {
                0.055
            } else {
                0.24
            };
            self.intensity += (target_intensity - self.intensity) * (1. - (-dt / itau).exp());
            if self.intensity < 0.005 {
                self.intensity = 0.;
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
                self.paw_phase += dt * (11.5 + 17.5 * self.intensity) * dir;
            }
            digging = paw_allowed && stationary && !pointer_slid && self.paw_weight > 0.15;
        }
        // 身后小土堆与口水潭同逻辑：原地持续滚动不封顶地堆积，滑动或离开后迅速清零，下次滚轮重新堆。
        if digging {
            if self.mound_leaving {
                self.mound = 0.;
                self.mound_alpha = 0.;
                self.mound_leaving = false;
            }
            self.mound += dt * (0.35 + 1.25 * self.intensity);
            self.mound_alpha += (1.0 - self.mound_alpha) * (1. - (-dt / 0.14).exp());
            self.dirt_coat = (self.dirt_coat + dt * (0.42 + 1.05 * self.intensity)).min(1.0);
        } else {
            if (!stationary || pointer_slid) && self.mound > 0.01 {
                self.mound_leaving = true;
            }
            if self.mound_leaving {
                self.mound_alpha *= (-dt / 0.06).exp();
                self.mound = (self.mound - dt * (2.0 + self.mound * 5.0)).max(0.);
                if self.mound_alpha < 0.01 || self.mound < 0.01 {
                    self.mound_alpha = 0.;
                    self.mound = 0.;
                    self.mound_leaving = false;
                }
            } else if stationary && self.mound > 0.01 {
                self.mound_alpha += (1.0 - self.mound_alpha) * (1. - (-dt / 0.14).exp());
            }
            let coat_tau = if shaking_off { 0.14 } else { 2.8 };
            self.dirt_coat *= (-dt / coat_tau).exp();
            if self.dirt_coat < 0.008 {
                self.dirt_coat = 0.;
            }
        }
        if self.dirt_coat > 0.01 {
            self.coat_clock += dt;
        } else {
            self.coat_clock = 0.;
        }
    }

    /// 将滚轮眼神点头、随速度加剧的刨坑动作或睡梦轻颤耳叠加到局部骨架。
    /// @param frame 本帧局部骨架副本
    /// @param clip 当前底层动作
    /// @param speed 当前移动速度，高速跑动时自动收起刨坑动作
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
        // 1. 抬头/低头眼神跟随：刨坑期间略微收敛抬头幅度，让视线聚焦在身前土坑。
        let dig_blend = 1. - 0.55 * smooth(self.paw_weight);
        let w = smooth(self.weight) * gaze_scale.clamp(0., 1.) * dig_blend;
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

        // 2. 随滚轮速度加剧的刨坑动作：俯身低头翘臀、前爪高速刨拉，不改动 root 高度防止整体上下抖动。
        let pw = smooth(self.paw_weight) * (1. - smooth((speed - 35.) / 80.));
        if pw > 0.01 {
            let inten = self.intensity;
            for i in 0..2 {
                let (s, c) = (self.paw_phase + if i == 0 { 0. } else { PI }).sin_cos();
                let lift = 0.5 + 0.5 * s;
                frame.paws[i].1 += (3.0 + (12.0 + 9.0 * inten) * lift) * pw;
                frame.paws[i].2 += (12.0 + (7.0 + 4.5 * inten) * c) * pw;
                frame.curl[i] = frame.curl[i].max((0.40 + 0.48 * (1. - lift)) * pw);
            }
            frame.pelvis.1 +=
                (4.5 + 5.5 * inten + (1.2 + 2.0 * inten) * (self.paw_phase * 0.5).sin()) * pw;
            frame.chest.1 -= (4.0 + 4.5 * inten) * pw;
            frame.chest.2 += (4.5 + 3.5 * inten) * pw;
            frame.chest_roll += (0.12 + 0.16 * inten) * self.paw_phase.sin() * pw;
            frame.head.1 -= (3.5 + 4.0 * inten) * pw;
            frame.head.2 += (5.5 + 3.0 * inten) * pw;
            frame.angles.1 += (0.28 + 0.18 * inten) * pw;
            frame.face[4] = (frame.face[4] - (0.45 + 0.30 * inten) * pw).clamp(-1., 1.);
            frame.pupil = frame.pupil.max((0.78 + 0.22 * inten) * pw);
            frame.ears[0] += (0.20 + 0.14 * inten) * pw;
            frame.ears[2] += (0.20 + 0.14 * inten) * pw;
            frame.tail[0] += (0.25 + 0.30 * inten) * pw;
            frame.tail[3] += (0.45 + 0.48 * inten) * self.paw_phase.cos() * pw;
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

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum EdgeKind {
    #[default]
    None,
    Left,
    Right,
    Top,
    Bottom,
}

struct EdgePerch {
    /// 当前贴靠的屏幕边缘类型。
    kind: EdgeKind,
    /// 扒边/趴任务栏姿态的混合权重，范围 [0, 1]。
    weight: f32,
    /// 边缘张望与摇尾的连续局部时钟（秒）。
    clock: f32,
    /// 下一次随机蹭边或底边抬头的等待计时与本轮随机间隔（秒）。
    action_wait: f32,
    action_gap: f32,
    /// 当前蹭边/抬头动作的已播秒数。
    action_prog: Option<f32>,
}

impl Default for EdgePerch {
    fn default() -> Self {
        Self {
            kind: EdgeKind::None,
            weight: 0.,
            clock: 0.,
            action_wait: 0.,
            action_gap: 2.4,
            action_prog: None,
        }
    }
}

impl EdgePerch {
    /// @return 过渡阶段返回 true 以保满帧，稳态允许降帧至 30 FPS
    fn transitioning(&self) -> bool {
        self.weight > 0.02 && self.weight < 0.98
    }

    /// 推进边缘贴靠目标判定与权重平滑过渡。
    fn update(&mut self, dt: f32, target: EdgeKind) {
        if target != EdgeKind::None {
            if self.kind != target && self.weight > 0.05 {
                self.weight *= (-dt / 0.10).exp();
            } else {
                if self.kind != target {
                    self.action_wait = 0.;
                    self.action_gap = 2.4;
                    self.action_prog = None;
                }
                self.kind = target;
                self.weight += (1. - self.weight) * (1. - (-dt / 0.22).exp());
            }
        } else {
            self.weight *= (-dt / 0.12).exp();
            if self.weight < 0.005 {
                *self = Self::default();
            }
        }
        if self.weight > 0.01 {
            self.clock += dt;
            if matches!(self.kind, EdgeKind::Bottom | EdgeKind::Left | EdgeKind::Right) {
                let dur = if self.kind == EdgeKind::Bottom {
                    1.10
                } else {
                    1.25
                };
                if let Some(el) = &mut self.action_prog {
                    *el += dt;
                    if *el >= dur {
                        self.action_prog = None;
                        self.action_wait = 0.;
                        self.action_gap = roll_range(59, 2.6, 5.6);
                    }
                } else {
                    self.action_wait += dt;
                    if self.action_wait >= self.action_gap {
                        self.action_prog = Some(0.);
                    }
                }
            }
        }
    }

    /// 将扒屏幕边探头或趴任务栏发呆姿态叠加到局部骨架副本。
    fn apply(&self, frame: &mut Frame) {
        let w = smooth(self.weight);
        if w <= 0.01 {
            return;
        }
        let t = self.clock;
        match self.kind {
            EdgeKind::Bottom => {
                // 趴在任务栏边缘发呆：压低胸头、双爪平搭前方、轻眯眼慢摇尾，随机间隔好奇抬头轻探。
                let peek = self
                    .action_prog
                    .map_or(0., |el| (PI * (el / 1.10).clamp(0., 1.)).sin().powi(2));
                frame.chest.1 -= 6.5 * w;
                frame.chest.2 += 4.5 * w;
                frame.head.1 += (-7.0 + 3.2 * peek) * w;
                frame.head.2 += 6.5 * w;
                frame.angles.1 += (0.16 - 0.26 * peek) * w;
                frame.angles.0 += 0.10 * (t * 0.9).sin() * w;
                for i in 0..2 {
                    frame.paws[i].1 += 3.5 * w;
                    frame.paws[i].2 += 12.0 * w;
                    frame.curl[i] = frame.curl[i].max(0.28 * w);
                }
                for i in [0, 2] {
                    frame.ears[i] += 0.20 * peek * w;
                }
                frame.face[0] *= 1. - 0.35 * (1. - peek) * w;
                frame.tail[2] += 0.18 * (t * 1.4).sin() * w;
                frame.tail[3] += 0.28 * (t * 1.4).cos() * w;
            }
            EdgeKind::Left | EdgeKind::Right => {
                // 扒在屏幕左右边缘往外探头张望：双前爪搭起高抬、歪头竖耳，随机间隔轻蹭屏边。
                let side = if self.kind == EdgeKind::Left {
                    -1.0_f32
                } else {
                    1.0
                };
                let rub = self
                    .action_prog
                    .map_or(0., |el| (PI * (el / 1.25).clamp(0., 1.)).sin().powi(2));
                for i in 0..2 {
                    frame.paws[i].1 += (15.0 + 1.4 * (t * 2.2 + i as f32).sin()) * w;
                    frame.paws[i].2 += 12.5 * w;
                    frame.curl[i] = frame.curl[i].max(0.45 * w);
                }
                frame.chest.2 += 4.5 * w;
                frame.head.0 += side * 4.5 * rub * w;
                frame.head.2 += 5.0 * w;
                frame.angles.0 += side * (0.34 + 0.08 * (t * 1.3).sin()) * w;
                frame.angles.2 += side * (-0.14 + 0.24 * rub) * w;
                frame.face[1] = frame.face[1].max(0.65 * rub * w);
                frame.face[3] = (frame.face[3] + side * 0.55 * w).clamp(-1., 1.);
                for i in [0, 2] {
                    frame.ears[i] += 0.24 * w;
                }
                frame.tail[3] += 0.26 * (t * 1.8).sin() * w;
            }
            EdgeKind::Top => {
                // 扒在屏幕顶边往下张望：压低前胸、前爪扣沿、低头垂眼并慢晃尾巴。
                frame.chest.1 -= 4.0 * w;
                frame.chest.2 += 5.5 * w;
                frame.head.1 -= 4.2 * w;
                frame.head.2 += 6.0 * w;
                frame.angles.1 += 0.34 * w;
                frame.angles.0 += 0.16 * (t * 0.95).sin() * w;
                frame.face[4] = (frame.face[4] - 0.55 * w).clamp(-1., 1.);
                for i in 0..2 {
                    frame.paws[i].1 += 3.0 * w;
                    frame.paws[i].2 += 11.5 * w;
                    frame.curl[i] = frame.curl[i].max(0.42 * w);
                }
                for i in [0, 2] {
                    frame.ears[i] += 0.18 * w;
                }
                frame.tail[0] -= 0.26 * w;
                frame.tail[3] += 0.34 * (t * 1.5).sin() * w;
            }
            EdgeKind::None => {}
        }
    }
}

pub struct Cat {
    pub chase: Chase,
    /// 锁屏有专属捂眼坐姿，停稳后仍随时准备追逐。
    lock_mode: bool,
    /// 桌面限定的小动作共享一段表演时间，避免多个动作同时抢占前爪。
    play: play::Play,
    /// 当前启用的动画和交互，修改后下一帧生效。
    pub behaviors: Behaviors,
    /// 猫的显示强度，保持为 1，不再做半透明发虚。
    pub opacity: f32,
    /// 局部姿态、捕猎、待机和彩蛋动作各自拥有独立的时钟。
    details: Details,
    hunt: Hunt,
    rest: Rest,
    easter: Easter,
    /// 当前悬停光标形态及对应的活态骨架互动器。
    cursor_shape: CursorShape,
    clearance_sync: bool,
    /// 猫相对指针的当前所在方向（单位向量）与点击前留白长度，退让时沿来路原侧退回不换边。
    side_dir: (f32, f32),
    side_len: f32,
    interact: Interact,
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
    /// 屏幕边缘扒边探头或趴任务栏发呆动作器。
    edge_perch: EdgePerch,
    /// 空白处快速连点触发的“左右喵喵拳”计数、窗口与持续计时。
    combo_count: u8,
    combo_timer: f32,
    flurry: f32,
    flurry_phase: f32,
    /// 音频正在播放时坐姿踩点晃脑的状态、权重与相位时钟。
    audio_playing: bool,
    vibe_weight: f32,
    vibe_clock: f32,
    /// 深夜陪伴模式：更快犯困趴下并在睡眠时浮现小弯月。
    night_mode: bool,
    /// 当前本机时段（清晨打招呼 / 午后犯懒小翻身 / 深夜弯月）。
    time_period: TimePeriod,
    /// 清晨是否已完成首次睡醒“喵”一声打招呼。
    morning_greeted: bool,
    /// 睡醒伸懒腰结束后是否补一声清晨招呼喵。
    post_stretch_greet: bool,
    /// 午后睡眠轻柔小翻身时钟（秒）。
    afternoon_roll_clock: f32,
    /// 深睡已持续秒数及当前鼻涕泡归一化大小（0..=1）。
    sleep_elapsed: f32,
    sleep_bubble_size: f32,
    /// 猛醒时鼻涕泡“啵”破裂状态：Some((大小, 已播秒数))。
    bubble_pop: Option<(f32, f32)>,
    /// 高速奔跑方向缓存与 180° 急折返甩尾漂移状态。
    travel_dir: (f32, f32),
    drift: f32,
    drift_side: f32,
    drift_cooldown: f32,
    /// 一键静音飞机耳与取消静音竖耳状态。
    muted: bool,
    mute_ears: f32,
    mute_tilt: f32,
    unmute_perk: f32,
    /// 青耳小黑皮肤状态：加长尾巴、“嘿咻”尾巴分身与腾空小翅膀。
    xiaohei: bool,
    heixiu_clock: f32,
    heixiu_weight: [f32; 2],
    heixiu_pos: [(f32, f32); 2],
    wing_alpha: f32,
    wing_phase: f32,
    /// 青耳小黑空间能力环状态与闲置嘿咻互动模式（0=常规蹦跳, 1=叠罗汉, 2=绕圈追逐）。
    space_ring: Option<(f32, f32)>,
    space_ring_cooldown: f32,
    heixiu_idle_mode: u8,
    heixiu_idle_timer: f32,
    heixiu_idle_dur: f32,
    heixiu_idle_seen: u8,
    /// 久别重逢迎驾、桌面通知提醒与整点轻报时状态。
    reunion_pending: bool,
    reunion: f32,
    notify_alert: f32,
    chime_pending: Option<u8>,
    chime_timer: f32,
    chime_hour: u8,
    /// 睡前踩窝转半圈状态与全速奔跑舒展权重。
    nestle_armed: bool,
    nestle_circle: f32,
    nestle_dir: f32,
    sprint_weight: f32,
    /// 睡前打大哈欠、跳跃落地缓冲、跑后喘息平复与熟睡浅扰动状态。
    yawn_timer: f32,
    yawn_cooldown: f32,
    yawn_armed: bool,
    sleep_jitter: f64,
    landing_squash: f32,
    landing_strength: f32,
    sprint_stamina: f32,
    post_sprint: f32,
    post_sprint_intensity: f32,
    sleep_stir: f32,
    sleep_stir_ear: usize,
    /// 逗猫棒式小幅慢晃触发的扭屁股蓄力与短扑状态。
    tease_anchor: (f32, f32),
    tease_extreme: (f32, f32),
    tease_start: f64,
    tease_dir: f32,
    tease_flips: u8,
    tease_last_flip: f64,
    tease_cooldown: f32,
    butt_wiggle: f32,
    butt_wiggle_still: f32,
    butt_wiggle_pounce: f32,
    wiggle_target: (f32, f32),
    /// 滚轮深挖刨出的小宝贝彩蛋状态：`(已播秒数, 是否为青耳小黑灵珠)`。
    dig_treasure: Option<(f32, bool)>,
    dig_treasure_cooldown: f32,
    /// 左键长按未拖动时的屏息盯梢状态。
    left_down: bool,
    hold_stare_time: f32,
    hold_stare_weight: f32,
    /// 慢速绕圈时先转头、身子慢半拍跟转的显示朝向。
    orbit_body_yaw: Option<f32>,
    orbit_catching_up: bool,
    /// 青耳小黑嘿咻偷戳静止黑点与点击助威状态。
    heixiu_poke: Option<(f32, f32, f32, bool)>,
    heixiu_poke_armed: bool,
    heixiu_poke_cooldown: f32,
    heixiu_cheer: f32,
    droplet_booped: bool,
    /// 青耳小黑原著招牌空间互换状态：`(分身编号, 已播秒数, 是否已换位, 换位前小黑世界坐标)`。
    heixiu_swap: Option<(usize, f32, bool, (f32, f32))>,
    heixiu_swap_cooldown: f32,
    #[cfg(test)]
    pub heixiu_swap_force: bool,
    /// 青耳小黑超远甩鼠空间闪现状态：`(已播秒数, 是否已传送)` 与冷却。
    spatial_blink: Option<(f32, bool)>,
    spatial_blink_cooldown: f32,
    #[cfg(test)]
    spatial_blink_force: bool,
    /// 拖动窗口（Move + 左键拖动）时双前爪帮忙推窗口的权重、节拍与松手甩尾庆祝。
    push_help_weight: f32,
    push_help_phase: f32,
    push_release_flick: f32,
    /// 音频输出设备/端口切换时的警觉探新声倒计时（秒）。
    device_alert: f32,
    /// 插上主电源瞬间的充能振奋倒计时与低电量犯困标志。
    power_perk: f32,
    low_battery: bool,
    /// 吵醒或惹生气后的背影生闷气状态、拍尾时钟、哄猫计数与待触发标记。
    sulk_back: f32,
    sulk_clock: f32,
    sulk_coax: f32,
    pending_sulk: bool,
    #[cfg(test)]
    pub sulk_force: bool,
    /// 全屏看视频/演示状态与静止后懂事退守的屏幕底角坐标。
    fullscreen: bool,
    fullscreen_retreat: Option<(f32, f32)>,
    /// 发呆伸爪偷戳静止黑点小恶作剧：`(已播秒数, 方向 ±1, 是否已轻弹光标)`。
    paw_poke: Option<(f32, f32, bool)>,
    paw_poke_armed: bool,
    paw_poke_cooldown: f32,
    #[cfg(test)]
    pub paw_poke_force: bool,
    /// 左右屏边蹬墙折返跑酷状态、墙边方向（-1 左 / +1 右）与冷却。
    wall_kick: f32,
    wall_kick_side: f32,
    wall_kick_cooldown: f32,
    /// 从高处向下急追时的轻盈纵跃扑落倒计时与冷却。
    drop_leap: f32,
    drop_leap_cooldown: f32,
    #[cfg(test)]
    pub drop_leap_force: bool,
    /// 青耳小黑长尾巴原著动作时钟与待机 3 态平滑混合权重（盘爪 / 空中 S 曲线 / 节拍轻敲）。
    xiaohei_tail_clock: f32,
    xiaohei_tail_mode: u8,
    xiaohei_tail_timer: f32,
    xiaohei_tail_dur: f32,
    xiaohei_tail_seen: u8,
    xiaohei_tail_mix: [f32; 3],
    xiaohei_tail_cur: [f32; 7],
    xiaohei_tail_weight: f32,
    xiaohei_tail_phase: f32,
    xiaohei_tail_side: f32,
    /// 左键划词/框选期间的实时选区矩形 `(x0, y0, x1, y1)`、锁定外侧方向及观望姿态权重。
    selection: Option<(f32, f32, f32, f32)>,
    selection_side: Option<u8>,
    selection_weight: f32,
    /// 追球玩耍途中的当前互斥花式动作与剩余时长、伏击冷却及送达庆祝计时。
    fetch_trick: Option<(FetchTrick, f32)>,
    ball_stalk_cooldown: f32,
    fetch_celebrate: f32,
    /// 揣手手（面包猫）的混合权重与局部摆动时钟。
    loaf_weight: f32,
    loaf_clock: f32,
    /// 波浪抖毛（甩身子）的剩余时长与冷却时间。
    shake_fur: f32,
    shake_cooldown: f32,
    /// 突然甩鼠标原地弹吓的剩余时长与冷却时间。
    startle: f32,
    startle_cooldown: f32,
    /// 切换特殊形态歪头冒问号的剩余时长、偏头方向与冷却时间。
    curious: f32,
    curious_side: f32,
    curious_cooldown: f32,
    /// 短时间窗甩鼠弹吓监测状态（适配 240Hz/1000Hz 高回报率鼠标）。
    flick_armed: bool,
    flick_origin: (f32, f32),
    flick_started: Option<f64>,
    /// 走跑途中切到 Wait/Resize/Move 时挂起，停稳后再补歪头问号。
    pending_curious: bool,
    /// 刨坑沾满土星子停下后准备自动抖毛的计时器。
    post_dig_shake: f32,
    /// 被突然甩鼠弹吓后追上停稳时的歪头问号等待窗。
    post_startle_curious: f32,
    /// 记录上一阶段是否在听歌晃脑，用于音乐突然暂停时触发歪头问号。
    was_vibing: bool,
    /// 玩闹收尾或流完口水移开后的短暂满足舔嘴回味（秒）。
    afterglow_lick: f32,
    /// 奔跑急停斜刹时的脚边扬尘剩余时长（秒）。
    brake_dust: f32,
    /// 上一帧的底层动作，用于检测 Run -> Idle 急停扬尘。
    prev_clip: Clip,
    /// 睡醒招牌伸大懒腰剩余秒数。
    cat_stretch: f32,
    /// 伸大懒腰自然完成后是否衔接波浪抖毛。
    post_stretch_shake: bool,
    /// 踩过口水潭后待留下的湿梅花脚印步数（不设上限）。
    wet_paws: u32,
    /// 刨完土堆后待留下的淡土梅花脚印步数（不设上限）。
    dirt_paws: u32,
    /// 上一枚脚印的世界逻辑坐标，用于按步幅落印。
    last_print_pos: Option<(f32, f32)>,
    /// 下一枚脚印的左右侧符号（+1 / -1）。
    print_side: f32,
    /// 当前留在地面渐淡的脚印列表：(wx, wy, yaw, age, kind)，按最旧到最新排列。
    paw_trail: Vec<(f32, f32, f32, f32, PawPrintKind)>,
    /// 沾灰打喷嚏并抹鼻子剩余秒数。
    sneeze_timer: f32,
    /// 刨坑停滚后的清理动作（None=随机抖毛/打喷嚏，Some=测试指定）。
    post_dig_next: Option<bool>,
    /// 打字节拍监工的当前活跃度（0..=1）。
    typing_energy: f32,
    /// 随敲击推进的节拍相位。
    typing_phase: f32,
    /// 本轮连续打字累计秒数（超过 12s 停手触发轻叹气）。
    typing_streak: f32,
    /// 距上次敲击的间隔秒数。
    typing_gap: f32,
    /// 高强度打字停手后的舒缓叹气剩余秒数。
    typing_sigh: f32,
    /// 连续打字超过 6s 后趴桌监工权重与停手虚拍两下剩余秒数。
    typing_desk_weight: f32,
    typing_pat: f32,
    #[cfg(test)]
    typing_pat_force: bool,
    /// 深夜（23:00–05:00）更快犯困并浮现弯月；清晨（05:00–10:00）首次醒来喵打招呼；午后更易揣手翻身。
    carry_toss: f32,
    prev_yaw: f32,
    turn_rate: f32,
    /// 复制后嘴边叼小纸条剩余秒数。
    carry_note: f32,
    /// 小纸条轻颤相位时钟（秒）。
    carry_clock: f32,
    /// 连续操作电脑累计秒数（满 45 分钟挂起久坐提醒）。
    active_work_secs: f32,
    /// 距上次电脑操作的空闲秒数（满 3 分钟清零久坐累计）。
    work_idle_gap: f32,
    /// 是否已到达久坐提醒阈值，等待下一个空闲停顿展示小茶杯。
    break_pending: bool,
    /// 久坐小茶杯提醒剩余秒数。
    break_remind: f32,
    /// 小茶杯热气动画时钟（秒）。
    break_clock: f32,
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
            lock_mode: false,
            play: play::Play::default(),
            behaviors: Behaviors::default(),
            opacity: 1.,
            details: Details::default(),
            hunt: Hunt::default(),
            rest: Rest::default(),
            easter: Easter::default(),
            cursor_shape: CursorShape::Default,
            clearance_sync: false,
            side_dir: (base_clearance.0 / base_len, base_clearance.1 / base_len),
            side_len: 0.,
            interact: Interact::default(),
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
            edge_perch: EdgePerch::default(),
            combo_count: 0,
            combo_timer: 0.,
            flurry: 0.,
            flurry_phase: 0.,
            audio_playing: false,
            vibe_weight: 0.,
            vibe_clock: 0.,
            night_mode: false,
            time_period: TimePeriod::Normal,
            morning_greeted: false,
            post_stretch_greet: false,
            afternoon_roll_clock: 0.,
            sleep_elapsed: 0.,
            sleep_bubble_size: 0.,
            bubble_pop: None,
            travel_dir: (0., 0.),
            drift: 0.,
            drift_side: 1.,
            drift_cooldown: 0.,
            muted: false,
            mute_ears: 0.,
            mute_tilt: 0.,
            unmute_perk: 0.,
            xiaohei: false,
            heixiu_clock: 0.,
            heixiu_weight: [0.; 2],
            heixiu_pos: [(0., 0.); 2],
            wing_alpha: 0.,
            wing_phase: 0.,
            space_ring: None,
            space_ring_cooldown: 0.,
            heixiu_idle_mode: 0,
            heixiu_idle_timer: 0.,
            heixiu_idle_dur: 3.6,
            heixiu_idle_seen: 1,
            reunion_pending: false,
            reunion: 0.,
            notify_alert: 0.,
            chime_pending: None,
            chime_timer: 0.,
            chime_hour: 12,
            nestle_armed: false,
            nestle_circle: 0.,
            nestle_dir: 1.,
            sprint_weight: 0.,
            yawn_timer: 0.,
            yawn_cooldown: 0.,
            yawn_armed: false,
            sleep_jitter: 0.,
            landing_squash: 0.,
            landing_strength: 0.,
            sprint_stamina: 0.,
            post_sprint: 0.,
            post_sprint_intensity: 0.,
            sleep_stir: 0.,
            sleep_stir_ear: 0,
            tease_anchor: (x, y),
            tease_extreme: (x, y),
            tease_start: 0.,
            tease_dir: 0.,
            tease_flips: 0,
            tease_last_flip: f64::NEG_INFINITY,
            tease_cooldown: 0.,
            butt_wiggle: 0.,
            butt_wiggle_still: 0.,
            butt_wiggle_pounce: 0.,
            wiggle_target: (x, y),
            dig_treasure: None,
            dig_treasure_cooldown: 0.,
            left_down: false,
            hold_stare_time: 0.,
            hold_stare_weight: 0.,
            orbit_body_yaw: None,
            orbit_catching_up: false,
            heixiu_poke: None,
            heixiu_poke_armed: true,
            heixiu_poke_cooldown: 0.,
            heixiu_cheer: 0.,
            droplet_booped: false,
            heixiu_swap: None,
            heixiu_swap_cooldown: 0.,
            #[cfg(test)]
            heixiu_swap_force: false,
            spatial_blink: None,
            spatial_blink_cooldown: 0.,
            #[cfg(test)]
            spatial_blink_force: false,
            push_help_weight: 0.,
            push_help_phase: 0.,
            push_release_flick: 0.,
            device_alert: 0.,
            power_perk: 0.,
            low_battery: false,
            sulk_back: 0.,
            sulk_clock: 0.,
            sulk_coax: 0.,
            pending_sulk: false,
            #[cfg(test)]
            sulk_force: false,
            fullscreen: false,
            fullscreen_retreat: None,
            paw_poke: None,
            paw_poke_armed: false,
            paw_poke_cooldown: 0.,
            #[cfg(test)]
            paw_poke_force: false,
            wall_kick: 0.,
            wall_kick_side: 1.,
            wall_kick_cooldown: 0.,
            drop_leap: 0.,
            drop_leap_cooldown: 0.,
            #[cfg(test)]
            drop_leap_force: false,
            xiaohei_tail_clock: 0.,
            xiaohei_tail_mode: 0,
            xiaohei_tail_timer: 0.,
            xiaohei_tail_dur: 5.5,
            xiaohei_tail_seen: 1,
            xiaohei_tail_mix: [1., 0., 0.],
            xiaohei_tail_cur: [0.; 7],
            xiaohei_tail_weight: 0.,
            xiaohei_tail_phase: 0.,
            xiaohei_tail_side: 1.,
            selection: None,
            selection_side: None,
            selection_weight: 0.,
            fetch_trick: None,
            ball_stalk_cooldown: 0.,
            fetch_celebrate: 0.,
            loaf_weight: 0.,
            loaf_clock: 0.,
            shake_fur: 0.,
            shake_cooldown: 0.,
            startle: 0.,
            startle_cooldown: 0.,
            curious: 0.,
            curious_side: 1.,
            curious_cooldown: 0.,
            flick_armed: false,
            flick_origin: (x, y),
            flick_started: None,
            pending_curious: false,
            post_dig_shake: 0.,
            post_startle_curious: 0.,
            was_vibing: false,
            afterglow_lick: 0.,
            brake_dust: 0.,
            prev_clip: Loading,
            cat_stretch: 0.,
            post_stretch_shake: false,
            wet_paws: 0,
            dirt_paws: 0,
            last_print_pos: None,
            print_side: 1.,
            paw_trail: Vec::with_capacity(PAW_PRINT_SLOTS),
            sneeze_timer: 0.,
            post_dig_next: None,
            typing_energy: 0.,
            typing_phase: 0.,
            typing_streak: 0.,
            typing_gap: 0.,
            typing_sigh: 0.,
            typing_desk_weight: 0.,
            typing_pat: 0.,
            #[cfg(test)]
            typing_pat_force: false,
            carry_toss: 0.,
            prev_yaw: -FRAC_PI_4,
            turn_rate: 0.,
            carry_note: 0.,
            carry_clock: 0.,
            active_work_secs: 0.,
            work_idle_gap: 0.,
            break_pending: false,
            break_remind: 0.,
            break_clock: 0.,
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

    /// 锁屏只保留追赶、转身和坐姿，避免自动飞扑、扒边和待机彩蛋打断捂眼。
    #[allow(dead_code, reason = "由单独构建的锁屏模块调用")]
    pub fn set_lock_mode(&mut self) {
        self.lock_mode = true;
        self.behaviors = Behaviors {
            details: true,
            hunt: false,
            rest: false,
            fetch: false,
            easter: false,
        };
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
            let prev = self.cursor_shape;
            self.play.clear_path();
            self.cursor_shape = shape;
            // 流完口水离开输入框时补一个短暂的舔嘴回味。
            if prev == CursorShape::Text
                && shape == CursorShape::Default
                && !self.lock_mode
                && self.interact.has_drooled()
            {
                self.afterglow_lick = 0.48;
            }
            if Interact::extra_clearance(shape) > 0. {
                self.clearance_sync = true;
            }
            if matches!(
                shape,
                CursorShape::Wait
                    | CursorShape::ResizeEW
                    | CursorShape::ResizeNS
                    | CursorShape::ResizeNWSE
                    | CursorShape::ResizeNESW
                    | CursorShape::Move
            ) && !self.lock_mode
                && !self.fetching
                && self.curious_cooldown <= 0.
            {
                if matches!(self.clip, Idle | Sit) {
                    self.curious = 1.15;
                    self.curious_side = if self.yaw >= 0. { 1. } else { -1. };
                    self.curious_cooldown = 9.0;
                    self.pending_curious = false;
                } else {
                    self.pending_curious = true;
                }
            } else {
                self.pending_curious = false;
                if shape == CursorShape::NotAllowed {
                    self.curious = 0.;
                }
            }
        }
    }

    /// 主动触发一次从头到尾的波浪抖毛动作。
    pub fn trigger_shake_fur(&mut self) {
        self.shake_fur = 0.62;
        self.shake_cooldown = 8.0;
    }

    /// 主动触发一次沾灰打喷嚏并抹鼻子动作。
    pub fn trigger_dust_sneeze(&mut self) {
        self.sneeze_timer = DUST_SNEEZE_DUR;
        self.shake_cooldown = 8.0;
    }

    /// 收到桌面通知到达事件（不读取通知内容）：转动单只雷达耳并在清醒时头顶弹出感叹号。
    pub fn desktop_notify(&mut self) {
        if self.lock_mode || matches!(self.clip, Spin | Loading) {
            return;
        }
        self.details.trigger_radar_ear();
        if self.clip != Sleep {
            self.curious = 0.;
            self.pending_curious = false;
            self.notify_alert = NOTIFY_ALERT_DUR;
        }
    }

    /// 挂起一次整点轻报时，等待清醒空闲瞬间抬头轻“喵”并展示迷你小圆钟。
    /// @param hour_24 24 小时制整点小时
    pub fn trigger_hour_chime(&mut self, hour_24: u32) {
        if self.lock_mode {
            return;
        }
        let h12 = match hour_24 % 12 {
            0 => 12,
            h => h as u8,
        };
        self.chime_pending = Some(h12);
    }

    /// 收到无键码敲击节奏脉冲：轻颤耳朵与尾尖打拍子，并刷新活跃计时。
    pub fn key_tap(&mut self) {
        if self.lock_mode {
            return;
        }
        self.work_idle_gap = 0.;
        self.break_remind = 0.;
        if self.clip == Sleep {
            return;
        }
        self.typing_energy = (self.typing_energy + 0.34).min(1.0);
        self.typing_phase += 1.35;
        self.typing_gap = 0.;
        if self.carry_note > CARRY_DROP_TAIL && self.carry_toss <= 0. {
            self.carry_toss = CARRY_TOSS_DUR;
            self.carry_note = CARRY_TOSS_DUR;
        }
    }

    /// 响应主电源插拔与低电量状态变化（仅读取 sysfs 主机电源）。
    /// @param plugged `Some(true)` 为刚插电，`Some(false)` 为刚拔电，`None` 为无插拔变化
    /// @param low_battery 系统电池是否处于低电量且未充电状态
    pub fn power_changed(&mut self, plugged: Option<bool>, low_battery: bool) {
        self.low_battery = low_battery;
        if self.lock_mode || matches!(self.clip, Spin | Sleep | Loading) {
            return;
        }
        if plugged == Some(true) {
            self.power_perk = POWER_PERK_DUR;
            self.work_idle_gap = 0.;
            self.details.trigger_radar_ear();
            if self.xiaohei {
                self.trigger_space_ring(0.40, true);
                self.heixiu_cheer = HEIXIU_CHEER_DUR;
            }
        } else if plugged == Some(false) {
            self.details.trigger_radar_ear();
            self.curious = self.curious.max(0.55);
        }
    }

    /// 更新当前活动窗口是否处于全屏状态；退出全屏时立即结束退角陪看。
    pub fn set_fullscreen(&mut self, active: bool) {
        self.fullscreen = active;
        if !active {
            self.fullscreen_retreat = None;
        }
    }

    /// 收到剪贴板变更通知（不读取剪贴板内容）：嘴边叼起一张迷你白纸条。
    pub fn clipboard_changed(&mut self) {
        if self.lock_mode {
            return;
        }
        self.work_idle_gap = 0.;
        self.break_remind = 0.;
        if matches!(self.clip, Sleep | Spin | Loading) {
            return;
        }
        self.carry_toss = 0.;
        self.carry_note = CARRY_NOTE_DUR;
    }

    /// @return 猫是否正在蹲下蓄力、尚未起跳盯住光标
    /// 更新左键按下状态，用于默认光标长按未拖动时的屏息盯梢。
    /// @param down 左键是否按下
    pub fn set_left_down(&mut self, down: bool) {
        self.left_down = down;
        if !down {
            self.hold_stare_time = 0.;
        }
    }

    /// @return 当前是否启用了青耳小黑皮肤
    pub fn is_xiaohei(&self) -> bool {
        self.xiaohei
    }

    /// 触发指定的追球花式动作（彼此互斥；接触类动作先取消单爪挥拍并切回站姿）。
    /// @param trick 要播放的追球花式动作
    pub fn play_fetch_trick(&mut self, trick: FetchTrick) {
        if !self.fetching || self.clip == Spin {
            return;
        }
        let mut chosen = trick;
        match chosen {
            FetchTrick::Stalk => {
                if self.layers.busy() || self.fetch_trick.is_some() || self.ball_stalk_cooldown > 0.
                {
                    return;
                }
                self.ball_stalk_cooldown = 3.8;
                if matches!(self.clip, Walk | Run) {
                    self.switch(Idle, 0.14);
                }
            }
            FetchTrick::WallReboundDrift { .. } => {
                if self.fetch_busy() || self.chase.speed() <= 80.0 {
                    return;
                }
                self.brake_dust = self.brake_dust.max(0.32);
            }
            FetchTrick::WatchZip { .. } => {
                if self.fetch_busy() {
                    return;
                }
                if matches!(self.clip, Walk | Run) {
                    self.switch(Idle, 0.08);
                }
            }
            FetchTrick::RallyPerk => {
                if self.fetch_busy() {
                    return;
                }
                if matches!(self.clip, Walk | Run) {
                    self.switch(Idle, 0.08);
                }
                if self.xiaohei {
                    self.heixiu_cheer = HEIXIU_CHEER_DUR;
                }
            }
            FetchTrick::HeixiuAssist | FetchTrick::HeixiuDoubleTeam | FetchTrick::TailWhip { .. } => {
                let is_double = chosen == FetchTrick::HeixiuDoubleTeam;
                if !self.xiaohei {
                    chosen = FetchTrick::Pounce;
                }
                self.heixiu_swap = None;
                self.layers.cancel_strike();
                if matches!(self.clip, Walk | Run) {
                    self.switch(Idle, 0.10);
                }
                if self.xiaohei {
                    self.heixiu_cheer = HEIXIU_CHEER_DUR;
                    if is_double {
                        self.trigger_space_ring(0.36, true);
                    }
                }
            }
            contact if contact.is_contact() => {
                self.layers.cancel_strike();
                if matches!(self.clip, Walk | Run) {
                    self.switch(Idle, 0.10);
                }
                if self.xiaohei {
                    if matches!(
                        contact,
                        FetchTrick::Pounce
                            | FetchTrick::SpinKick { .. }
                            | FetchTrick::BunnyKick { .. }
                            | FetchTrick::CrabFeint { .. }
                            | FetchTrick::BackflipKick
                    ) {
                        self.heixiu_cheer = HEIXIU_CHEER_DUR;
                    }
                    if matches!(
                        contact,
                        FetchTrick::Pounce
                            | FetchTrick::SpinKick { .. }
                            | FetchTrick::BackflipKick
                    ) {
                        self.trigger_space_ring(0.36, true);
                    }
                }
            }
            _ => {}
        }
        self.fetch_trick = Some((chosen, chosen.duration()));
    }

    /// @return 当前是否正在执行追球花式动作或挥爪拍击
    #[cfg(test)]
    pub fn is_fetching(&self) -> bool {
        self.fetching
    }

    pub fn fetch_busy(&self) -> bool {
        self.fetch_trick.is_some() || self.layers.strike_progress().is_some()
    }

    /// @return 当前是否处于与毛线球直接接触的追球花式动作期间
    fn fetch_trick_contact(&self) -> bool {
        self.fetch_trick.is_some_and(|(t, _)| t.is_contact())
    }

    /// @return 当前追球花式动作是否处于需要定身站稳的阶段
    fn fetch_trick_freezes_chase(&self) -> bool {
        let Some((trick, rem)) = self.fetch_trick else {
            return false;
        };
        let p = (1. - rem / trick.duration()).clamp(0., 1.);
        match trick {
            FetchTrick::Stalk => true,
            FetchTrick::Pounce => p < 0.56,
            FetchTrick::SpinKick { .. } => p < 0.62,
            FetchTrick::BunnyKick { .. } => p < 0.74,
            FetchTrick::HeadBoop => p < 0.52,
            FetchTrick::RallyPerk => p < 0.45,
            FetchTrick::CrabFeint { .. } => p < 0.78,
            FetchTrick::JuggleTap => p < 0.76,
            FetchTrick::BackHeel { .. } => p < 0.72,
            FetchTrick::BackflipKick => p < 0.70,
            FetchTrick::WallReboundDrift { .. } => p < 0.35,
            FetchTrick::WatchZip { .. } => p < 0.42,
            FetchTrick::HeixiuAssist => p < 0.72,
            FetchTrick::HeixiuDoubleTeam => p < 0.76,
            FetchTrick::TailWhip { .. } => p < 0.68,
        }
    }

    /// 平滑叠加青耳小黑原著长尾巴动作（问号尾、感叹号天线尾、迎宾摇尾、疾跑轻扬、待机三态）。
    /// @param frame 本帧局部骨架副本
    /// @param move_speed 当前水平移动速度
    /// @param held 是否正在拖拽毛线球
    /// @param dt 本帧间隔（秒）
    fn apply_xiaohei_tail(&mut self, frame: &mut Frame, move_speed: f32, held: bool, dt: f32) {
        self.xiaohei_tail_clock += dt;
        let clock = self.xiaohei_tail_clock;
        if matches!(self.clip, Walk | Run) && self.yaw.sin().abs() > 0.25 {
            self.xiaohei_tail_side = self.yaw.sin().signum();
        }
        let dir_side = self.xiaohei_tail_side;
        let suppressed = matches!(self.clip, Sleep | LieDown | Spin | Loading)
            || self.loaf_weight > 0.35
            || self.easter.active()
            || self.cat_stretch > 0.
            || self.shake_fur > 0.
            || self.scroll_react.active()
            || self.fetch_trick.is_some_and(|(t, _)| {
                !matches!(t, FetchTrick::WatchZip { .. } | FetchTrick::RallyPerk)
            });

        let alert = self.startle > 0.
            || self.notify_alert > 0.
            || matches!(self.fetch_trick, Some((FetchTrick::RallyPerk, _)));
        let question = self.curious > 0.
            || matches!(self.fetch_trick, Some((FetchTrick::WatchZip { .. }, _)));
        let greet = self.reunion > 0. || self.fetch_celebrate > 0. || self.clip == Purr;

        let (goal_tail, goal_weight, freq, blend_tau) = if suppressed {
            (None, 0., 3.0, 0.16)
        } else if alert {
            // 1. 感叹号天线尾（“!”）：竖直微颤。
            (
                Some([1.25, 0.03 * (clock * 14.0).sin(), 0.12, 0.0, 0.05, 0.0, 0.0]),
                1.0,
                14.0,
                0.09,
            )
        } else if question {
            // 2. 问号尾（“?”）：温和后钩，不穿模耳朵。
            let side = if self.curious > 0. {
                self.curious_side
            } else if let Some((FetchTrick::WatchZip { side }, _)) = self.fetch_trick {
                side
            } else {
                dir_side
            };
            (
                Some([0.96, side * 0.10, 0.78, side * 0.22, 0.07, 0.0, 0.0]),
                1.0,
                4.0,
                0.14,
            )
        } else if greet {
            // 3. 迎宾节拍摇尾：柔和轻摆。
            (
                Some([
                    1.05,
                    0.22 * (clock * 4.5).sin(),
                    0.35,
                    0.30 * (clock * 4.5).sin(),
                    0.18,
                    0.0,
                    0.0,
                ]),
                1.0,
                5.5,
                0.14,
            )
        } else if matches!(self.clip, Walk | Run) && !held {
            // 4. 走跑保留原版 Follow 惯性，仅在提速后轻扬尾尖如墨绸拖波。
            if move_speed > 65. {
                let rw = smooth((move_speed - 65.) / 140.);
                frame.tail[0] += 0.14 * rw;
                frame.tail[4] += 0.08 * rw;
                frame.tail[6] *= 1. - 0.65 * rw;
            }
            (None, 0., 3.0, 0.18)
        } else if matches!(self.clip, Idle | Sit)
            && !held
            && move_speed < 25.
            && self.idle > 0.45
        {
            // 5. 待机三态随机洗牌过渡：侧盘不穿腹 / 悠闲空中 S 弯 / 柔和轻敲地面。
            self.xiaohei_tail_timer += dt;
            if self.xiaohei_tail_timer >= self.xiaohei_tail_dur {
                self.xiaohei_tail_timer = 0.;
                self.xiaohei_tail_mode =
                    next_bag_mode(self.xiaohei_tail_mode, &mut self.xiaohei_tail_seen, 41);
                self.xiaohei_tail_dur = roll_range(43, 3.8, 6.2);
            }
            let k = 1. - (-dt / 0.42).exp();
            for m in 0..3 {
                let goal = if m == self.xiaohei_tail_mode as usize {
                    1.
                } else {
                    0.
                };
                self.xiaohei_tail_mix[m] += (goal - self.xiaohei_tail_mix[m]) * k;
            }
            let [w0, w1, w2] = self.xiaohei_tail_mix;
            let tap = (clock * 3.6).sin().abs();
            let modes = [
                [-0.05, 0.58 * dir_side, 0.08, -1.65 * dir_side, 0.05, 0.0, 0.92],
                [
                    0.58,
                    0.14 * (clock * 1.1).sin(),
                    0.42,
                    0.32 * (clock * 0.9).cos(),
                    0.14,
                    0.0,
                    0.15,
                ],
                [
                    0.04 + 0.12 * tap,
                    0.28 * dir_side,
                    0.08 + 0.14 * tap,
                    -0.45 * dir_side,
                    0.07,
                    0.0,
                    0.75,
                ],
            ];
            let mut blended = [0.; 7];
            for (i, slot) in blended.iter_mut().enumerate() {
                *slot = modes[0][i] * w0 + modes[1][i] * w1 + modes[2][i] * w2;
            }
            let idle_in = smooth((self.idle as f32 - 0.45) / 0.40);
            let gw = (1. - smooth(self.loaf_weight / 0.35)) * idle_in;
            (Some(blended), gw, 3.2, 0.24)
        } else {
            (None, 0., 3.0, 0.20)
        };

        self.xiaohei_tail_phase = (self.xiaohei_tail_phase + dt * freq).rem_euclid(TAU);
        let prev_w = self.xiaohei_tail_weight;
        let alpha = 1. - (-dt / blend_tau).exp();
        self.xiaohei_tail_weight += (goal_weight - self.xiaohei_tail_weight) * alpha;
        if let Some(mut g) = goal_tail {
            g[5] = self.xiaohei_tail_phase;
            if prev_w < 0.02 {
                self.xiaohei_tail_cur = frame.tail;
            }
            for (i, cur) in self.xiaohei_tail_cur.iter_mut().enumerate() {
                if i == 5 {
                    *cur = self.xiaohei_tail_phase;
                } else {
                    *cur += (g[i] - *cur) * alpha;
                }
            }
        }
        if self.xiaohei_tail_weight > 0.005 {
            let bw = smooth(self.xiaohei_tail_weight);
            for (i, tail) in frame.tail.iter_mut().enumerate() {
                if i == 5 {
                    let diff = (self.xiaohei_tail_phase - *tail)
                        .sin()
                        .atan2((self.xiaohei_tail_phase - *tail).cos());
                    *tail += diff * bw;
                } else {
                    *tail += (self.xiaohei_tail_cur[i] - *tail) * bw;
                }
            }
        }
    }

    /// 按原著体积守恒计算当前青耳小黑尾巴长度倍率（0 只 1.38× / 1 只 1.06× / 2 只 0.76×）。
    /// @return 尾巴骨骼长度缩放倍率
    pub fn xiaohei_tail_scale(&self) -> f32 {
        let sum = (self.heixiu_weight[0] + self.heixiu_weight[1]).clamp(0., 2.);
        if sum <= 1.0 {
            1.38 - (1.38 - 1.06) * smooth(sum)
        } else {
            1.06 - (1.06 - 0.76) * smooth(sum - 1.0)
        }
    }

    /// @return 当前是否正在执行原著招牌“小黑 ↔ 嘿咻瞬间换位”
    #[cfg(test)]
    pub fn heixiu_swap_active(&self) -> bool {
        self.heixiu_swap.is_some()
    }

    /// @return 当前是否处于追球接触类花式动作阶段
    #[cfg(test)]
    pub fn fetch_pouncing(&self) -> bool {
        self.fetch_trick_contact()
    }

    /// @return 当前正在播放的追球花式动作类型
    #[cfg(test)]
    pub fn active_fetch_trick(&self) -> Option<FetchTrick> {
        self.fetch_trick.map(|(t, _)| t)
    }

    /// 把毛线球成功踢回鼠标后，原地欢喜蹦一下摇尾庆祝；多回合来回后轻“喵”一声。
    /// @param multi_bat 本轮是否包含多次拍球配合
    pub fn celebrate_fetch_delivery(&mut self, multi_bat: bool) {
        self.fetch_celebrate = FETCH_CELEBRATE_DUR;
        self.fetch_trick = None;
        if self.xiaohei {
            self.heixiu_cheer = HEIXIU_CHEER_DUR;
        }
        if multi_bat && !self.lock_mode {
            self.layers.meow();
        }
    }

    /// 消费一次嘿咻戳到静止黑点的反馈事件，供主循环让液态黑点轻弹一下。
    /// @return 本帧是否刚戳中黑点
    pub fn take_droplet_boop(&mut self) -> bool {
        std::mem::take(&mut self.droplet_booped)
    }

    /// 更新左键划词/框选时的实时选区矩形，使小猫懂事退到选区外侧伴读而不挡字。
    /// @param rect 屏幕逻辑像素选区 `(x0, y0, x1, y1)`，`None` 表示结束选区
    pub fn set_selection(&mut self, rect: Option<(f32, f32, f32, f32)>) {
        if rect.is_some() && self.selection.is_none() {
            self.selection_side = None;
            self.yawn_timer = 0.;
            self.nestle_circle = 0.;
            self.heixiu_poke = None;
            self.paw_poke = None;
            self.dig_treasure = None;
            self.hold_stare_time = 0.;
            self.butt_wiggle = 0.;
            self.butt_wiggle_pounce = 0.;
        } else if rect.is_none() {
            self.selection_side = None;
        }
        self.selection = rect;
    }

    /// @return 当前是否处于不挡字划词/框选伴读模式
    #[allow(dead_code)]
    pub fn selecting(&self) -> bool {
        self.selection.is_some()
    }

    /// 计算选区矩形外侧的安全伴读落点，确保耳尖与身体始终留在选区之外。
    /// @param rect 当前选区 `(x0, y0, x1, y1)`
    /// @param width 屏幕逻辑宽度
    /// @param height 屏幕逻辑高度
    /// @param scale 当前猫咪缩放比例
    /// @return 选区外侧安全目标坐标 `(safe_x, safe_y)`
    fn selection_safe_point(
        &mut self,
        rect: (f32, f32, f32, f32),
        width: f32,
        height: f32,
        scale: f32,
    ) -> (f32, f32) {
        let (x0, y0, x1, y1) = rect;
        let (min_x, max_x) = (x0.min(x1), x0.max(x1));
        let (min_y, max_y) = (y0.min(y1), y0.max(y1));
        let s = scale.max(0.35);
        let margin_below = (56.0 * s).max(34.0) + 16.0;
        let margin_above = (18.0 * s).max(12.0) + 16.0;
        let margin_x = (36.0 * s).max(24.0) + 18.0;
        let sx_lo = 36.0;
        let sx_hi = (width - 36.0).max(sx_lo);
        let sy_lo = 58.0;
        let sy_hi = (height - 32.0).max(sy_lo);
        let candidates = [
            (
                0_u8,
                max_y + margin_below <= sy_hi,
                (x1.clamp(sx_lo, sx_hi), max_y + margin_below),
            ),
            (
                1_u8,
                min_y - margin_above >= sy_lo,
                (x1.clamp(sx_lo, sx_hi), min_y - margin_above),
            ),
            (
                2_u8,
                min_x - margin_x >= sx_lo,
                (min_x - margin_x, y1.clamp(sy_lo, sy_hi)),
            ),
            (
                3_u8,
                max_x + margin_x <= sx_hi,
                (max_x + margin_x, y1.clamp(sy_lo, sy_hi)),
            ),
        ];
        if let Some(side) = self.selection_side
            && let Some(&(_, true, pt)) = candidates.iter().find(|c| c.0 == side)
        {
            return pt;
        }
        let (cx, cy) = self.position(scale);
        let horiz = (max_x - min_x) >= (max_y - min_y);
        let mut best: Option<(f32, u8, (f32, f32))> = None;
        for &(id, valid, pt) in &candidates {
            if !valid {
                continue;
            }
            let bias = if horiz && (id == 0 || id == 1) {
                -14.0
            } else {
                0.0
            };
            let score = (pt.0 - cx).hypot(pt.1 - cy) + bias;
            if best.is_none_or(|(b, _, _)| score < b) {
                best = Some((score, id, pt));
            }
        }
        let (chosen, pt) = best.map(|(_, id, pt)| (id, pt)).unwrap_or_else(|| {
            if height - max_y >= min_y {
                (0, (x1.clamp(sx_lo, sx_hi), sy_hi))
            } else {
                (1, (x1.clamp(sx_lo, sx_hi), sy_lo))
            }
        });
        self.selection_side = Some(chosen);
        pt
    }

    /// @return 猫是否正在蹲下蓄力盯住光标（含伏击、扭屁股、左键长按与划词伴读盯梢）
    pub fn stalking(&self) -> bool {
        (self.hunt.active() && self.hunt.locked().is_none())
            || self.hold_stare_weight > 0.35
            || self.butt_wiggle > 0.
            || self.selection_weight > 0.35
    }

    /// @return 猫飞扑是否刚刚落地
    pub fn hunt_landed(&self) -> bool {
        self.hunt.landed()
    }

    /// @return 猫是否处于撒娇呼噜状态
    pub fn affectionate(&self) -> bool {
        self.clip == Purr
    }

    /// 维护猫与指针或毛线球之间的留白、防重合退让、静止冻结以及拍击扑入曲线。
    /// @param grab 抓球拖拽期间需贴近目标
    /// @param strike 当前拍击进度及是否有后续连击，用于 S 曲线扑入
    /// @param scale 当前猫的缩放比例，用于换算固定像素光标与身体的最小间距
    /// @param dt 本帧间隔，单位秒
    fn avoid(&mut self, grab: bool, strike: Option<(f32, bool)>, scale: f32, dt: f32) {
        if self.selection.is_some() && !grab {
            let k = (-dt / 0.10).exp();
            self.clearance.0 *= k;
            self.clearance.1 *= k;
            if self.clearance.0.abs() < 0.05 {
                self.clearance.0 = 0.;
            }
            if self.clearance.1.abs() < 0.05 {
                self.clearance.1 = 0.;
            }
            self.avoid_step = 0.;
            return;
        }
        if self.fullscreen_retreat.is_some() {
            let k = (-dt / 0.16).exp();
            self.clearance.0 *= k;
            self.clearance.1 *= k;
            if self.clearance.0.abs() < 0.05 {
                self.clearance.0 = 0.;
            }
            if self.clearance.1.abs() < 0.05 {
                self.clearance.1 = 0.;
            }
            self.avoid_step = 0.;
            return;
        }
        // 1. 计算猫原点相对真实指针（或追球时的毛线球）的距离，仅在重合时让开。
        let moving = matches!(self.clip, Walk | Run) || self.chase.dashing();
        let settling = self.idle > 0.04 && !self.chase.dashing() && self.chase.speed() < 45.;
        let active_travel = moving && !settling;
        self.opacity = 1.;
        let s = scale.max(0.35);
        let ref_pt = if self.fetching {
            self.ball_target.unwrap_or(self.target)
        } else {
            self.target
        };
        let chase_dx = (self.chase.x - ref_pt.0) / s;
        let chase_dy = (self.chase.y - ref_pt.1) / s;
        let chase_dist = chase_dx.hypot(chase_dy);
        if self.bug_pounce.is_some() && chase_dist > 220. {
            // 起跳期间指针突然移到很远时取消飞扑，交还给 Chase 自然奔跑过去。
            self.bug_pounce = None;
        }
        let pounce_contact = self.bug_pounce.is_some_and(|(pt, _)| pt < 0.38);
        let pounce_retreat = self.bug_pounce.is_some_and(|(pt, _)| pt >= 0.38);
        let strike_approach = strike.is_some() && (self.fetching || moving);
        let fetch_pounce = self.fetching && self.fetch_trick_contact();
        let contact = grab || strike_approach || pounce_contact || fetch_pounce;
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
        let retreat = if !contact && !self.fetching && self.cursor_shape == CursorShape::NotAllowed {
            self.interact.cucumber_retreat()
        } else {
            0.
        };
        let min_dist = if !contact && self.fetching {
            Self::min_ball_distance(push_dir.1)
        } else if !contact && Interact::extra_clearance(self.cursor_shape) > 0. {
            Self::min_shape_distance(push_dir.1, self.cursor_shape, s) + 26. * retreat
        } else {
            0.
        };
        let overlap = min_dist > 0. && !self.post_click_hold && actual_dist + 1.5 < min_dist;
        if self.bug_pounce.is_none()
            && (matches!(self.clip, Spin | Purr | Roll)
                || (!overlap
                    && (matches!(self.clip, LieDown | Sleep)
                        || self.easter.active()
                        || (self.chase.turning() && !contact)
                        || (!contact && !self.clearance_sync && !active_travel))))
        {
            self.avoid_step = 0.;
            return;
        }

        // 2. 抓球和默认光标点击后停留期间贴近目标；追球期间保持毛线球在猫身前不重合。
        if !self.fetching && !contact && !self.clearance_sync && actual_dist > 8.0 {
            self.side_dir = actual_dir;
        }
        let (mut dx, mut dy) = if grab || (self.post_click_hold && strike.is_none()) {
            (0., 0.)
        } else if fetch_pounce {
            // 追球起跳扑拍期间保持当前避让偏移不变，避免球从身下滚过时被横向推扯抖动。
            (self.clearance.0, self.clearance.1)
        } else if pounce_contact {
            // 按起跳方向透视折算双前爪落点距离，让前爪精准按在小瓢虫上。
            let reach = (30.0 * push_dir.0).hypot(30.0 * SIN * push_dir.1);
            (push_dir.0 * reach - chase_dx, push_dir.1 * reach - chase_dy)
        } else if pounce_retreat {
            let home = pounce_home.unwrap_or((cur_x, cur_y));
            (home.0 - chase_dx, home.1 - chase_dy)
        } else if !self.fetching && self.clearance_sync {
            if self.side_len > 0. {
                let cur_len = self.clearance.0.hypot(self.clearance.1);
                let dist = cur_len.max(self.side_len);
                (self.side_dir.0 * dist, self.side_dir.1 * dist)
            } else {
                (self.clearance.0, self.clearance.1)
            }
        } else if !active_travel && !self.fetching {
            // 静止或减速收尾时只保持当前位置（仅由下方 min_dist 推开重合），绝不拉回 pointer_clearance 导致滑移或漂移。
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
        if !contact && min_dist > 0. && !self.post_click_hold {
            let (res_x, res_y) = (chase_dx + dx, chase_dy + dy);
            if res_x.hypot(res_y) < min_dist {
                dx = push_dir.0 * min_dist - chase_dx;
                dy = push_dir.1 * min_dist - chase_dy;
            }
        }
        // 3. 追球回拍或奔跑中挥爪时贴近目标（追球柔和前探并在收爪前平滑回退）；静止点击原地挥爪不前扑。
        let tau = if let Some((phase, _queued)) = strike.filter(|_| self.fetching || moving) {
            if self.fetching {
                let approach = smooth(phase / 0.32) * (1. - smooth((phase - 0.58) / 0.42)) * 0.24;
                dx *= 1. - approach;
                dy *= 1. - approach;
                0.085
            } else {
                let approach = smooth(phase / 0.28);
                dx *= 1. - approach;
                dy *= 1. - approach;
                0.014
            }
        } else if pounce_contact {
            0.032
        } else if pounce_retreat {
            0.06
        } else if grab {
            0.03
        } else if overlap {
            if self.fetching { 0.11 } else { 0.08 }
        } else {
            let walk_rate = smooth((self.chase.speed() - 18.) / 120.);
            0.16 + 0.34 * (1. - walk_rate)
        };
        let blend = 1. - (-dt / tau).exp();
        let step_x = (dx - self.clearance.0) * blend;
        let step_y = (dy - self.clearance.1) * blend;
        self.clearance.0 += step_x;
        self.clearance.1 += step_y;
        if self.clearance_sync && (dx - self.clearance.0).hypot(dy - self.clearance.1) < 0.8 {
            self.clearance_sync = false;
            self.side_len = 0.;
        }
        let clearance_speed = step_x.hypot(step_y) / dt.max(0.004);
        if !contact && !active_travel && clearance_speed > 26. {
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

    /// 音频输出设备或端口切换时警觉竖耳、左右转头打量并冒小问号。
    pub fn audio_device_changed(&mut self) {
        if !self.lock_mode && !matches!(self.clip, Sleep | Spin | Loading) {
            self.device_alert = DEVICE_ALERT_DUR;
        }
    }

    /// 追逐松手后的毛线球，保持清醒并跳过手势识别。
    /// @param x 毛线球屏幕逻辑横坐标
    /// @param y 毛线球屏幕逻辑纵坐标
    /// @param now 单调时钟秒数
    pub fn chase_ball(&mut self, x: f32, y: f32, now: f64) {
        self.fetching = true;
        self.spatial_blink = None;
        self.sulk_back = 0.;
        self.pending_sulk = false;
        self.sulk_coax = 0.;
        self.fullscreen_retreat = None;
        self.opacity = 1.;
        self.chase.set_smooth_follow(true);
        self.yawn_timer = 0.;
        self.dig_treasure = None;
        self.heixiu_poke = None;
        self.paw_poke = None;
        self.wall_kick = 0.;
        self.drop_leap = 0.;
        self.butt_wiggle = 0.;
        self.butt_wiggle_pounce = 0.;
        self.easter.cancel();
        self.ball_target = Some((x, y));
        self.idle = 0.;
        self.gesture.reset();
        self.chase.moved(x, y, now);
        if !matches!(self.clip, Idle | Walk | Run | Spin) {
            self.switch(Idle, 0.13);
        }
    }

    /// 触发一次跳跃落地缓冲压缩。
    /// @param strength 冲击强度（0.4..=1.0）
    fn trigger_landing(&mut self, strength: f32) {
        self.landing_squash = LANDING_SQUASH_DUR;
        self.landing_strength = strength.clamp(0.4, 1.0);
    }

    /// 退出追球并恢复追踪最近一次记录的真实指针位置。
    /// @param now 单调时钟秒数
    pub fn end_fetch(&mut self, now: f64) {
        if std::mem::take(&mut self.fetching) {
            self.chase.set_smooth_follow(false);
            self.ball_target = None;
            self.post_click_hold = false;
            self.chase.moved(self.target.0, self.target.1, now);
            if !self.lock_mode {
                self.afterglow_lick = 0.55;
            }
        }
    }

    /// 每个输入点都更新追赶目标，转晕期间只记位置，恢复后再追。
    pub fn moved(&mut self, x: f32, y: f32, pressed: bool, now: f64) {
        let (u, v) = self.target;
        if (x, y) == (u, v) {
            return;
        }
        if !self.lock_mode
            && self.cursor_shape == CursorShape::Default
            && !pressed
            && !self.fetching
        {
            self.play.track(x - u, y - v, now);
        }
        // 1. 短时间窗（95ms）识别突然甩鼠标，兼容 240Hz/1000Hz 高回报率鼠标。
        if self.flick_armed
            && !self.lock_mode
            && !pressed
            && !self.fetching
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && self.startle <= 0.
            && self.startle_cooldown <= 0.
            && self.grumpy <= 0.
        {
            let t0 = *self.flick_started.get_or_insert(now);
            let flick_dist = if self.night_mode { 420. } else { 360. };
            if now - t0 > 0.095 {
                self.flick_armed = false;
                self.flick_started = None;
            } else if (x - self.flick_origin.0).hypot(y - self.flick_origin.1) > flick_dist {
                self.startle = 0.28;
                self.startle_cooldown = 4.0;
                self.post_startle_curious = 2.4;
                self.trigger_space_ring(0.36, true);
                self.flick_armed = false;
                self.flick_started = None;
                self.curious = 0.;
                self.pending_curious = false;
                self.shake_fur = 0.;
                self.vibe_weight = 0.;
                self.was_vibing = false;
                self.loaf_weight = 0.;
                self.afterglow_lick = 0.;
                self.edge_perch = EdgePerch::default();
            }
        }
        self.target = (x, y);
        if self.fetching {
            return;
        }
        // 青耳小黑超远甩鼠（>= 900px）时有 35% 概率直接发动空间系闪现落到鼠标旁边。
        if self.xiaohei
            && !self.lock_mode
            && !pressed
            && self.selection.is_none()
            && self.spatial_blink.is_none()
            && self.spatial_blink_cooldown <= 0.
            && !matches!(self.clip, Sleep | LieDown | Spin | Loading)
        {
            let far = (x - self.chase.x).hypot(y - self.chase.y);
            let roll = roll_pct(61, 35);
            #[cfg(test)]
            let trigger = self.spatial_blink_force || roll;
            #[cfg(not(test))]
            let trigger = roll;
            if far >= 900.0 && trigger {
                self.spatial_blink = Some((0., false));
                self.spatial_blink_cooldown = SPATIAL_BLINK_COOLDOWN;
                self.chase.stop();
                self.trigger_space_ring(0.42, true);
                return;
            }
        }
        let distance = (x - self.anchor.0).hypot(y - self.anchor.1);
        if !self.lock_mode
            && !self.fetching
            && !pressed
            && distance > 12.
            && self.work_idle_gap >= REUNION_GAP_SECS
        {
            self.reunion_pending = true;
        }
        if distance > 4. {
            self.work_idle_gap = 0.;
        }
        if distance > 12. {
            self.break_remind = 0.;
            self.nestle_circle = 0.;
        }
        if distance > 40. {
            let sleepy_period = self.night_mode || self.time_period == TimePeriod::Afternoon;
            self.nestle_armed = roll_pct(11, if sleepy_period { 55 } else { 40 });
            self.yawn_armed = roll_pct(
                13,
                if self.low_battery {
                    75
                } else if sleepy_period {
                    60
                } else {
                    35
                },
            );
            self.heixiu_poke_armed = roll_pct(17, 35);
            self.paw_poke_armed = roll_pct(87, 22);
            self.sleep_jitter = roll_jitter();
            self.yawn_timer = 0.;
            self.cat_stretch = 0.;
            self.post_stretch_shake = false;
            self.sneeze_timer = 0.;
        }
        let threshold = match self.clip {
            Sit if self.lock_mode => 0.,
            Sleep => SLEEP_WAKE_THRESHOLD,
            LieDown => 5.,
            Sit | Idle => 4.5,
            _ => 2.5,
        };
        if self.selection.is_none()
            && (pressed
                || matches!(self.clip, Walk | Run)
                || self.chase.dashing()
                || distance > threshold)
        {
            self.chase.moved(x, y, now);
        }
        if self.clip == Spin {
            return;
        }
        // 2. 重摇可以覆盖撒娇，拖拽和晕倒冷却期的坐标不参与下一次手势。
        if self.lock_mode || pressed || now < self.spin_until {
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
        if self.sulk_back > 0. || self.pending_sulk {
            let cat_dist = (x - self.chase.x).hypot(y - self.chase.y);
            if cat_dist >= 140. {
                self.sulk_back = 0.;
                self.pending_sulk = false;
                self.sulk_coax = 0.;
            } else if !pressed
                && self.sulk_back > 0.
                && cat_dist < 90.
                && (2.0..=45.0).contains(&distance)
            {
                self.sulk_coax += 0.36;
                if self.sulk_coax >= 0.72 {
                    self.sulk_back = 0.;
                    self.sulk_coax = 0.;
                    self.afterglow_lick = 0.45;
                    if self.xiaohei {
                        self.heixiu_cheer = HEIXIU_CHEER_DUR;
                    }
                }
            }
        }
        if !pressed && self.clip == Sleep && distance > 1.8 && distance <= threshold {
            if self.sleep_stir <= 0.15 {
                self.sleep_stir = SLEEP_STIR_DUR;
                self.sleep_stir_ear = roll_usize(31, 2);
            }
            return;
        }
        // 逗猫棒式小幅慢晃（单程 0.28..=1.25s、10..=58px，严格慢于撒娇/转晕）：连续折返 2 次触发扭屁股蓄力。
        if self.butt_wiggle > 0. {
            self.wiggle_target = (x, y);
            self.butt_wiggle_still = 0.;
            if (x - self.chase.x).hypot(y - self.chase.y) > 195. {
                self.butt_wiggle = 0.;
                if self.curious <= 0. && self.curious_cooldown <= 0. {
                    self.curious = 1.0;
                    self.curious_side = if (x - self.chase.x) >= 0. { 1. } else { -1. };
                    self.curious_cooldown = 8.0;
                }
            }
        } else if !pressed
            && !self.lock_mode
            && !self.fetching
            && self.behaviors.hunt
            && matches!(self.clip, Idle | Sit | Walk)
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && self.butt_wiggle_pounce <= 0.
            && self.tease_cooldown <= 0.
            && !self.chase.dashing()
        {
            let cat_dist = (x - self.chase.x).hypot(y - self.chase.y);
            if cat_dist > 210.
                || (self.tease_flips > 0 && now - self.tease_last_flip > 2.4)
            {
                self.tease_flips = 0;
                self.tease_dir = 0.;
                self.tease_anchor = (x, y);
                self.tease_extreme = (x, y);
                self.tease_start = now;
            } else {
                let ex_dx = self.tease_extreme.0 - self.tease_anchor.0;
                let ex_dy = self.tease_extreme.1 - self.tease_anchor.1;
                let ext_len = ex_dx.hypot(ex_dy);
                let step_dx = x - self.tease_extreme.0;
                let step_dy = y - self.tease_extreme.1;
                let dot = step_dx * ex_dx + step_dy * ex_dy;
                let cur_len = (x - self.tease_anchor.0).hypot(y - self.tease_anchor.1);
                if ext_len < 4. || dot >= 0. || cur_len > ext_len {
                    if ext_len < 1. {
                        self.tease_start = now;
                    }
                    self.tease_extreme = (x, y);
                } else if step_dx.hypot(step_dy) >= 5.0 {
                    let dur = (now - self.tease_start) as f32;
                    if (10.0..=58.0).contains(&ext_len) && (0.28..=1.25).contains(&dur) {
                        let axis = if ex_dx.abs() >= ex_dy.abs() {
                            ex_dx.signum()
                        } else {
                            ex_dy.signum()
                        };
                        if self.tease_flips == 0 || axis * self.tease_dir < 0. {
                            self.tease_flips = self.tease_flips.saturating_add(1);
                            self.tease_dir = axis;
                            self.tease_last_flip = now;
                            self.tease_anchor = self.tease_extreme;
                            self.tease_extreme = (x, y);
                            self.tease_start = now;
                            if self.tease_flips >= 2 {
                                self.butt_wiggle = BUTT_WIGGLE_DUR;
                                self.butt_wiggle_still = 0.;
                                self.tease_cooldown = TEASE_COOLDOWN;
                                self.wiggle_target = (x, y);
                                self.tease_flips = 0;
                                self.tease_dir = 0.;
                                self.gesture.reset();
                                self.chase.stop();
                                self.heixiu_poke = None;
                                if matches!(self.clip, Sit | Walk) {
                                    self.switch(Idle, 0.12);
                                }
                            }
                        } else {
                            self.tease_anchor = self.tease_extreme;
                            self.tease_extreme = (x, y);
                            self.tease_start = now;
                        }
                    } else if !(0.28..=1.25).contains(&dur) || ext_len > 58. {
                        self.tease_flips = 0;
                        self.tease_dir = 0.;
                        self.tease_anchor = (x, y);
                        self.tease_extreme = (x, y);
                        self.tease_start = now;
                    }
                }
            }
        }
        if !pressed && distance <= threshold {
            return;
        }
        self.fullscreen_retreat = None;
        self.yawn_timer = 0.;
        self.sleep_stir = 0.;
        self.heixiu_poke = None;
        self.paw_poke = None;
        self.easter.cancel();
        self.moved_this_frame = true;
        self.idle = 0.;
        match self.clip {
            Sit if !pressed && self.sulk_back > 0. && distance < 45. => {}
            Sit | Loading => self.switch(Idle, 0.17),
            LieDown if self.phase < SIT_AT + 0.12 => self.switch(Idle, 0.17),
            Sleep | LieDown => {
                self.fast_wake = distance > 26.;
                self.wake_jump = if self.fast_wake { 1. } else { 0. };
                if self.clip == Sleep && self.fast_wake && self.sleep_elapsed >= 4.0 {
                    let roll = roll_pct(79, 30);
                    #[cfg(test)]
                    let trigger = self.sulk_force || roll;
                    #[cfg(not(test))]
                    let trigger = roll;
                    if trigger {
                        self.pending_sulk = true;
                    }
                }
                if self.fast_wake && self.sleep_bubble_size > 0.22 {
                    self.bubble_pop = Some((self.sleep_bubble_size, 0.));
                    self.sleep_bubble_size = 0.;
                    self.sleep_elapsed = 0.;
                }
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
        self.yawn_timer = 0.;
        self.easter.cancel();
        self.idle = 0.;
        if matches!(self.clip, Sleep | LieDown | Wake | Loading) {
            self.switch(Idle, 0.16);
        }
        self.details.trigger_radar_ear();
        self.layers.meow();
    }

    /// 点击互动：左键小瓢虫保留双爪飞扑，其余特殊光标播放原地专属反馈，默认黑点原地挥爪不再前扑。
    pub fn press(&mut self, paw: Clip) {
        self.work_idle_gap = 0.;
        self.break_remind = 0.;
        self.yawn_timer = 0.;
        self.dig_treasure = None;
        self.heixiu_poke = None;
        self.paw_poke = None;
        if self.xiaohei {
            self.heixiu_cheer = HEIXIU_CHEER_DUR;
        }
        self.cat_stretch = 0.;
        self.post_stretch_shake = false;
        self.sneeze_timer = 0.;
        self.play.clear_path();
        self.curious = 0.;
        self.pending_curious = false;
        self.post_startle_curious = 0.;
        self.sulk_back = 0.;
        self.pending_sulk = false;
        self.sulk_coax = 0.;
        self.fullscreen_retreat = None;
        if self.clip == Spin {
            return;
        }
        self.easter.cancel();
        let near_target = !self.chase.dashing()
            && (self.chase.x - self.target.0).hypot(self.chase.y - self.target.1) < 130.;
        if paw == Left && self.cursor_shape == CursorShape::Pointer && !self.fetching {
            self.idle = 0.;
            self.grumpy = 0.;
            self.gesture.reset();
            self.chase.cancel_turn();
            if !near_target {
                // 猫还在远处奔跑赶来时，不触发近身飞扑，避免 clearance 直接跨屏瞬移。
                return;
            }
            if self.bug_pounce.is_none() && !self.layers.busy() {
                self.side_len = self.clearance.0.hypot(self.clearance.1);
            }
            self.post_click_hold = false;
            if !matches!(self.clip, Idle | Walk | Run) {
                self.switch(Idle, 0.12);
            }
            self.bug_pounce = Some((0., None));
            self.trigger_space_ring(0.36, true);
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
            if !near_target {
                return;
            }
            if matches!(self.clip, Sleep | LieDown) {
                self.switch(Idle, 0.13);
            }
            if self.cursor_shape == CursorShape::Text
                && self.carry_note > CARRY_DROP_TAIL
                && self.carry_toss <= 0.
            {
                self.carry_toss = CARRY_TOSS_DUR;
                self.carry_note = CARRY_TOSS_DUR;
            }
            self.interact.trigger_click(self.cursor_shape);
            return;
        }
        if !self.fetching
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair | CursorShape::Pointer
            )
            && self.carry_note > CARRY_DROP_TAIL
            && self.carry_toss <= 0.
        {
            self.carry_toss = CARRY_TOSS_DUR;
            self.carry_note = CARRY_TOSS_DUR;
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
        if !self.fetching
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
        {
            self.combo_count = if self.combo_timer > 0. {
                self.combo_count.saturating_add(1)
            } else {
                1
            };
            self.combo_timer = 0.45;
            if self.combo_count >= 3 {
                self.flurry = 0.65;
                self.combo_count = 0;
                self.combo_timer = 0.;
                self.shake_fur = 0.;
                self.curious = 0.;
                self.layers.cancel_strike();
                return;
            }
        }
        self.layers.press(paw);
    }

    /// 更新系统音频是否正在播放（未静音且 RUNNING），驱动空闲坐姿踩点晃脑与单耳雷达耳。
    pub fn set_audio_playing(&mut self, playing: bool) {
        if playing != self.audio_playing {
            self.details.trigger_radar_ear();
        }
        self.audio_playing = playing;
    }

    /// 更新深夜陪伴模式（23:00–05:00），加快犯困入睡并在睡眠时显示小弯月。
    #[cfg(test)]
    pub fn set_night_mode(&mut self, night: bool) {
        self.set_time_period(if night {
            TimePeriod::Night
        } else {
            TimePeriod::Normal
        });
    }

    /// 更新当前本机时段（清晨打招呼 / 午后犯懒小翻身 / 深夜弯月）。
    pub fn set_time_period(&mut self, period: TimePeriod) {
        if self.time_period == TimePeriod::Morning && period != TimePeriod::Morning {
            self.morning_greeted = false;
        }
        self.time_period = period;
        self.night_mode = period == TimePeriod::Night;
    }

    /// 更新系统静音状态：静音瞬间撇平飞机耳并轻歪头，取消静音瞬间竖直弹耳。
    /// @param muted 最新静音状态
    /// @param silent 为真时仅静默建立初始基线，不播放瞬态歪头或弹耳动作
    pub fn set_muted(&mut self, muted: bool, silent: bool) {
        if silent {
            self.muted = muted;
            self.mute_ears = if muted { 1. } else { 0. };
            self.mute_tilt = 0.;
            self.unmute_perk = 0.;
            return;
        }
        if muted && !self.muted {
            self.muted = true;
            self.mute_tilt = 0.65;
            self.unmute_perk = 0.;
        } else if !muted && self.muted {
            self.muted = false;
            self.unmute_perk = 0.55;
            self.mute_tilt = 0.;
            self.details.trigger_radar_ear();
        }
    }

    /// 更新青耳小黑（罗小黑猫形态风）皮肤开关；关闭时立即清空专属分身、小翅膀与空间环。
    pub fn set_xiaohei(&mut self, enabled: bool) {
        if self.xiaohei && !enabled {
            self.heixiu_weight = [0.; 2];
            self.wing_alpha = 0.;
            self.space_ring = None;
            self.space_ring_cooldown = 0.;
            self.heixiu_idle_mode = 0;
            self.heixiu_idle_timer = 0.;
            self.heixiu_idle_seen = 1;
            self.heixiu_swap = None;
            self.spatial_blink = None;
            self.opacity = 1.;
            self.xiaohei_tail_weight = 0.;
        }
        self.xiaohei = enabled;
    }

    /// 触发青耳小黑薄荷青空间能力环（非青耳小黑或锁屏模式忽略）。
    /// @param dur 扩散持续时长（秒）
    /// @param force 为真时无视冷却强制刷新
    fn trigger_space_ring(&mut self, dur: f32, force: bool) {
        if !self.xiaohei || self.lock_mode {
            return;
        }
        if force || (self.space_ring.is_none() && self.space_ring_cooldown <= 0.) {
            self.space_ring = Some((0., dur));
            self.space_ring_cooldown = 0.9;
        }
    }

    /// 拖拽开始时释放拍击队列，将球的大小转换为前爪抬起高度。
    pub fn grab(&mut self, height: f64, dy: f64) {
        self.work_idle_gap = 0.;
        self.break_remind = 0.;
        self.yawn_timer = 0.;
        self.dig_treasure = None;
        self.heixiu_poke = None;
        self.paw_poke = None;
        self.wall_kick = 0.;
        self.drop_leap = 0.;
        self.spatial_blink = None;
        self.sulk_back = 0.;
        self.pending_sulk = false;
        self.sulk_coax = 0.;
        self.fullscreen_retreat = None;
        self.opacity = 1.;
        self.left_down = false;
        self.hold_stare_time = 0.;
        self.selection = None;
        self.selection_side = None;
        self.butt_wiggle = 0.;
        self.butt_wiggle_pounce = 0.;
        self.cat_stretch = 0.;
        self.post_stretch_shake = false;
        self.sneeze_timer = 0.;
        self.carry_note = 0.;
        self.carry_toss = 0.;
        self.reunion = 0.;
        self.chime_timer = 0.;
        self.nestle_circle = 0.;
        self.easter.cancel();
        self.bug_pounce = None;
        self.pending_curious = false;
        self.post_startle_curious = 0.;
        self.flick_armed = false;
        self.flick_started = None;
        self.idle = 0.;
        self.grumpy = 0.;
        self.sulk_back = 0.;
        self.pending_sulk = false;
        self.sulk_coax = 0.;
        self.fullscreen_retreat = None;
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
        self.work_idle_gap = 0.;
        self.break_remind = 0.;
        if matches!(self.clip, Sleep | LieDown) {
            self.scroll_react.push(x, y, true);
            return;
        }
        self.yawn_timer = 0.;
        self.heixiu_poke = None;
        self.paw_poke = None;
        self.cat_stretch = 0.;
        self.post_stretch_shake = false;
        self.sneeze_timer = 0.;
        self.easter.cancel();
        self.curious = 0.;
        self.pending_curious = false;
        self.post_startle_curious = 0.;
        self.idle = 0.;
        self.grumpy = 0.;
        self.sulk_back = 0.;
        self.pending_sulk = false;
        self.sulk_coax = 0.;
        self.fullscreen_retreat = None;
        self.scroll_react.push(x, y, false);
    }

    /// 低占用选项只限制活动帧率，睡眠总是优先降帧。
    pub fn fps(&self, hz: u32, limited: bool) -> u32 {
        let limit = match self.clip {
            Sleep if self.sleep_stir > 0. => 30,
            Sleep => 12,
            Sit | Idle
                if self.idle > 0.45
                    && self.transition.is_none()
                    && self.intro.is_none()
                    && !self.easter.active()
                    && !self.interact.animating()
                    && !self.scroll_react.active()
                    && !self.play.active()
                    && !self.turn_motion.active()
                    && !self.edge_perch.transitioning()
                    && self.flurry <= 0.
                    && self.startle <= 0.
                    && self.shake_fur <= 0.
                    && self.cat_stretch <= 0.
                    && self.sneeze_timer <= 0.
                    && self.curious <= 0.
                    && self.afterglow_lick <= 0.
                    && self.typing_energy <= 0.05
                    && self.typing_sigh <= 0.
                    && self.typing_desk_weight <= 0.02
                    && self.typing_pat <= 0.
                    && self.device_alert <= 0.
                    && self.power_perk <= 0.
                    && self.sulk_back <= 0.
                    && self.push_help_weight <= 0.02
                    && self.push_release_flick <= 0.
                    && self.spatial_blink.is_none()
                    && self.heixiu_swap.is_none()
                    && self.carry_note <= 0.
                    && self.break_remind <= 0.
                    && self.drift <= 0.
                    && self.unmute_perk <= 0.
                    && self.mute_tilt <= 0.
                    && self.bubble_pop.is_none()
                    && !(self.heixiu_weight[0] > 0.005 && self.heixiu_weight[0] < 0.995)
                    && !(self.heixiu_weight[1] > 0.005 && self.heixiu_weight[1] < 0.995)
                    && self.heixiu_idle_mode == 0
                    && self.wing_alpha <= 0.02
                    && self.space_ring.is_none()
                    && !self.fetching
                    && self.fetch_trick.is_none()
                    && self.reunion <= 0.
                    && self.fetch_celebrate <= 0.
                    && self.notify_alert <= 0.
                    && self.chime_timer <= 0.
                    && self.nestle_circle <= 0.
                    && self.yawn_timer <= 0.
                    && self.landing_squash <= 0.
                    && self.post_sprint <= 0.
                    && self.butt_wiggle <= 0.
                    && self.butt_wiggle_pounce <= 0.
                    && self.dig_treasure.is_none()
                    && self.hold_stare_weight <= 0.01
                    && self.heixiu_poke.is_none()
                    && self.paw_poke.is_none()
                    && self.wall_kick <= 0.
                    && self.drop_leap <= 0.
                    && self.heixiu_cheer <= 0.
                    && self.selection.is_none()
                    && self.selection_weight <= 0.01
                    && !self.details.slow_blink_active()
                    && self.paw_trail.is_empty()
                    && !self.details.radar_active()
                    && self.vibe_weight <= 0.01
                    && !(self.loaf_weight > 0.02 && self.loaf_weight < 0.98)
                    && self.bug_pounce.is_none()
                    && self.grumpy <= 0.
                    && !self.chase.turning() =>
            {
                30
            }
            Sit | Idle
                if self.transition.is_none()
                    && self.intro.is_none()
                    && !self.fetching
                    && self.fetch_trick.is_none()
                    && self.fetch_celebrate <= 0.
                    && !(self.heixiu_weight[0] > 0.005 && self.heixiu_weight[0] < 0.995)
                    && !(self.heixiu_weight[1] > 0.005 && self.heixiu_weight[1] < 0.995)
                    && !self.hunt.active()
                    && !self.scroll_react.active()
                    && !self.layers.busy()
                    && self.bug_pounce.is_none()
                    && self.startle <= 0.
                    && self.spatial_blink.is_none()
                    && self.heixiu_swap.is_none()
                    && self.flurry <= 0.
                    && self.drift <= 0.
                    && !self.play.active()
                    && !self.turn_motion.active()
                    && !self.chase.turning()
                    && !self.chase.dashing() =>
            {
                60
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
        self.fast = if speed > 235. { self.fast + dt } else { 0. };
        let next = match self.clip {
            Run if held => Walk,
            Run if speed < 20. => Idle,
            Run if speed < 160. => Walk,
            Run => Run,
            _ if !held && self.fast > 0.09 * (1. - smooth((speed - 240.) / 120.)) => Run,
            Walk if self.slow > 0.05 => Idle,
            Idle if speed > 20. && !self.chase.turning() => Walk,
            Idle if self.idle > 1.
                && !self.play.active()
                && !self.chase.turning()
                && !self.chase.dashing() =>
            {
                Sit
            }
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
                    let roll = roll_pct(83, 50);
                    #[cfg(test)]
                    let trigger = self.sulk_force || roll;
                    #[cfg(not(test))]
                    let trigger = roll;
                    if trigger {
                        self.pending_sulk = true;
                    }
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
        if self.combo_timer > 0. {
            self.combo_timer = (self.combo_timer - dt).max(0.);
            if self.combo_timer == 0. {
                self.combo_count = 0;
            }
        }
        if held || self.fetching || matches!(self.clip, Walk | Run | Spin | Sleep | LieDown) {
            self.flurry = 0.;
            self.shake_fur = 0.;
            self.curious = 0.;
            self.afterglow_lick = 0.;
            self.cat_stretch = 0.;
            self.post_stretch_shake = false;
            self.sneeze_timer = 0.;
            self.break_remind = 0.;
            self.typing_sigh = 0.;
            if held || self.fetching || matches!(self.clip, Spin | Sleep | LieDown) {
                self.flick_armed = false;
                self.flick_started = None;
                self.post_startle_curious = 0.;
                self.was_vibing = false;
                self.carry_note = 0.;
                self.carry_toss = 0.;
            }
        } else {
            if self.flurry > 0. {
                self.flurry = (self.flurry - dt).max(0.);
                self.flurry_phase += dt * 28.0;
                if self.flurry == 0. && !self.lock_mode && matches!(self.clip, Idle | Sit) {
                    self.afterglow_lick = 0.55;
                }
            }
            if self.cat_stretch > 0. {
                self.cat_stretch = (self.cat_stretch - dt).max(0.);
                if self.cat_stretch == 0. {
                    if self.post_stretch_greet {
                        self.post_stretch_greet = false;
                        self.morning_greeted = true;
                        if matches!(self.clip, Idle | Sit) && !self.lock_mode {
                            self.layers.meow();
                        }
                    }
                    if self.post_stretch_shake {
                        self.post_stretch_shake = false;
                        if self.shake_cooldown <= 0. && matches!(self.clip, Idle | Sit) {
                            self.trigger_shake_fur();
                        }
                    }
                }
            }
            if self.sneeze_timer > 0. {
                self.sneeze_timer = (self.sneeze_timer - dt).max(0.);
            }
            if self.shake_fur > 0. {
                self.shake_fur = (self.shake_fur - dt).max(0.);
            }
            if self.curious > 0. {
                self.curious = (self.curious - dt).max(0.);
            }
            if self.typing_sigh > 0. {
                self.typing_sigh = (self.typing_sigh - dt).max(0.);
            }
            if self.startle > 0. || self.shake_fur > 0. || self.cat_stretch > 0. || self.sneeze_timer > 0. {
                self.afterglow_lick = 0.;
            } else if self.afterglow_lick > 0. {
                self.afterglow_lick = (self.afterglow_lick - dt).max(0.);
            }
        }
        // 推进打字节拍衰减、连续高强度打字后轻叹气、趴桌监工与停手虚拍两下。
        self.spatial_blink_cooldown = (self.spatial_blink_cooldown - dt).max(0.);
        self.device_alert = (self.device_alert - dt).max(0.);
        if self.typing_energy > 0.005 {
            self.typing_energy *= (-dt / 0.55).exp();
            self.typing_phase += dt * 3.5 * self.typing_energy;
        } else {
            self.typing_energy = 0.;
        }
        self.typing_gap += dt;
        if self.typing_gap < 1.2 {
            self.typing_streak += dt;
        } else if self.typing_energy < 0.14 {
            if self.typing_streak >= 6.0
                && !self.lock_mode
                && matches!(self.clip, Idle | Sit)
                && self.typing_pat <= 0.
            {
                let roll = roll_pct(67, 60);
                #[cfg(test)]
                let should_pat = self.typing_pat_force || roll;
                #[cfg(not(test))]
                let should_pat = roll;
                if should_pat {
                    self.typing_pat = 0.42;
                }
            }
            if self.typing_streak >= 12.0
                && !self.lock_mode
                && matches!(self.clip, Idle | Sit)
                && self.typing_sigh <= 0.
            {
                self.typing_sigh = 0.95;
            }
            self.typing_streak = 0.;
        }
        let desk_target = if !self.lock_mode
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit)
            && self.typing_streak >= 6.0
            && self.typing_energy > 0.12
            && self.startle <= 0.
            && self.shake_fur <= 0.
        {
            1.
        } else {
            0.
        };
        let desk_tau = if desk_target > self.typing_desk_weight {
            0.35
        } else {
            0.22
        };
        self.typing_desk_weight += (desk_target - self.typing_desk_weight) * (1. - (-dt / desk_tau).exp());
        if self.typing_desk_weight < 0.005 {
            self.typing_desk_weight = 0.;
        }
        if held || self.fetching || !matches!(self.clip, Idle | Sit) {
            self.typing_pat = 0.;
        } else if self.typing_pat > 0. {
            self.typing_pat = (self.typing_pat - dt).max(0.);
        }
        if self.carry_note > 0. {
            // 跑动搬运期间放慢过期流速，让小猫能把纸条顺利叼到下次点击或打字位置。
            let decay = if matches!(self.clip, Walk | Run)
                && self.carry_note > CARRY_DROP_TAIL
                && self.carry_toss <= 0.
            {
                dt * 0.25
            } else {
                dt
            };
            self.carry_note = (self.carry_note - decay).max(0.);
            self.carry_clock += dt;
        }
        if self.carry_toss > 0. {
            self.carry_toss = (self.carry_toss - dt).max(0.);
        }
        if held || self.fetching || matches!(self.clip, Sleep | Spin | Loading) {
            self.power_perk = 0.;
        } else if self.power_perk > 0. {
            self.power_perk = (self.power_perk - dt).max(0.);
        }
        if self.pending_sulk
            && !held
            && !self.fetching
            && !self.lock_mode
            && self.grumpy <= 0.
            && matches!(self.clip, Idle | Sit)
        {
            self.pending_sulk = false;
            self.sulk_back = SULK_BACK_DUR;
            self.sulk_clock = 0.;
            self.sulk_coax = 0.;
            if self.clip == Idle {
                self.switch(Sit, 0.16);
            }
        }
        if self.sulk_back > 0. {
            if held || self.fetching || self.lock_mode || self.clip == Spin {
                self.sulk_back = 0.;
                self.sulk_coax = 0.;
            } else {
                self.sulk_clock += dt;
                self.sulk_back = (self.sulk_back - dt).max(0.);
            }
        }
        if self.fullscreen_retreat.is_some()
            && (!self.fullscreen || held || self.fetching || self.selection.is_some())
        {
            self.fullscreen_retreat = None;
        } else if self.fullscreen
            && self.fullscreen_retreat.is_none()
            && self.idle >= FULLSCREEN_IDLE_SECS
            && !held
            && !self.fetching
            && !self.lock_mode
            && self.selection.is_none()
            && self.sulk_back <= 0.
            && self.grumpy <= 0.
            && !matches!(self.clip, Spin | Sleep)
        {
            let cx = if self.chase.x < width * 0.5 {
                68.0
            } else {
                (width - 68.0).max(68.0)
            };
            let cy = (height - 34.0).max(60.0);
            self.fullscreen_retreat = Some((cx, cy));
            if matches!(self.clip, Sit | LieDown)
                && (cx - self.chase.x).hypot(cy - self.chase.y) > 18.
            {
                self.switch(Idle, 0.14);
            }
        }
        if self.reunion_pending
            && !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
        {
            self.reunion_pending = false;
            self.reunion = REUNION_DUR;
            self.cat_stretch = 0.;
            self.post_stretch_shake = false;
            self.layers.meow();
        }
        let prev_reunion = self.reunion;
        self.reunion = (self.reunion - dt).max(0.);
        if prev_reunion > 0.
            && self.reunion > 0.
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit)
        {
            let prev_p = 1. - prev_reunion / REUNION_DUR;
            let p = 1. - self.reunion / REUNION_DUR;
            if (prev_p < 0.36 && p >= 0.36) || (prev_p < 0.72 && p >= 0.72) {
                self.trigger_landing(0.75);
            }
        }
        self.notify_alert = (self.notify_alert - dt).max(0.);
        if let Some(h12) = self.chime_pending
            && !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
            && self.idle > 0.35
            && self.startle <= 0.
            && self.reunion <= 0.
            && self.fetch_celebrate <= 0.
        {
            self.chime_pending = None;
            self.chime_timer = HOUR_CHIME_DUR;
            self.chime_hour = h12;
            self.layers.meow();
        }
        self.chime_timer = (self.chime_timer - dt).max(0.);
        if !self.lock_mode && self.clip != Loading {
            self.work_idle_gap += dt;
            if self.work_idle_gap >= BREAK_IDLE_RESET_SECS || matches!(self.clip, Sleep) {
                self.active_work_secs = 0.;
                self.break_pending = false;
            } else if self.work_idle_gap < 30.0 {
                self.active_work_secs += dt;
                if self.active_work_secs >= BREAK_INTERVAL_SECS {
                    self.break_pending = true;
                    self.active_work_secs = 0.;
                }
            }
        }
        if self.break_remind > 0. {
            self.break_remind = (self.break_remind - dt).max(0.);
            self.break_clock += dt;
        }
        // 推进静音飞机耳/竖耳、甩尾漂移与深睡鼻涕泡时钟。
        let mute_target = if self.muted { 1. } else { 0. };
        self.mute_ears += (mute_target - self.mute_ears) * (1. - (-dt / 0.12).exp());
        if self.mute_ears < 0.005 {
            self.mute_ears = 0.;
        }
        self.mute_tilt = (self.mute_tilt - dt).max(0.);
        self.unmute_perk = (self.unmute_perk - dt).max(0.);
        self.drift = (self.drift - dt).max(0.);
        self.drift_cooldown = (self.drift_cooldown - dt).max(0.);
        self.wall_kick_cooldown = (self.wall_kick_cooldown - dt).max(0.);
        self.drop_leap_cooldown = (self.drop_leap_cooldown - dt).max(0.);
        if held || self.fetching || matches!(self.clip, Spin | Sleep) {
            self.wall_kick = 0.;
            self.drop_leap = 0.;
        } else {
            self.wall_kick = (self.wall_kick - dt).max(0.);
            self.drop_leap = (self.drop_leap - dt).max(0.);
        }
        if let Some((_, t)) = &mut self.bubble_pop {
            *t += dt;
            if *t >= 0.38 {
                self.bubble_pop = None;
            }
        }
        if self.clip == Sleep && !self.lock_mode {
            self.sleep_elapsed += dt;
            self.afternoon_roll_clock += dt;
            if self.sleep_elapsed > 2.2 {
                let cycle = (self.sleep_elapsed - 2.2) % 5.2;
                self.sleep_bubble_size = if cycle < 3.4 {
                    0.15 + 0.85 * (0.5 - 0.5 * (cycle * TAU / 3.4).cos())
                } else {
                    0.
                };
            } else {
                self.sleep_bubble_size = 0.;
            }
        } else {
            self.sleep_elapsed = 0.;
            self.sleep_bubble_size = 0.;
            self.afternoon_roll_clock = 0.;
        }
        self.shake_cooldown = (self.shake_cooldown - dt).max(0.);
        self.tease_cooldown = (self.tease_cooldown - dt).max(0.);
        self.dig_treasure_cooldown = (self.dig_treasure_cooldown - dt).max(0.);
        self.heixiu_poke_cooldown = (self.heixiu_poke_cooldown - dt).max(0.);
        self.paw_poke_cooldown = (self.paw_poke_cooldown - dt).max(0.);
        self.heixiu_cheer = (self.heixiu_cheer - dt).max(0.);
        self.yawn_cooldown = (self.yawn_cooldown - dt).max(0.);
        if held || self.fetching || !matches!(self.clip, Idle | Sit) {
            self.yawn_timer = 0.;
        } else {
            self.yawn_timer = (self.yawn_timer - dt).max(0.);
        }
        if held || matches!(self.clip, Sleep | LieDown | Spin) {
            self.landing_squash = 0.;
        } else if self.landing_squash > 0. {
            self.landing_squash = (self.landing_squash - dt).max(0.);
        }
        self.ball_stalk_cooldown = (self.ball_stalk_cooldown - dt).max(0.);
        if !self.fetching || held || self.clip == Spin {
            self.fetch_trick = None;
        } else if let Some((_, rem)) = &mut self.fetch_trick {
            *rem = (*rem - dt).max(0.);
            if *rem == 0. {
                self.fetch_trick = None;
            }
        }
        self.heixiu_swap_cooldown = (self.heixiu_swap_cooldown - dt).max(0.);
        if !self.fetching || !self.xiaohei || held || self.clip == Spin || self.lock_mode {
            if self.heixiu_swap.take().is_some() {
                self.opacity = 1.;
            }
        } else if let Some((idx, mut elapsed, mut swapped, mut old_world)) = self.heixiu_swap {
            elapsed += dt;
            if elapsed >= HEIXIU_SWAP_AT && !swapped {
                swapped = true;
                if let Some((bx, by)) = self.ball_target {
                    let s = scale.max(0.35);
                    let (old_x, old_y) = self.position(scale);
                    old_world = (old_x, old_y);
                    let (dx, dy) = (old_x - bx, old_y - by);
                    let len = dx.hypot(dy).max(1.0);
                    let land_x = (bx + dx / len * 56.0 * s).clamp(36.0, (width - 36.0).max(36.0));
                    let land_y = (by + dy / len * 56.0 * s).clamp(56.0, (height - 36.0).max(56.0));
                    self.chase.teleport_to(land_x, land_y, bx, by);
                    self.clearance = (0., 0.);
                    self.heixiu_pos[idx] = ((old_x - land_x) / s, (old_y - land_y) / s);
                    self.trigger_space_ring(0.40, true);
                    self.trigger_landing(0.65);
                }
            }
            self.heixiu_swap = if elapsed >= HEIXIU_SWAP_DUR {
                self.opacity = 1.;
                None
            } else {
                Some((idx, elapsed, swapped, old_world))
            };
        } else if !self.fetch_busy()
            && self.heixiu_swap_cooldown <= 0.
            && let Some((bx, by)) = self.ball_target
        {
            let (cat_x, cat_y) = self.position(scale);
            let screen_dist = (bx - cat_x).hypot(by - cat_y);
            if (85.0..=170.0).contains(&screen_dist) {
                let roll = roll_pct(71, 35);
                #[cfg(test)]
                let trigger = self.heixiu_swap_force || roll;
                #[cfg(not(test))]
                let trigger = roll;
                if trigger {
                    self.heixiu_swap = Some((0, 0., false, (cat_x, cat_y)));
                    self.heixiu_swap_cooldown = HEIXIU_SWAP_COOLDOWN;
                } else {
                    self.heixiu_swap_cooldown = 2.6;
                }
            }
        }
        if held || self.fetching || matches!(self.clip, Spin | Sleep | LieDown) {
            self.fetch_celebrate = 0.;
        } else if self.fetch_celebrate > 0. {
            self.fetch_celebrate = (self.fetch_celebrate - dt).max(0.);
        }
        self.startle_cooldown = (self.startle_cooldown - dt).max(0.);
        self.curious_cooldown = (self.curious_cooldown - dt).max(0.);
        self.post_startle_curious = (self.post_startle_curious - dt).max(0.);
        if self.flick_started.is_some_and(|t0| now - t0 > 0.095) {
            self.flick_armed = false;
            self.flick_started = None;
        }
        if held || self.fetching || self.clip == Spin {
            self.startle = 0.;
        } else if self.startle > 0. {
            self.startle = (self.startle - dt).max(0.);
            if self.startle == 0. {
                self.trigger_landing(0.95);
            }
        }
        if held || self.fetching || self.clip == Spin {
            self.bug_pounce = None;
        } else if let Some((t, _)) = &mut self.bug_pounce {
            *t += dt;
            if *t >= BUG_POUNCE_DUR {
                self.bug_pounce = None;
                self.clearance_sync = true;
                self.trigger_landing(1.0);
                if !self.lock_mode {
                    self.afterglow_lick = 0.55;
                }
            }
        }
        if held || self.fetching || matches!(self.clip, Spin | Sleep | LieDown) {
            self.selection = None;
            self.selection_side = None;
        }
        self.chase
            .set_drag_offset(if held { self.layers.offset() } else { 0. }, dt);
        let moved = std::mem::take(&mut self.moved_this_frame);
        self.idle = if moved
            || held
            || self.fetching
            || self.selection.is_some()
            || self.hunt.active()
            || self.easter.active()
            || self.bug_pounce.is_some()
            || self.scroll_react.active()
            || self.flurry > 0.
            || self.startle > 0.
            || self.shake_fur > 0.
            || self.cat_stretch > 0.
            || self.sneeze_timer > 0.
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
        if self.layers.calling() && !self.layers.busy() && !self.fetching {
            self.chase.face_meow(width, height);
        }
        let free = !held
            && !self.fetching
            && !self.layers.busy()
            && !self.layers.meowing()
            && !self.easter.active()
            && self.grumpy <= 0.;
        let prev_chase = (self.chase.x, self.chase.y);
        let was_turning = self.chase.turning();
        let speed = if matches!(self.clip, Spin | Sleep | LieDown | Sit)
            || self.clip == Wake && !self.fast_wake
            || self.hunt.locked().is_some() && free
            || self.easter.active()
            || self.bug_pounce.is_some()
            || self.butt_wiggle > 0.
            || self.butt_wiggle_pounce > 0.
            || self.fetch_trick_freezes_chase()
            || self.startle > 0.
            || ((self.shake_fur > 0. || self.cat_stretch > 0. || self.sneeze_timer > 0.)
                && (self.target.0 - self.chase.x).hypot(self.target.1 - self.chase.y) < 40.)
            || (self.grumpy > 0.
                && (self.target.0 - self.chase.x).hypot(self.target.1 - self.chase.y) < 150.)
            || self.sulk_back > 0.
        {
            if let Some(rect) = self.selection
                && self.clip == Sit
            {
                let (safe_x, safe_y) = self.selection_safe_point(rect, width, height, scale);
                if (safe_x - self.chase.x).hypot(safe_y - self.chase.y) > 8. {
                    self.switch(Idle, 0.14);
                }
            }
            self.chase.freeze(dt, now, scale);
            0.
        } else {
            // 划词/框选期间将追赶目标锁定到选区矩形外侧的安全位置，绝不踩进选区文字。
            if let Some(rect) = self.selection {
                let (safe_x, safe_y) = self.selection_safe_point(rect, width, height, scale);
                self.chase.moved(safe_x, safe_y, now);
            } else if let Some((cx, cy)) = self.fullscreen_retreat {
                if self.clip == Sit && (cx - self.chase.x).hypot(cy - self.chase.y) > 18. {
                    self.switch(Idle, 0.14);
                }
                self.chase.moved(cx, cy, now);
            } else if moved && !self.lock_mode && free && matches!(self.clip, Idle | Walk | Run) {
                // 普通桌面追逐才预判甩动。拖拽、锁屏和原地弹起继续走原来的输入时序。
                self.chase.anticipate_flick(dt, self.fast > 0.045);
            }
            let speed = self.chase.advance(
                dt,
                now,
                width,
                height,
                scale,
                self.idle > 0.5
                    && !self.play.active()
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
        self.brake_dust = (self.brake_dust - dt).max(0.);
        if self.prev_clip == Run && matches!(self.clip, Idle | Sit) {
            self.brake_dust = 0.32;
        }
        let was_brake_pivot = self.brake_pivot.is_some();
        let prev_display_yaw = self.yaw;
        let mut turn_lead_err = 0.0_f32;
        let mut gaze = (0., 0.);
        if let Some((_, _, x1, y1)) = self.selection {
            // 划词/框选期间转头盯住实时选区尖端，保持露出正脸或 3/4 侧脸。
            let (cat_x, cat_y) = self.position(scale);
            let (gx, gy) = (x1 - cat_x, (y1 - cat_y) / SIN);
            if gx.hypot(gy) > 10.0 {
                let raw_aim = gx.atan2(gy);
                let aim = raw_aim.clamp(-1.35, 1.35);
                let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
                let diff = (aim - cur).sin().atan2((aim - cur).cos());
                let step = diff * (1. - (-dt / 0.075).exp());
                cur = (cur + step).sin().atan2((cur + step).cos());
                self.stare_yaw = Some(cur);
                let look_yaw = (raw_aim - cur)
                    .sin()
                    .atan2((raw_aim - cur).cos())
                    .clamp(-0.65, 0.65);
                let pitch = (-(y1 - cat_y) / (100. * scale.max(0.35))).clamp(-0.8, 0.8);
                gaze = (look_yaw, pitch);
            }
            self.orbit_body_yaw = None;
            self.orbit_catching_up = false;
        } else if self.butt_wiggle > 0. || self.butt_wiggle_pounce > 0. {
            // 扭屁股蓄力与短扑期间固定盯住逗猫棒目标位置。
            let (cat_x, cat_y) = self.position(scale);
            let (gx, gy) = (
                self.wiggle_target.0 - cat_x,
                (self.wiggle_target.1 - cat_y) / SIN,
            );
            if gx.hypot(gy) > 10.0 {
                let aim = gx.atan2(gy).clamp(-1.25, 1.25);
                let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
                let diff = (aim - cur).sin().atan2((aim - cur).cos());
                cur = (cur + diff * (1. - (-dt / 0.06).exp()))
                    .sin()
                    .atan2((cur + diff * (1. - (-dt / 0.06).exp())).cos());
                self.stare_yaw = Some(cur);
            }
            self.orbit_body_yaw = None;
            self.orbit_catching_up = false;
        } else if self.sulk_back > 0. {
            // 背影生闷气期间转至背对视角（PI），强化小尺寸辨识度。
            let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
            let aim = PI;
            let diff = (aim - cur).sin().atan2((aim - cur).cos());
            let step = diff * (1. - (-dt / 0.11).exp());
            cur = (cur + step).sin().atan2((cur + step).cos());
            self.stare_yaw = Some(cur);
            self.brake_pivot = None;
        } else if let Some((cx, cy)) = self.fullscreen_retreat
            && (cx - self.chase.x).hypot(cy - self.chase.y) < 18.
            && move_speed < 18.
        {
            let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
            let aim = if cx < width * 0.5 { 0.42 } else { -0.42 };
            let diff = (aim - cur).sin().atan2((aim - cur).cos());
            let step = diff * (1. - (-dt / 0.16).exp());
            cur = (cur + step).sin().atan2((cur + step).cos());
            self.stare_yaw = Some(cur);
            self.brake_pivot = None;
        } else if free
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
                let raw_aim = gx.atan2(gy);
                let mut cur = self.stare_yaw.unwrap_or(self.chase.yaw);
                let max_aim = if self.cursor_shape == CursorShape::Text && self.scroll_react.active()
                {
                    // 在输入框悬停小鱼干时滚轮，把朝向收拢到前侧 ±60°，让眼神和帮划前爪不被背影遮挡。
                    1.05_f32
                } else {
                    // 停在特殊光标正下方时原地保持 3/4 侧身位（cos >= 0.315），靠歪头和眼神斜向上盯目标。
                    1.25_f32
                };
                let aim = if raw_aim.abs() > max_aim {
                    let side = if gx.abs() > 6.0 {
                        gx.signum()
                    } else if cur.abs() > 0.12 && PI - cur.abs() > 0.12 {
                        cur.signum()
                    } else if cat_x < width * 0.25 {
                        1.0
                    } else {
                        -1.0
                    };
                    side * max_aim
                } else {
                    raw_aim
                };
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
                let look_yaw = (raw_aim - cur)
                    .sin()
                    .atan2((raw_aim - cur).cos())
                    .clamp(-0.65, 0.65);
                let dy_screen = self.target.1 - cat_y;
                let pitch = (-dy_screen / (100. * scale.max(0.35))).clamp(-0.8, 0.8);
                gaze = (look_yaw, pitch);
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
        // 慢速绕着静坐小猫转圈时：头部先转动盯紧，等角度差积累到阈值后身子才小碎步跟转。
        if free
            && matches!(self.clip, Idle | Sit)
            && move_speed < 45.
            && !self.hunt.active()
            && self.bug_pounce.is_none()
            && self.stare_yaw.is_none()
            && self.nestle_circle <= 0.
            && self.butt_wiggle <= 0.
            && self.butt_wiggle_pounce <= 0.
        {
            let by = *self.orbit_body_yaw.get_or_insert(prev_display_yaw);
            let err = (self.chase.yaw - by).sin().atan2((self.chase.yaw - by).cos());
            if err.abs() >= 0.48 {
                self.orbit_catching_up = true;
            }
            if self.orbit_catching_up {
                let step = err * (1. - (-dt / 0.095).exp());
                let next_by = (by + step).sin().atan2((by + step).cos());
                self.orbit_body_yaw = Some(next_by);
                let rem = (self.chase.yaw - next_by)
                    .sin()
                    .atan2((self.chase.yaw - next_by).cos());
                turn_lead_err = rem;
                if rem.abs() < 0.06 {
                    self.orbit_catching_up = false;
                }
            } else {
                let creep = if err.abs() < 0.02 {
                    err
                } else {
                    err * (1. - (-dt / 0.95).exp())
                };
                let next_by = (by + creep).sin().atan2((by + creep).cos());
                self.orbit_body_yaw = Some(next_by);
                turn_lead_err = (self.chase.yaw - next_by)
                    .sin()
                    .atan2((self.chase.yaw - next_by).cos());
            }
        } else {
            self.orbit_body_yaw = None;
            self.orbit_catching_up = false;
        }
        let next_display_yaw = if self.clip == Spin {
            self.yaw
        } else {
            self.stare_yaw
                .or(self.orbit_body_yaw)
                .unwrap_or(self.chase.yaw)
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
        let landed = self.hunt.landed();
        self.hunt.update(
            &self.chase,
            self.target,
            scale,
            dt,
            self.behaviors.hunt
                && free
                && self.selection.is_none()
                && self.cursor_shape == CursorShape::Default
                && matches!(self.clip, Idle | Walk | Run)
                && focus.is_none()
                && !self.play.active()
                && (room || self.hunt.active()),
        );
        if !landed && self.hunt.landed() {
            self.trigger_landing(1.0);
        }
        if !landed && self.hunt.missed() {
            self.play.miss(now);
        }
        self.interact.update(
            self.cursor_shape,
            &self.chase,
            dt,
            free && self.selection.is_none()
                && !self.hunt.active()
                && matches!(self.clip, Idle | Sit | Walk | Run),
        );
        let busy_interact = self.interact.suppresses_idle()
            || !matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            );
        let scroll_paws_ok = matches!(
            self.cursor_shape,
            CursorShape::Default | CursorShape::Crosshair
        );
        let scroll_stationary = !held
            && !self.fetching
            && !self.layers.busy()
            && self.bug_pounce.is_none()
            && matches!(self.clip, Idle | Sit)
            && move_speed < 25.;
        let scroll_shaking_off = self.shake_fur > 0. || matches!(self.clip, Run | LieDown | Sleep);
        let pool = self.interact.drool_pool();
        if pool > 0.04 {
            let steps = (3.0 + pool * 10.0).round().max(3.0) as u32;
            self.wet_paws = self.wet_paws.max(steps);
        }
        let mound = self.scroll_react.dig_mound().map_or(0., |(m, _)| m);
        let coat = self.scroll_react.dirt_coat_level();
        if mound > 0.05 || coat > 0.25 {
            let steps = (3.0 + mound * 3.0 + coat * 2.0).round().max(3.0) as u32;
            self.dirt_paws = self.dirt_paws.max(steps);
        }
        // 深挖彩蛋：原地刨出较大土堆时偶尔挖出小鱼骨头（青耳小黑模式为薄荷灵珠），不阻塞土堆继续堆积。
        if self.dig_treasure.is_none()
            && self.dig_treasure_cooldown <= 0.
            && self.behaviors.easter
            && !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
            && scroll_stationary
            && mound >= 2.0
            && self.sneeze_timer <= 0.
            && self.shake_fur <= 0.
        {
            self.dig_treasure = Some((0., self.xiaohei));
            self.dig_treasure_cooldown = DIG_TREASURE_COOLDOWN;
        }
        if held
            || self.fetching
            || !matches!(self.clip, Idle | Sit)
            || moved
            || self.sneeze_timer > 0.
            || self.shake_fur > 0.
        {
            self.dig_treasure = None;
        } else if let Some((elapsed, _)) = &mut self.dig_treasure {
            *elapsed += dt;
            if *elapsed >= DIG_TREASURE_DUR {
                self.dig_treasure = None;
            }
        }
        self.scroll_react.update(
            dt,
            free && self.bug_pounce.is_none()
                && !self.hunt.active()
                && matches!(self.clip, Idle | Sit | Walk | Run),
            scroll_paws_ok,
            scroll_stationary,
            moved,
            scroll_shaking_off,
        );
        self.advance_play(dt, now, scale, free, room);
        let grooming = self.rest.update(
            self.behaviors.rest
                && free
                && self.selection.is_none()
                && !busy_interact
                && !self.play.active()
                && self.yawn_timer <= 0.
                && self.clip == Sit,
            dt,
        );
        let easter_busy = self.easter.update(
            self.clip,
            self.idle,
            dt,
            self.behaviors.easter
                && !held
                && self.selection.is_none()
                && !self.fetching
                && !self.layers.busy()
                && !self.layers.meowing()
                && !self.hunt.active()
                && !busy_interact
                && !self.play.active()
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
                    Sit if !self.lock_mode
                        && self.behaviors.rest
                        && self.yawn_armed
                        && self.yawn_timer <= 0.
                        && self.yawn_cooldown <= 0.
                        && !grooming
                        && !easter_busy
                        && !busy_interact
                        && self.idle > 1.85
                        && self.edge_perch.weight < 0.25
                        && self.vibe_weight < 0.25
                        && self.post_dig_shake <= 0.
                        && self.cat_stretch <= 0.
                        && self.sneeze_timer <= 0.
                        && self.shake_fur <= 0.
                        && self.reunion <= 0.
            && self.fetch_celebrate <= 0.
                        && self.nestle_circle <= 0.
                        && self.carry_note <= 0.
                        && self.break_remind <= 0.
                        && self.notify_alert <= 0.
                        && self.chime_timer <= 0.
                        && !self.layers.meowing()
                        && !self.layers.busy()
                        && self.paw_poke.is_none()
                        && !(self.fullscreen && self.fullscreen_retreat.is_none()) =>
                    {
                        self.yawn_armed = false;
                        self.yawn_timer = YAWN_DUR;
                        self.yawn_cooldown = YAWN_COOLDOWN;
                    }
                    Sit if !self.lock_mode
                        && !self.play.active()
                        && self.idle
                            > (if self.behaviors.rest {
                                if self.night_mode { 2.4 } else { 2.85 }
                            } else if self.night_mode {
                                1.6
                            } else {
                                2.2
                            } + self.sleep_jitter
                                - if self.low_battery { 0.5 } else { 0. })
                                .max(1.2)
                        && !grooming
                        && !easter_busy
                        && !busy_interact
                        && self.typing_desk_weight <= 0.15
                        && self.typing_pat <= 0.
                        && self.device_alert <= 0.
                        && self.power_perk <= 0.
                        && self.sulk_back <= 0.
                        && self.push_help_weight <= 0.15
                        && self.edge_perch.weight < 0.25
                        && self.vibe_weight < 0.25
                        && self.post_dig_shake <= 0.
                        && self.cat_stretch <= 0.
                        && self.sneeze_timer <= 0.
                        && self.carry_note <= 0.
                        && self.break_remind <= 0.
                        && self.nestle_circle <= 0.
                        && self.yawn_timer <= 0.
                        && self.butt_wiggle <= 0.
                        && self.butt_wiggle_pounce <= 0.
                        && self.dig_treasure.is_none()
                        && self.hold_stare_weight <= 0.05
                        && self.heixiu_poke.is_none()
                        && self.paw_poke.is_none()
                        && self.selection.is_none()
                        && !(self.fullscreen && self.fullscreen_retreat.is_none()) =>
                    {
                        if self.behaviors.rest && self.nestle_armed {
                            self.nestle_armed = false;
                            self.nestle_circle = NESTLE_CIRCLE_DUR;
                            self.nestle_dir = -self.nestle_dir;
                        } else {
                            self.switch(LieDown, 0.12);
                        }
                    }
                    LieDown if done => self.switch(Sleep, 0.05),
                    Wake if self.fast_wake && self.phase >= RISE_AT => self.switch(Idle, 0.18),
                    Wake if done => {
                        let calm = !self.fast_wake;
                        self.switch(Idle, 0.05);
                        if calm && !self.lock_mode && !self.reunion_pending {
                            self.cat_stretch = CAT_STRETCH_DUR;
                            self.post_stretch_shake = self.shake_cooldown <= 0.;
                            if self.time_period == TimePeriod::Morning && !self.morning_greeted {
                                self.post_stretch_greet = true;
                            }
                        } else if calm && self.shake_cooldown <= 0. && !self.reunion_pending {
                            self.trigger_shake_fur();
                        }
                    }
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
        // 把锁屏捂眼纳入原有姿势过渡，移开指针时从上帧爪高和速度自然落地。
        if self.lock_mode && self.clip == Sit {
            lock_pose::cover_eyes(&mut frame, self.idle as f32, next_display_yaw);
        }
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
        // 7. 飞扑、扑入、彩蛋、生气和微动作只应用于绘制副本，不写回足底或步态。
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
            dt,
        );
        if self.clip == Loading {
            return Loading.frame(self.phase).solve().project(-0.47);
        }
        if self.clip != Spin {
            self.yaw = self
                .stare_yaw
                .or(self.orbit_body_yaw)
                .unwrap_or(self.chase.yaw);
        }
        frame.yaw += self.yaw;
        if let Some((pose, fade)) = &mut self.intro
            && fade.apply(&mut frame, *pose, *pose, dt, dt)
        {
            self.intro = None;
        }
        self.apply_avoid_step(&mut frame);
        self.apply_bug_pounce(&mut frame);
        self.hunt.apply(&mut frame);
        if self.hunt.landed() && (self.clearance.0 != 0. || self.clearance.1 != 0.) {
            self.clearance = (0., 0.);
            self.post_click_hold = true;
            self.click_anchor = self.target;
        }
        let mut prop = self.easter.apply(&mut frame, self.yaw, self.night_mode);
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
        if self.sprint_weight > 0.45 && self.clip == Run {
            self.sprint_stamina = (self.sprint_stamina + dt).min(2.5);
        } else if matches!(self.clip, Walk | Run) && move_speed > 90. {
            self.sprint_stamina = (self.sprint_stamina - dt * 0.25).max(0.);
        } else if self.sprint_stamina >= 0.55
            && !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
            && move_speed < 45.
        {
            self.post_sprint = POST_SPRINT_DUR;
            self.post_sprint_intensity = ((self.sprint_stamina - 0.35) / 1.2).clamp(0.45, 1.0);
            self.sprint_stamina = 0.;
        } else if matches!(self.clip, Sleep | LieDown | Spin) || held || self.fetching {
            self.sprint_stamina = 0.;
        }
        if held
            || self.fetching
            || matches!(self.clip, Sleep | LieDown | Spin)
            || (self.clip == Run && move_speed > 120.)
        {
            self.post_sprint = 0.;
        } else if self.post_sprint > 0. {
            self.post_sprint = (self.post_sprint - dt).max(0.);
        }
        let breath_boost = if self.post_sprint > 0. && matches!(self.clip, Idle | Sit) {
            smooth((self.post_sprint / POST_SPRINT_DUR).min(1.)) * self.post_sprint_intensity
        } else {
            0.
        };
        self.details.set_breath_boost(breath_boost);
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
                && !self.easter.active()
                && self.bug_pounce.is_none()
                && (!busy_interact || self.cursor_shape == CursorShape::Text)
                && self.grumpy <= 0.,
        );
        if !held && !self.layers.busy() && self.bug_pounce.is_none() {
            let scroll_paws_ok = matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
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
        // 更新与叠加屏幕边缘扒边/趴任务栏、听歌踩点晃脑、连点左右喵喵拳及深夜微垂眼皮。
        let edge_target = if !self.lock_mode
            && !self.play.active()
            && free
            && !grooming
            && !easter_busy
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && matches!(self.clip, Idle | Sit)
            && move_speed < 25.
            && !self.scroll_react.active()
            && !self.turn_motion.active()
            && !self.hunt.active()
            && self.bug_pounce.is_none()
            && self.flurry <= 0.
            && self.startle <= 0.
            && self.shake_fur <= 0.
            && self.curious <= 0.
            && self.reunion <= 0.
            && self.fetch_celebrate <= 0.
            && self.cat_stretch <= 0.
            && self.nestle_circle <= 0.
            && self.yawn_timer <= 0.
            && self.butt_wiggle <= 0.
            && self.butt_wiggle_pounce <= 0.
            && self.dig_treasure.is_none()
            && self.hold_stare_weight <= 0.05
            && self.selection.is_none()
            && self.notify_alert <= 0.
        {
            let (px, py) = self.target;
            let (cx, cy) = self.position(scale);
            if height - py < 56. || height - cy < 62. {
                EdgeKind::Bottom
            } else if py < 48. || cy < 58. {
                EdgeKind::Top
            } else if px < 48. || cx < 56. {
                EdgeKind::Left
            } else if width - px < 48. || width - cx < 56. {
                EdgeKind::Right
            } else {
                EdgeKind::None
            }
        } else {
            EdgeKind::None
        };
        self.edge_perch.update(dt, edge_target);
        if !held && self.bug_pounce.is_none() && matches!(self.clip, Idle | Sit) {
            self.edge_perch.apply(&mut frame);
        }
        let vibe_ok = !self.lock_mode
            && self.audio_playing
            && !self.play.active()
            && free
            && !grooming
            && !easter_busy
            && self.edge_perch.kind == EdgeKind::None
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && matches!(self.clip, Idle | Sit)
            && move_speed < 25.
            && !self.scroll_react.active()
            && !self.hunt.active()
            && self.bug_pounce.is_none()
            && self.flurry <= 0.
            && self.startle <= 0.
            && self.shake_fur <= 0.
            && self.curious <= 0.;
        let vibe_target = if vibe_ok { 1. } else { 0. };
        let vibe_tau = if vibe_target > self.vibe_weight {
            0.22
        } else {
            0.14
        };
        self.vibe_weight += (vibe_target - self.vibe_weight) * (1. - (-dt / vibe_tau).exp());
        if self.vibe_weight > 0.45 && self.audio_playing {
            self.was_vibing = true;
        }
        // 音乐突然暂停：踩点戛然而止并轻歪头冒个问号。
        if !self.audio_playing && self.was_vibing {
            self.was_vibing = false;
            if !self.lock_mode
                && free
                && matches!(self.clip, Idle | Sit)
                && self.curious <= 0.
                && self.curious_cooldown <= 0.
                && self.startle <= 0.
                && self.shake_fur <= 0.
            {
                self.curious = 1.0;
                self.curious_side = if self.yaw >= 0. { 1. } else { -1. };
                self.curious_cooldown = 12.0;
            }
        }
        if self.vibe_weight < 0.005 {
            self.vibe_weight = 0.;
            if !vibe_ok {
                self.vibe_clock = 0.;
            }
        } else {
            self.vibe_clock += dt;
            let night_soft = if self.night_mode { 0.55 } else { 1.0 };
            let vw = smooth(self.vibe_weight) * night_soft;
            // 约 112 BPM 轻松踩点晃脑：强化全身轻弹与大摆尾，确保 0.55 小尺寸下也清晰可见。
            let beat = self.vibe_clock * TAU * 1.86;
            let nod = beat.sin();
            let sway = (beat * 0.5).sin();
            let bounce = (nod * 0.5 + 0.5).powf(1.4);
            frame.chest.1 += 2.6 * bounce * vw;
            frame.pelvis.1 += 1.4 * bounce * vw;
            frame.chest_roll += 0.09 * sway * vw;
            frame.angles.1 += 0.14 * nod * vw;
            frame.angles.2 += 0.11 * sway * vw;
            frame.head.1 -= 1.8 * nod.max(0.) * vw;
            frame.ears[0] += 0.24 * nod.max(0.) * vw;
            frame.ears[2] += 0.24 * (-nod).max(0.) * vw;
            frame.face[0] *= 1. - 0.25 * vw;
            frame.face[1] = frame.face[1].max(0.45 * vw);
            frame.tail[2] += 0.16 * nod.abs() * vw;
            frame.tail[3] += 0.62 * sway * vw;
        }
        if self.flurry > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let fw = smooth((self.flurry / 0.15).min(1.));
            for i in 0..2 {
                let (s, c) = (self.flurry_phase + if i == 0 { 0. } else { PI }).sin_cos();
                let lift = 0.5 + 0.5 * s;
                frame.paws[i].1 += (14.0 + 16.0 * lift) * fw;
                frame.paws[i].2 += (20.0 + 9.0 * c) * fw;
                frame.curl[i] = frame.curl[i].max((0.45 + 0.45 * lift) * fw);
            }
            frame.chest.2 += 5.5 * fw;
            frame.chest_roll += 0.16 * self.flurry_phase.sin() * fw;
            frame.pupil = frame.pupil.max(0.95 * fw);
            for i in [0, 2] {
                frame.ears[i] += 0.28 * fw;
            }
            frame.tail[3] += 0.65 * self.flurry_phase.cos() * fw;
        }
        if (self.night_mode || self.time_period == TimePeriod::Afternoon)
            && self.clip == Sit
            && self.idle > 0.8
            && !self.scroll_react.active()
        {
            frame.face[0] *= if self.night_mode { 0.84 } else { 0.92 };
        }
        // 联动 1：刨坑沾满土星子且停滚 0.65s 后，在波浪抖毛与打喷嚏抹鼻子间交替清理。
        if !self.lock_mode
            && self.behaviors.easter
            && free
            && matches!(self.clip, Idle | Sit)
            && !self.scroll_react.active()
            && self.scroll_react.dirt_coat_level() > 0.48
            && self.shake_fur <= 0.
            && self.sneeze_timer <= 0.
            && self.cat_stretch <= 0.
            && self.shake_cooldown <= 0.
            && self.startle <= 0.
        {
            self.post_dig_shake += dt;
            if self.post_dig_shake >= 0.65 {
                let do_sneeze = self.post_dig_next.take().unwrap_or_else(|| roll_pct(29, 50));
                if !do_sneeze {
                    self.trigger_shake_fur();
                } else {
                    self.trigger_dust_sneeze();
                }
                self.post_dig_shake = 0.;
            }
        } else {
            self.post_dig_shake = 0.;
        }
        // 久坐满 45 分钟后趁空闲停顿示范伸大懒腰并冒出迷你小茶杯提醒喝水。
        if self.break_pending
            && !self.lock_mode
            && free
            && matches!(self.clip, Idle | Sit)
            && self.idle > 1.2
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && !grooming
            && !easter_busy
            && !busy_interact
            && !self.scroll_react.active()
            && self.startle <= 0.
            && self.shake_fur <= 0.
            && self.sneeze_timer <= 0.
            && self.cat_stretch <= 0.
        {
            self.break_remind = BREAK_REMIND_DUR;
            self.break_pending = false;
            self.break_clock = 0.;
            self.cat_stretch = CAT_STRETCH_DUR;
            self.post_stretch_shake = false;
        }
        // 联动 2：突然甩鼠弹吓后追上光标停稳，歪头冒个问号确认“刚才啥吓我一跳”。
        if self.post_startle_curious > 0.
            && self.startle <= 0.
            && free
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
            && move_speed < 25.
            && !self.chase.dashing()
            && self.curious <= 0.
            && self.shake_fur <= 0.
        {
            self.curious = 1.05;
            self.curious_side = if self.yaw >= 0. { 1. } else { -1. };
            self.post_startle_curious = 0.;
        }
        // 走跑途中切到 Wait/Resize/Move 时，等停稳后再补触发歪头问号。
        if self.pending_curious
            && !self.lock_mode
            && free
            && matches!(self.clip, Idle | Sit)
            && move_speed < 35.
            && self.startle <= 0.
            && self.shake_fur <= 0.
            && self.curious <= 0.
        {
            self.curious = 1.15;
            self.curious_side = if self.yaw >= 0. { 1. } else { -1. };
            self.curious_cooldown = 9.0;
            self.pending_curious = false;
        }
        // 刷新短时间窗甩鼠弹吓布防状态（不在活跃时间窗内清掉）。
        let can_arm_flick = !self.lock_mode
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit)
            && self.idle > 0.4
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && self.startle <= 0.
            && self.startle_cooldown <= 0.
            && self.grumpy <= 0.;
        if can_arm_flick && !self.flick_armed {
            self.flick_armed = true;
            self.flick_origin = self.target;
            self.flick_started = None;
        } else if !can_arm_flick && self.flick_started.is_none() {
            self.flick_armed = false;
        }
        // 桌面坐稳发呆时偶发波浪抖毛（锁屏屏蔽，时间窗口早于 Sit -> LieDown）。
        if !self.lock_mode
            && self.clip == Sit
            && now > 8.0
            && self.idle > 2.35
            && self.behaviors.easter
            && self.shake_fur <= 0.
            && self.shake_cooldown <= 0.
            && free
            && !grooming
            && !easter_busy
            && !busy_interact
            && !self.play.active()
            && !self.scroll_react.active()
            && self.startle <= 0.
            && self.yawn_timer <= 0.
            && self.flurry <= 0.
            && self.edge_perch.kind == EdgeKind::None
            && self.vibe_weight < 0.05
        {
            self.shake_fur = 0.62;
            self.shake_cooldown = 25.0;
        }
        // 桌面坐稳后将双爪收进胸下，锁屏时前爪留给捂眼和偷看。
        let loaf_ok = !self.lock_mode
            && self.clip == Sit
            && self.idle > if self.night_mode {
                0.45
            } else if self.time_period == TimePeriod::Afternoon {
                0.50
            } else {
                0.65
            }
            && free
            && !grooming
            && !easter_busy
            && !busy_interact
            && !self.scroll_react.active()
            && !self.turn_motion.active()
            && self.flurry <= 0.
            && self.vibe_weight < 0.05
            && self.edge_perch.kind == EdgeKind::None
            && self.startle <= 0.
            && self.shake_fur <= 0.
            && self.cat_stretch <= 0.
            && self.sneeze_timer <= 0.
            && self.break_remind <= 0.
            && self.nestle_circle <= 0.
            && self.yawn_timer <= 0.
            && self.butt_wiggle <= 0.
            && self.butt_wiggle_pounce <= 0.
            && self.dig_treasure.is_none()
            && self.hold_stare_weight <= 0.05
            && self.selection.is_none()
            && self.reunion <= 0.
            && self.fetch_celebrate <= 0.
            && self.chime_timer <= 0.
            && self.notify_alert <= 0.
            && self.curious <= 0.
            && !self.play.active();
        let loaf_target = if loaf_ok { 1. } else { 0. };
        let loaf_tau = if loaf_target > self.loaf_weight {
            if self.night_mode { 0.20 } else { 0.24 }
        } else {
            0.10
        };
        self.loaf_weight += (loaf_target - self.loaf_weight) * (1. - (-dt / loaf_tau).exp());
        if self.loaf_weight < 0.005 {
            self.loaf_weight = 0.;
        }
        if self.loaf_weight > 0. {
            self.loaf_clock += dt;
            if self.clip == Sit {
                let lw = smooth(self.loaf_weight);
                frame.paws[0] = frame.paws[0].mix(Point(4.5, 1.5, 4.0), lw);
                frame.paws[1] = frame.paws[1].mix(Point(-4.5, 1.5, 4.0), lw);
                frame.curl[0] = frame.curl[0].max(0.88 * lw);
                frame.curl[1] = frame.curl[1].max(0.88 * lw);
                frame.paws[2] = frame.paws[2].mix(Point(6.8, 1.5, -5.5), 0.55 * lw);
                frame.paws[3] = frame.paws[3].mix(Point(-6.8, 1.5, -5.5), 0.55 * lw);
                frame.chest.1 -= 3.2 * lw;
                frame.pelvis.1 -= 1.8 * lw;
                frame.head.1 -= 2.4 * lw;
                frame.angles.1 += 0.06 * lw;
                frame.face[0] *= 1. - 0.35 * lw;
                let ear_flick = (self.loaf_clock * 2.1).sin().max(0.).powi(8) * 0.24;
                let tail_flick = (self.loaf_clock * 1.45).sin().max(0.).powi(5) * 0.40;
                frame.ears[0] += ear_flick * lw;
                frame.tail[3] += tail_flick * lw;
                frame.shadow[0] = (frame.shadow[0] * (1. + 0.14 * lw)).min(1.35);
                frame.shadow[1] = (frame.shadow[1] * (1. + 0.12 * lw)).min(1.25);
            }
        }
        // 睡醒或久坐提醒的招牌“伸大懒腰”：压低胸口、前爪前伸、屁股高翘、尾巴弯成问号。
        if self.cat_stretch > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.cat_stretch / CAT_STRETCH_DUR;
            let w = smooth(p / 0.18) * (1. - smooth((p - 0.78) / 0.22));
            let hold = (PI * p).sin().max(0.);
            frame.pelvis = frame.pelvis.mix(Point(0., 36. + 5. * hold, -11.), w);
            frame.chest = frame
                .chest
                .mix(Point(0., 9. - 3. * hold, 18. + 3. * hold), w);
            frame.head = frame
                .head
                .mix(Point(0., 29. - 4. * hold, 31. + 2. * hold), w);
            frame.angles = frame.angles.mix(Point(0.06, -0.24, 0.), w);
            frame.paws[0] = frame.paws[0].mix(Point(10., 0., 46. + 5. * hold), w);
            frame.paws[1] = frame.paws[1].mix(Point(-10., 0., 46. + 5. * hold), w);
            frame.paws[2] = frame.paws[2].mix(Point(11., 0., -12.), w);
            frame.paws[3] = frame.paws[3].mix(Point(-11., 0., -12.), w);
            frame.tail[0] += 1.25 * w;
            frame.tail[2] += 1.48 * w;
            frame.tail[1] *= 1. - 0.85 * w;
            frame.tail[3] *= 1. - 0.85 * w;
            frame.face[0] *= 1. - 0.88 * w;
            frame.face[1] = frame.face[1].max(0.85 * w);
        }
        // 刨坑沾灰“阿嚏”打喷嚏：吸气仰头 -> 喷嚏前冲震散土星子 -> 前爪抹两下鼻子。
        if self.sneeze_timer > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let t = DUST_SNEEZE_DUR - self.sneeze_timer;
            let inhale = smooth(t / 0.42) * (1. - smooth((t - 0.42) / 0.12));
            let burst_p = ((t - 0.46) / 0.30).clamp(0., 1.);
            let burst = if (0.46..0.76).contains(&t) {
                (PI * burst_p).sin()
            } else {
                0.
            };
            let squint = smooth(t / 0.34) * (1. - smooth((t - 0.72) / 0.22));
            frame.angles.1 += -0.42 * inhale + 0.50 * burst;
            frame.head.1 += 4.5 * inhale;
            frame.head.2 += 7.5 * burst;
            frame.root.1 += 11. * burst;
            frame.ears[0] += 0.22 * inhale - 0.44 * burst;
            frame.ears[2] += 0.22 * inhale - 0.44 * burst;
            frame.face[0] *= 1. - 0.90 * squint;
            frame.face[10] = frame.face[10].max(0.85 * burst);
            if (0.46..0.76).contains(&t) {
                self.scroll_react.blast_dirt(dt);
                if prop.is_none() {
                    prop = Some(Prop::Sneeze { progress: burst_p });
                }
            }
            if t > 0.76 {
                let wt = ((t - 0.76) / 0.79).clamp(0., 1.);
                let wipe_w = smooth(wt / 0.18) * (1. - smooth((wt - 0.78) / 0.22));
                let wipe_osc = (wt * TAU * 2.0).sin();
                let wipe_arc = 0.5 + 0.5 * wipe_osc;
                frame.paws[0] = frame.paws[0].mix(
                    Point(7. + 4.5 * wipe_osc, 37. + 4.5 * wipe_arc, 24.),
                    wipe_w,
                );
                frame.curl[0] = frame.curl[0].max(0.45 * wipe_w);
                frame.angles.2 += 0.16 * wipe_w;
                frame.face[0] *= 1. - 0.55 * wipe_w;
                frame.face[1] = frame.face[1].max(0.55 * wipe_w);
            }
        }
        // 打字节拍监工：耳朵和尾尖轻跟敲击频率打拍子，高强度停手后轻轻吐口气。
        if self.typing_energy > 0.02
            && !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
            && self.startle <= 0.
            && self.shake_fur <= 0.
            && self.cat_stretch <= 0.
            && self.sneeze_timer <= 0.
            && self.flurry <= 0.
        {
            let te = self.typing_energy;
            let beat = self.typing_phase.sin();
            let nod = (self.typing_phase * 0.5).sin();
            frame.ears[0] += 0.20 * beat * te;
            frame.ears[2] -= 0.16 * beat * te;
            frame.tail[3] += 0.34 * beat * te;
            frame.angles.1 += 0.06 * nod * te;
            frame.pupil = frame.pupil.max(0.55 * te);
        }
        if self.typing_sigh > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let sp = 1. - self.typing_sigh / 0.95;
            let sw = smooth(sp / 0.22) * (1. - smooth((sp - 0.65) / 0.35));
            frame.angles.1 -= 0.18 * sw;
            frame.chest.1 += 2.2 * sw;
            frame.face[0] *= 1. - 0.68 * sw;
            frame.face[1] = frame.face[1].max(0.65 * sw);
            frame.face[10] = frame.face[10].max(0.46 * sw);
            frame.tail[3] += 0.18 * (sp * PI).sin();
        }
        // 连续打字超过 6s 进入趴桌监工态，停手瞬间轻抬前爪虚拍两下表示点赞。
        if self.typing_desk_weight > 0.02
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit)
        {
            let dw = smooth(self.typing_desk_weight);
            let beat = self.typing_phase.sin();
            frame.chest.1 -= 8.5 * dw;
            frame.head.1 -= 7.5 * dw;
            frame.head.2 += 5.5 * dw;
            frame.angles.1 += 0.16 * dw;
            for i in 0..2 {
                frame.paws[i].2 += 12.0 * dw;
                frame.curl[i] = frame.curl[i].max(0.55 * dw);
            }
            frame.pupil = frame.pupil.max(0.75 * dw);
            frame.tail[3] += 0.42 * beat * dw;
        }
        if self.typing_pat > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.typing_pat / 0.42;
            let tap = (p * TAU * 2.0).sin().max(0.) * smooth(p / 0.15) * (1. - smooth((p - 0.80) / 0.20));
            frame.paws[0].1 += 14.0 * tap;
            frame.paws[0].2 += 16.0 * tap;
            frame.curl[0] = frame.curl[0].max(0.45 * tap);
            frame.face[1] = frame.face[1].max(0.60 * tap);
        }
        // 拖动窗口（Move + 左键移动）时压低重心伸双爪帮忙推，松手后甩尾庆祝。
        let push_active = !self.lock_mode
            && !held
            && !self.fetching
            && self.cursor_shape == CursorShape::Move
            && self.left_down
            && move_speed > 20.
            && matches!(self.clip, Idle | Sit | Walk | Run);
        if !self.left_down && self.push_help_weight > 0.35 && self.push_release_flick <= 0. {
            self.push_release_flick = 0.32;
        }
        let push_tau = if push_active { 0.09 } else { 0.14 };
        self.push_help_weight +=
            ((if push_active { 1. } else { 0. }) - self.push_help_weight) * (1. - (-dt / push_tau).exp());
        if self.push_help_weight < 0.005 {
            self.push_help_weight = 0.;
        }
        if self.push_help_weight > 0.02 {
            self.push_help_phase += dt * 11.5;
            let pw = smooth(self.push_help_weight);
            let s = self.push_help_phase.sin();
            let c = self.push_help_phase.cos();
            frame.chest.1 -= 5.5 * pw;
            frame.chest.2 += 6.5 * pw;
            frame.head.1 -= 4.0 * pw;
            frame.head.2 += 5.0 * pw;
            frame.pelvis.1 -= 2.5 * pw;
            frame.angles.1 += 0.20 * pw;
            frame.paws[0].1 += (9.0 + 4.5 * s) * pw;
            frame.paws[0].2 += (18.0 + 4.0 * c) * pw;
            frame.paws[1].1 += (9.0 - 4.5 * s) * pw;
            frame.paws[1].2 += (18.0 - 4.0 * c) * pw;
            frame.curl[0] = frame.curl[0].max(0.35 * pw);
            frame.curl[1] = frame.curl[1].max(0.35 * pw);
            frame.tail[3] += 0.45 * s * pw;
        }
        if self.push_release_flick > 0. {
            self.push_release_flick = (self.push_release_flick - dt).max(0.);
            let fp = 1. - self.push_release_flick / 0.32;
            let fw = (PI * fp).sin().max(0.);
            frame.tail[0] += 0.35 * fw;
            frame.tail[3] += 0.65 * (fp * TAU * 1.5).sin() * fw;
            frame.face[1] = frame.face[1].max(0.55 * fw);
        }
        // 嘴边叼小纸条期间轻抿嘴并微微竖耳；抛出瞬间用力点头向前抛纸条并轻摇尾尖。
        if self.carry_toss > 0. && !held && matches!(self.clip, Idle | Sit | Walk | Run) {
            let tp = (1. - self.carry_toss / CARRY_TOSS_DUR).clamp(0., 1.);
            let bow = (PI * (tp / 0.48).min(1.)).sin();
            let nod = (PI * ((tp - 0.35) / 0.65).clamp(0., 1.)).sin();
            frame.angles.1 += 0.36 * bow;
            frame.head.2 += 6.5 * bow;
            frame.ears[0] += 0.20 * nod;
            frame.ears[2] += 0.20 * nod;
            frame.face[1] = frame.face[1].max(0.55 * nod);
            frame.tail[3] += 0.55 * (tp * TAU * 2.0).sin();
        } else if self.carry_note > 0. && !held && matches!(self.clip, Idle | Sit | Walk | Run) {
            frame.ears[0] += 0.09;
            frame.ears[2] += 0.09;
            if !self.layers.meowing() {
                frame.face[10] *= 0.25;
            }
        }
        // 插上电源瞬间精神一振、耳竖尾扬；低电量坐姿轻垂双耳微困。
        if self.power_perk > 0. && !held && matches!(self.clip, Idle | Sit | Walk | Run) {
            let p = (1. - self.power_perk / POWER_PERK_DUR).clamp(0., 1.);
            let w = smooth(p / 0.16) * (1. - smooth((p - 0.72) / 0.28));
            frame.ears[0] += 0.36 * w;
            frame.ears[2] += 0.36 * w;
            frame.root.1 += 6.5 * (PI * (p / 0.45).min(1.)).sin() * w;
            frame.tail[0] += 0.45 * w;
            frame.tail[3] += 0.52 * (p * TAU * 2.5).sin() * w;
        } else if self.low_battery
            && self.clip == Sit
            && !held
            && self.sulk_back <= 0.
            && self.grumpy <= 0.
            && self.device_alert <= 0.
        {
            frame.ears[0] -= 0.16;
            frame.ears[2] -= 0.16;
            frame.face[0] *= 0.86;
        }
        // 背影生闷气：微弓肩背垂耳，尾巴尖不耐烦地一下下拍地。
        if self.sulk_back > 0. && !held {
            let w = smooth((SULK_BACK_DUR - self.sulk_back) / 0.25)
                * smooth(self.sulk_back / 0.30);
            frame.angles.1 += 0.14 * w;
            frame.ears[0] -= 0.30 * w;
            frame.ears[2] -= 0.30 * w;
            let thump = ((self.sulk_clock * 3.8).sin().max(0.)).powi(3);
            frame.tail[0] -= 0.45 * thump * w;
            frame.tail[3] += 0.58 * (self.sulk_clock * 1.9).sin() * w;
        }
        // 奔跑与拐弯的全身惯性：速度压耳伏身 + 转弯角速度驱动大幅甩尾与侧倾。
        let dyaw = (self.yaw - self.prev_yaw)
            .sin()
            .atan2((self.yaw - self.prev_yaw).cos());
        self.prev_yaw = self.yaw;
        let inst_rate = if matches!(self.clip, Walk | Run) {
            (dyaw / dt.max(0.001)).clamp(-6.5, 6.5)
        } else {
            0.
        };
        self.turn_rate += (inst_rate - self.turn_rate) * (1. - (-dt / 0.08).exp());
        if !held
            && !self.lock_mode
            && matches!(self.clip, Walk | Run)
            && self.drift <= 0.
            && self.layers.strike_progress().is_none()
        {
            let speed_norm = ((move_speed - 70.) / 240.).clamp(0., 1.);
            let lean = (self.turn_rate / 4.0).clamp(-1., 1.) * (0.35 + 0.65 * speed_norm);
            if speed_norm > 0.02 || lean.abs() > 0.02 {
                if lean.abs() > 0.05 {
                    frame.roll += 0.18 * lean;
                    frame.chest_roll += 0.14 * lean;
                }
                frame.ears[0] -= 0.26 * speed_norm;
                frame.ears[2] -= 0.26 * speed_norm;
                frame.ears[1] += 0.16 * speed_norm;
                frame.ears[3] += 0.16 * speed_norm;
                frame.tail[0] += 0.28 * speed_norm;
                frame.tail[1] -= 0.72 * lean;
                frame.tail[3] -= 0.95 * lean;
            }
            let sprinting = self.clip == Run && move_speed > 205.;
            let sp_target = if sprinting { 1. } else { 0. };
            let sp_tau = if sprinting { 0.22 } else { 0.14 };
            self.sprint_weight += (sp_target - self.sprint_weight) * (1. - (-dt / sp_tau).exp());
            if self.sprint_weight < 0.005 {
                self.sprint_weight = 0.;
            }
            if self.sprint_weight > 0.02 {
                let sw = smooth(self.sprint_weight);
                let gallop = (self.phase * TAU).sin();
                frame.pitch += 0.09 * gallop * sw;
                frame.head.2 += 3.2 * sw;
                frame.pelvis.2 -= 2.4 * sw;
                frame.tail[0] -= 0.22 * sw;
                frame.tail[2] -= 0.18 * sw;
            }
        } else {
            self.sprint_weight *= (-dt / 0.12).exp();
            if self.sprint_weight < 0.005 {
                self.sprint_weight = 0.;
            }
        }
        // 高速 180° 急折返甩尾漂移：外倾压耳 + 尾扫平衡 + 强力扬尘。
        if self.clip == Run && move_speed > 175. {
            let v = self.chase.velocity();
            let (vx, vy) = (v.0, v.1 * SIN);
            let len = vx.hypot(vy);
            if len > 10. {
                let (nx, ny) = (vx / len, vy / len);
                self.travel_dir.0 += (nx - self.travel_dir.0) * (1. - (-dt / 0.08).exp());
                self.travel_dir.1 += (ny - self.travel_dir.1) * (1. - (-dt / 0.08).exp());
            }
        } else if move_speed < 40. && self.drift <= 0. {
            self.travel_dir = (0., 0.);
        }
        // 左右屏边蹬墙折返跑酷：冲向边缘后立刻反向甩回时侧身蹬墙起跳借力弹射。
        if !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Walk | Run)
            && move_speed > 135.
            && self.wall_kick <= 0.
            && self.wall_kick_cooldown <= 0.
            && self.drift <= 0.
        {
            let to_x = self.target.0 - self.chase.x;
            let near_left =
                self.chase.x <= 115.0 && self.travel_dir.0 < -0.35 && to_x > 65.0 * scale;
            let near_right =
                self.chase.x >= width - 115.0 && self.travel_dir.0 > 0.35 && to_x < -65.0 * scale;
            if near_left || near_right {
                self.wall_kick = WALL_KICK_DUR;
                self.wall_kick_cooldown = WALL_KICK_COOLDOWN;
                self.wall_kick_side = if near_left { -1.0 } else { 1.0 };
                self.drift_cooldown = 0.8;
                self.trigger_landing(0.75);
                if self.xiaohei {
                    self.trigger_space_ring(0.32, true);
                }
            }
        }
        if self.wall_kick > 0. && !held && !self.fetching && matches!(self.clip, Walk | Run | Idle) {
            let p = (1. - self.wall_kick / WALL_KICK_DUR).clamp(0., 1.);
            let bank = smooth(p / 0.16) * (1. - smooth((p - 0.45) / 0.30));
            let arc = (PI * ((p - 0.14) / 0.74).clamp(0., 1.)).sin().max(0.);
            let side = self.wall_kick_side;
            frame.roll += 0.58 * side * bank;
            frame.chest_roll += 0.36 * side * bank;
            frame.pelvis_roll += 0.44 * side * bank;
            frame.root.1 += 20.0 * arc;
            frame.shadow[0] *= 1. - 0.30 * arc;
            frame.ears[0] -= 0.34 * arc;
            frame.ears[2] -= 0.34 * arc;
            frame.paws[2].2 -= 10.0 * arc;
            frame.paws[3].2 -= 10.0 * arc;
            frame.paws[0].1 += 7.0 * arc;
            frame.paws[1].1 += 7.0 * arc;
            frame.tail[0] += 0.48 * arc;
            frame.tail[3] += 0.85 * side * bank;
        }
        if !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Walk | Run)
            && move_speed > 150.
            && self.wall_kick <= 0.
            && self.drift <= 0.
            && self.drift_cooldown <= 0.
        {
            let td_len = self.travel_dir.0.hypot(self.travel_dir.1);
            let to_x = self.target.0 - self.chase.x;
            let to_y = self.target.1 - self.chase.y;
            let dist = to_x.hypot(to_y);
            if td_len > 0.5 && dist > 75. * scale {
                let (ux, uy) = (self.travel_dir.0 / td_len, self.travel_dir.1 / td_len);
                let (tx, ty) = (to_x / dist, to_y / dist);
                if ux * tx + uy * ty < -0.55 {
                    let cross = ux * ty - uy * tx;
                    self.drift = 0.42;
                    self.drift_cooldown = 1.1;
                    self.drift_side = if cross.abs() > 0.05 {
                        cross.signum()
                    } else if self.yaw >= 0. {
                        1.
                    } else {
                        -1.
                    };
                }
            }
        }
        if self.drift > 0. && !held && !self.fetching && matches!(self.clip, Walk | Run | Idle) {
            let p = 1. - self.drift / 0.42;
            let dw = smooth(p / 0.16) * (1. - smooth((p - 0.65) / 0.35));
            let side = self.drift_side;
            frame.roll += 0.34 * side * dw;
            frame.chest_roll += 0.24 * side * dw;
            frame.pelvis_roll += 0.28 * side * dw;
            frame.chest.1 -= 3.2 * dw;
            frame.pelvis.1 -= 2.4 * dw;
            frame.ears[0] -= 0.32 * dw;
            frame.ears[2] -= 0.32 * dw;
            frame.ears[1] += 0.26 * dw;
            frame.ears[3] += 0.26 * dw;
            frame.tail[0] += 0.35 * dw;
            frame.tail[1] += 0.85 * side * dw;
            frame.tail[3] += 1.05 * side * dw;
        }
        // 高处向下急追时的轻盈纵跃扑落：空中舒展四爪收拢，落地肉垫轻弹缓冲。
        if !held
            && !self.fetching
            && !self.lock_mode
            && self.clip == Run
            && move_speed > 170.
            && self.drop_leap <= 0.
            && self.drop_leap_cooldown <= 0.
            && self.wall_kick <= 0.
            && self.drift <= 0.
        {
            let dy = self.target.1 - self.chase.y;
            let dx = (self.target.0 - self.chase.x).abs();
            if self.chase.y < height * 0.48 && dy > 220.0 && dy > dx * 0.75 {
                let roll = roll_pct(89, 45);
                #[cfg(test)]
                let trigger = self.drop_leap_force || roll;
                #[cfg(not(test))]
                let trigger = roll;
                if trigger {
                    self.drop_leap = DROP_LEAP_DUR;
                    self.drop_leap_cooldown = DROP_LEAP_COOLDOWN;
                } else {
                    self.drop_leap_cooldown = 1.4;
                }
            }
        }
        if self.drop_leap > 0. && !held && !self.fetching && matches!(self.clip, Walk | Run | Idle) {
            let p = (1. - self.drop_leap / DROP_LEAP_DUR).clamp(0., 1.);
            let air = (PI * (p / 0.78).clamp(0., 1.)).sin().max(0.);
            let land = (PI * ((p - 0.78) / 0.22).clamp(0., 1.)).sin().max(0.);
            frame.root.1 += 24.0 * air;
            frame.shadow[0] *= (1. - 0.34 * air) * (1. + 0.08 * land);
            frame.squash *= 1. - 0.16 * land;
            frame.angles.1 += 0.22 * air;
            frame.tail[0] += 0.55 * air;
            for i in 0..2 {
                frame.paws[i].1 += 9.0 * air;
                frame.paws[i].2 += 10.0 * air;
                frame.curl[i] = frame.curl[i].max(0.28 * air);
            }
            for i in 2..4 {
                frame.paws[i].1 += 11.0 * air;
                frame.paws[i].2 -= 6.0 * air;
            }
        }
        // 系统静音变飞机耳，取消静音瞬间竖直弹耳。
        if !self.lock_mode && self.clip != Sleep && self.mute_ears > 0.02 {
            let me = smooth(self.mute_ears);
            frame.ears[0] -= 0.42 * me;
            frame.ears[2] -= 0.42 * me;
            frame.ears[1] += 0.62 * me;
            frame.ears[3] += 0.62 * me;
            if self.mute_tilt > 0. {
                let tw = (PI * (1. - self.mute_tilt / 0.65)).sin().max(0.);
                frame.angles.2 += 0.22 * tw;
            }
        }
        if !self.lock_mode && self.clip != Sleep && self.unmute_perk > 0. {
            let up = (PI * (1. - self.unmute_perk / 0.55)).sin().max(0.);
            frame.ears[0] += 0.34 * up;
            frame.ears[2] += 0.34 * up;
            frame.head.1 += 2.6 * up;
            frame.pupil = frame.pupil.max(0.85 * up);
        }
        // 午后（13:00–15:00）睡眠期间偶发轻柔小翻身。
        if self.time_period == TimePeriod::Afternoon
            && self.clip == Sleep
            && !self.lock_mode
        {
            let cycle = self.afternoon_roll_clock % 14.0;
            if cycle > 4.0 && cycle < 9.5 {
                let rw = ((cycle - 4.0) / 5.5 * PI).sin().max(0.);
                frame.roll += 0.38 * rw;
                frame.curl[0] = frame.curl[0].max(0.35 * rw);
                frame.curl[1] = frame.curl[1].max(0.35 * rw);
            }
        }
        // 波浪抖毛：从脑袋、耳朵到胸腔、骨盆、尾巴尖按相位依次甩动。
        let mut pose_shake_lines = None;
        if self.shake_fur > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.shake_fur / 0.62;
            let sw = smooth(p / 0.12) * (1. - smooth((p - 0.80) / 0.20));
            let wave = |delay: f32| ((p * 11.5 - delay) * TAU).sin() * sw;
            let head_w = wave(0.0);
            let ear_w = wave(0.25);
            let chest_w = wave(0.9);
            let pelvis_w = wave(1.8);
            let tail_w = wave(2.3);
            frame.angles.2 += 0.42 * head_w;
            frame.angles.0 += 0.28 * head_w;
            frame.ears[0] += 0.34 * ear_w;
            frame.ears[1] -= 0.46 * ear_w.abs();
            frame.ears[2] -= 0.34 * ear_w;
            frame.ears[3] -= 0.46 * ear_w.abs();
            frame.chest_roll += 0.30 * chest_w;
            frame.chest.0 += 2.2 * chest_w;
            frame.pelvis_roll += 0.26 * pelvis_w;
            frame.pelvis.0 += 1.6 * pelvis_w;
            frame.tail[3] += 0.62 * tail_w;
            frame.face[0] *= 1. - 0.78 * sw;
            frame.face[1] = frame.face[1].max(0.55 * sw);
            pose_shake_lines = (sw > 0.02).then_some((p, sw));
        }
        // 突然甩鼠标原地弹吓：竖直弹跳、缩爪弓背炸毛、压耳瞪大瞳孔。
        if self.startle > 0. && !held && !self.fetching && self.clip != Spin {
            let p = 1. - self.startle / 0.28;
            let arc = (PI * p).sin().max(0.);
            frame.root.1 += 20. * arc;
            frame.shadow[0] *= 1. - 0.30 * arc;
            frame.shadow[1] *= 1. - 0.22 * arc;
            frame.pelvis.1 += 4.5 * arc;
            frame.chest.1 += 3.5 * arc;
            frame.chest.2 -= 2.2 * arc;
            frame.angles.1 -= 0.16 * arc;
            for i in 0..4 {
                frame.paws[i].1 += (if i < 2 { 10. } else { 7. }) * arc;
                frame.curl[i] = frame.curl[i].max(0.75 * arc);
            }
            for i in [0, 2] {
                frame.ears[i] -= 0.48 * arc;
            }
            frame.ears[1] += 0.22 * arc;
            frame.ears[3] += 0.22 * arc;
            frame.pupil = frame.pupil.max(1.0 * arc);
            frame.face[0] = frame.face[0].max(1.0);
            frame.tail[0] += 0.65 * arc;
            frame.tail[1] += 0.35 * arc;
            frame.tail[3] += 0.45 * (p * 18.).sin() * arc;
            if prop.is_none() {
                prop = Some(Prop::Spook {
                    phase: p,
                    alpha: arc,
                });
            }
        }
        // 切换特殊形态歪头冒问号：慢慢歪头约 40° 瞪眼观望，头顶浮现小问号。
        let mut pose_question = None;
        if self.curious > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.curious / 1.15;
            let cw = smooth(p / 0.18) * (1. - smooth((p - 0.78) / 0.22));
            let side = self.curious_side;
            frame.angles.2 += side * 0.68 * cw;
            frame.face[0] = frame.face[0].max(1.0);
            frame.pupil = frame.pupil.max(0.95 * cw);
            if side >= 0. {
                frame.ears[0] += 0.22 * cw;
                frame.ears[2] -= 0.14 * cw;
            } else {
                frame.ears[2] += 0.22 * cw;
                frame.ears[0] -= 0.14 * cw;
            }
            frame.tail[3] += 0.22 * (p * 5.).sin() * cw;
            pose_question = (cw > 0.02).then_some((cw, side));
        }
        if self.device_alert > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.device_alert / DEVICE_ALERT_DUR;
            let aw = smooth(p / 0.12) * (1. - smooth((p - 0.78) / 0.22));
            frame.ears[0] += 0.38 * aw;
            frame.ears[2] += 0.38 * aw;
            frame.angles.0 += 0.42 * (p * TAU).sin() * aw;
            frame.head.2 += 4.5 * (p * TAU * 2.0).sin().max(0.) * aw;
            frame.pupil = 1.0;
            if pose_question.is_none() {
                pose_question = (aw > 0.02).then_some((aw, if self.yaw >= 0. { 1. } else { -1. }));
            }
        }
        // 青耳小黑空间系远距闪现：先原地缩团淡出，再于鼠标旁半空轻盈落出。
        if held || self.fetching || !self.xiaohei || matches!(self.clip, Sleep | Spin | Loading) {
            if self.spatial_blink.take().is_some() {
                self.opacity = 1.;
            }
        } else if let Some((mut el, mut done)) = self.spatial_blink {
            el += dt;
            if el < SPATIAL_BLINK_AT {
                self.chase.stop();
                let p = (el / SPATIAL_BLINK_AT).clamp(0., 1.);
                let ps = smooth(((p - 0.22) / 0.78).clamp(0., 1.));
                frame.squash *= 1. - 0.36 * ps;
                frame.root.1 -= 10.0 * ps;
                frame.ears[0] -= 0.25 * ps;
                frame.ears[2] -= 0.25 * ps;
                self.opacity = (1. - ps).clamp(0.05, 1.);
                self.spatial_blink = Some((el, false));
            } else {
                if !done {
                    let s = scale.max(0.45);
                    let dir = if self.chase.x <= self.target.0 { -1. } else { 1. };
                    let land_x = (self.target.0 + dir * 52.0 * s).clamp(40., (width - 40.).max(40.));
                    let land_y = self.target.1.clamp(60., (height - 40.).max(60.));
                    self.chase.teleport_to(land_x, land_y, self.target.0, self.target.1);
                    self.chase.moved(self.target.0, self.target.1, now);
                    self.trigger_space_ring(0.45, true);
                    self.trigger_landing(0.95);
                    done = true;
                }
                if el >= SPATIAL_BLINK_DUR {
                    self.spatial_blink = None;
                    self.opacity = 1.;
                } else {
                    let q = ((el - SPATIAL_BLINK_AT) / (SPATIAL_BLINK_DUR - SPATIAL_BLINK_AT))
                        .clamp(0., 1.);
                    self.opacity = smooth((q / 0.42).clamp(0., 1.)).clamp(0.12, 1.);
                    let pop_arc = (PI * (q / 0.62).clamp(0., 1.)).sin() * 18.0
                        - 10.0 * (1. - smooth((q / 0.28).clamp(0., 1.)));
                    frame.root.1 += pop_arc;
                    self.spatial_blink = Some((el, done));
                }
            }
        }
        // 追球短距空间换位时同步做钻入传送门与跃出动画。
        if let Some((_, elapsed, swapped, _)) = self.heixiu_swap {
            if !swapped {
                let p = (elapsed / HEIXIU_SWAP_AT).clamp(0., 1.);
                if p > 0.42 {
                    let tuck = smooth((p - 0.42) / 0.58);
                    frame.squash *= 1. - 0.26 * tuck;
                    frame.root.1 -= 7.5 * tuck;
                    self.opacity = (1. - 0.72 * tuck).clamp(0.25, 1.);
                }
            } else {
                let q = ((elapsed - HEIXIU_SWAP_AT) / (HEIXIU_SWAP_DUR - HEIXIU_SWAP_AT))
                    .clamp(0., 1.);
                self.opacity = smooth((q / 0.40).clamp(0., 1.)).clamp(0.22, 1.);
                let pop_arc = (PI * (q / 0.62).clamp(0., 1.)).sin() * 14.0
                    - 7.0 * (1. - smooth((q / 0.28).clamp(0., 1.)));
                frame.root.1 += pop_arc;
            }
        }
        // 玩闹收尾或流完口水移开后补一个短暂满足舔嘴 + 慢甩两下尾巴。
        if self.afterglow_lick > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let ap = 1. - self.afterglow_lick / 0.55;
            let aw = smooth(ap / 0.16) * (1. - smooth((ap - 0.72) / 0.28));
            frame.face[10] = frame.face[10].max((0.55 + 0.30 * (ap * TAU * 1.4).sin().max(0.)) * aw);
            frame.face[0] *= 1. - 0.45 * aw;
            frame.face[1] = frame.face[1].max(0.50 * aw);
            frame.tail[3] += 0.36 * (ap * TAU * 1.5).sin() * aw;
        }
        // 推毛球期间增强眼神专注度、耳尖前竖和尾巴轻摆，不改动四爪与躯干高度。
        if held && self.layers.grip.is_some() && self.clip != Spin {
            let push_speed = (move_speed / 180.).clamp(0., 1.);
            frame.pupil = frame.pupil.max(0.75 + 0.20 * push_speed);
            frame.face[4] = (frame.face[4] - 0.32).clamp(-1., 1.);
            frame.ears[0] += 0.14 + 0.12 * push_speed;
            frame.ears[2] += 0.14 + 0.12 * push_speed;
            frame.tail[3] +=
                (0.28 + 0.35 * push_speed) * (now as f32 * (7.0 + 6.0 * push_speed)).sin();
        }
        // 久别重逢迎驾：仅在静止站/坐姿连蹦两下、竖尾摇晃、冒珊瑚粉爱心。
        if self.reunion > 0.
            && !held
            && !self.fetching
            && !self.lock_mode
            && self.cat_stretch <= 0.
            && matches!(self.clip, Idle | Sit)
        {
            let p = 1. - self.reunion / REUNION_DUR;
            let env = smooth(p / 0.14) * (1. - smooth((p - 0.78) / 0.22));
            let hop = if p < 0.72 {
                (p / 0.72 * 2. * PI).sin().max(0.)
            } else {
                0.
            };
            frame.root.1 += 15.0 * hop;
            frame.tail[0] += 0.72 * env;
            frame.tail[2] += 0.55 * env;
            frame.tail[3] += 0.45 * (p * TAU * 3.0).sin() * env;
            frame.ears[0] += 0.24 * env;
            frame.ears[2] += 0.24 * env;
            frame.face[1] = frame.face[1].max(0.88 * env);
            frame.face[6] = frame.face[6].max(0.95 * env);
        }
        // 桌面通知到达瞬间：双耳猛竖警觉抬头转向开阔/通知侧并弹出感叹号。
        let mut pose_notify_alert = None;
        if self.notify_alert > 0. && !held && !matches!(self.clip, Sleep | Spin) {
            let p = 1. - self.notify_alert / NOTIFY_ALERT_DUR;
            let w = smooth(p / 0.14) * (1. - smooth((p - 0.72) / 0.28));
            let alert_dir = if self.chase.x > width * 0.55 {
                -1.0_f32
            } else {
                1.0_f32
            };
            frame.ears[0] += 0.34 * w;
            frame.ears[2] += 0.34 * w;
            frame.angles.0 += 0.36 * alert_dir * w;
            frame.angles.1 -= 0.14 * w;
            frame.pupil = frame.pupil.max(0.95 * w);
            pose_notify_alert = (w > 0.02).then_some((w, p));
        }
        // 整点轻报时：抬头挺胸轻“喵”摇尾并展示迷你时钟。
        let mut pose_hour_chime = None;
        if self.chime_timer > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.chime_timer / HOUR_CHIME_DUR;
            let w = smooth(p / 0.16) * (1. - smooth((p - 0.76) / 0.24));
            frame.chest.1 += 2.2 * w;
            frame.angles.1 -= 0.16 * w;
            frame.tail[0] += 0.40 * w;
            frame.tail[3] += 0.50 * (p * TAU * 2.0).sin() * w;
            pose_hour_chime = (w > 0.02).then_some((w, p, self.chime_hour));
        }
        // 睡前真实小猫原地踩窝转半圈，收尾时无缝衔接躺下。
        if self.nestle_circle > 0. && !held && !self.fetching && self.clip == Sit {
            let prev_p = 1. - self.nestle_circle / NESTLE_CIRCLE_DUR;
            self.nestle_circle = (self.nestle_circle - dt).max(0.);
            let p = 1. - self.nestle_circle / NESTLE_CIRCLE_DUR;
            let d_ang = self.nestle_dir * 3.8 * (smooth(p) - smooth(prev_p));
            self.yaw = (self.yaw + d_ang).sin().atan2((self.yaw + d_ang).cos());
            self.chase.yaw = self.yaw;
            frame.yaw += d_ang;
            let w = smooth(p / 0.16) * (1. - smooth((p - 0.80) / 0.20));
            let step = p * TAU * 2.5;
            frame.chest.1 -= 4.2 * w;
            frame.head.1 -= 3.5 * w;
            frame.angles.1 += 0.24 * w;
            frame.angles.0 += 0.28 * self.nestle_dir * w;
            frame.paws[0].1 += 6.5 * step.sin().max(0.) * w;
            frame.paws[1].1 += 6.5 * (-step.sin()).max(0.) * w;
            frame.curl[0] = frame.curl[0].max(0.35 * w);
            frame.curl[1] = frame.curl[1].max(0.35 * w);
            frame.paws[2].1 += 3.5 * (-step.sin()).max(0.) * w;
            frame.paws[3].1 += 3.5 * step.sin().max(0.) * w;
            frame.tail[0] -= 0.15 * w;
            frame.tail[1] += 0.45 * self.nestle_dir * w;
            frame.tail[3] += 0.55 * self.nestle_dir * w;
            frame.face[0] *= 1. - 0.35 * w;
            if self.nestle_circle == 0. {
                self.switch(LieDown, 0.14);
            }
        } else if self.clip != Sit {
            self.nestle_circle = 0.;
        }
        // 睡前/午后打大哈欠：微仰头、大张嘴、眯眼、双耳轻撇，收嘴时轻吧唧一下。
        if self.yawn_timer > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.yawn_timer / YAWN_DUR;
            let yw = smooth(p / 0.24) * (1. - smooth((p - 0.68) / 0.32));
            let smack = smooth((p - 0.78) / 0.06) * (1. - smooth((p - 0.87) / 0.08));
            frame.angles.1 -= 0.34 * yw;
            frame.head.1 += 2.8 * yw;
            frame.chest.1 += 1.4 * yw;
            frame.face[10] = frame.face[10].max((1.12 * yw).max(0.28 * smack));
            frame.face[0] *= 1. - 0.92 * yw;
            frame.face[1] = frame.face[1].max(0.75 * yw);
            frame.ears[0] -= 0.30 * yw;
            frame.ears[2] -= 0.30 * yw;
            frame.ears[1] += 0.40 * yw;
            frame.ears[3] += 0.40 * yw;
            frame.tail[3] += 0.28 * yw;
        }
        // 跳跃落地缓冲：前肩微沉吃住重量并带一点弹性回弹，尾尖顺势轻扬（含追球扑拍落地）。
        if self.landing_squash > 0.
            && !held
            && matches!(self.clip, Idle | Sit | Walk | Run)
        {
            let p = 1. - self.landing_squash / LANDING_SQUASH_DUR;
            let compress =
                smooth(p / 0.22) * (1. - smooth((p - 0.26) / 0.74)) * self.landing_strength;
            let rebound =
                0.15 * (PI * ((p - 0.55) / 0.45).clamp(0., 1.)).sin() * self.landing_strength;
            frame.squash *= 1. - 0.14 * compress + 0.03 * rebound;
            frame.chest.1 -= 4.8 * compress;
            frame.head.1 -= 2.8 * compress;
            frame.pelvis.1 -= 2.2 * compress;
            frame.angles.1 += 0.10 * compress;
            frame.tail[0] += 0.26 * compress;
            frame.tail[2] += 0.22 * compress;
        }
        // 奔跑急停后的喘息平复：尾尖轻甩两下、双耳慢慢放松回常态（呼吸加深已在 details.rs 统一驱动）。
        if self.post_sprint > 0. && !held && !self.fetching && matches!(self.clip, Idle | Sit) {
            let p = 1. - self.post_sprint / POST_SPRINT_DUR;
            let pw = smooth(p / 0.12) * (1. - p) * self.post_sprint_intensity;
            frame.tail[3] += 0.48 * (p * TAU * 1.8).sin() * pw;
            frame.ears[0] -= 0.14 * pw;
            frame.ears[2] -= 0.14 * pw;
            frame.ears[1] += 0.14 * pw;
            frame.ears[3] += 0.14 * pw;
        }
        // 熟睡浅扰动：身子不动，只轻抽单耳并慢甩一下尾尖。
        if self.clip == Sleep && self.sleep_stir > 0. {
            let p = 1. - self.sleep_stir / SLEEP_STIR_DUR;
            let w = smooth(p / 0.16) * (1. - smooth((p - 0.62) / 0.38));
            let ear = self.sleep_stir_ear;
            let flick = (p * TAU * 2.0).sin() * 0.18;
            frame.ears[2 * ear] -= (0.36 + flick) * w;
            frame.ears[2 * ear + 1] += (0.58 + flick) * w;
            frame.tail[3] += 0.55 * (PI * p).sin() * w;
            self.sleep_stir = (self.sleep_stir - dt).max(0.);
        } else if self.clip != Sleep {
            self.sleep_stir = 0.;
        }
        // 推进扭屁股蓄力与短扑、左键长按屏息盯梢、深挖小宝贝互动与嘿咻偷戳静止黑点。
        if held || self.fetching || matches!(self.clip, Sleep | LieDown | Spin) {
            self.butt_wiggle = 0.;
            self.butt_wiggle_pounce = 0.;
        } else if self.butt_wiggle > 0. {
            if !moved {
                self.butt_wiggle_still += dt;
            }
            self.butt_wiggle = (self.butt_wiggle - dt).max(0.);
            if self.butt_wiggle == 0.
                || (self.butt_wiggle < BUTT_WIGGLE_DUR - 0.55 && self.butt_wiggle_still >= 0.22)
            {
                self.butt_wiggle = 0.;
                if (self.target.0 - self.chase.x).hypot(self.target.1 - self.chase.y) <= 175. {
                    self.butt_wiggle_pounce = WIGGLE_POUNCE_DUR;
                    self.trigger_space_ring(0.36, true);
                } else if self.curious <= 0. && self.curious_cooldown <= 0. {
                    self.curious = 1.0;
                    self.curious_side = if (self.target.0 - self.chase.x) >= 0. {
                        1.
                    } else {
                        -1.
                    };
                    self.curious_cooldown = 8.0;
                }
            }
        } else if self.butt_wiggle_pounce > 0. {
            self.butt_wiggle_pounce = (self.butt_wiggle_pounce - dt).max(0.);
            if self.butt_wiggle_pounce == 0. {
                self.trigger_landing(0.95);
                if !self.lock_mode {
                    self.afterglow_lick = 0.55;
                }
            }
        }
        if self.butt_wiggle > 0. && !held && !self.fetching && self.clip != Spin {
            let p = 1. - self.butt_wiggle / BUTT_WIGGLE_DUR;
            let w = smooth(p / 0.16) * (1. - smooth((p - 0.88) / 0.12));
            let wag = (p * TAU * 4.5).sin() * smooth(p / 0.22) * w;
            frame.chest.1 -= 6.5 * w;
            frame.head.1 -= 3.6 * w;
            frame.chest.2 += 4.2 * w;
            frame.pelvis.1 += 3.8 * w;
            frame.pelvis.0 += 5.4 * wag;
            frame.pelvis_roll += 0.28 * wag;
            frame.angles.1 -= 0.16 * w;
            frame.pupil = 1.0;
            frame.face[0] = frame.face[0].max(1.0);
            frame.ears[0] += 0.28 * w;
            frame.ears[2] += 0.28 * w;
            frame.tail[0] -= 0.28 * w;
            frame.tail[3] += 0.42 * wag;
        } else if self.butt_wiggle_pounce > 0. && !held && !self.fetching && self.clip != Spin {
            let p = 1. - self.butt_wiggle_pounce / WIGGLE_POUNCE_DUR;
            let arc = (PI * p).sin().max(0.);
            let lunge = smooth(p / 0.35) * (1. - smooth((p - 0.65) / 0.35));
            frame.root.1 += 13.5 * arc;
            frame.shadow[0] *= 1. - 0.22 * arc;
            frame.shadow[1] *= 1. - 0.16 * arc;
            frame.chest.2 += 8.5 * lunge;
            frame.head.2 += 6.0 * lunge;
            for i in 0..2 {
                frame.paws[i].1 += 12. * arc;
                frame.paws[i].2 += 16. * lunge;
                frame.curl[i] = frame.curl[i].max(0.6 * lunge);
            }
            frame.pupil = 1.0;
            frame.ears[0] += 0.25 * arc;
            frame.ears[2] += 0.25 * arc;
        }
        let hold_eligible = self.left_down
            && self.selection.is_none()
            && !held
            && !self.fetching
            && !self.lock_mode
            && matches!(self.clip, Idle | Sit)
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && self.bug_pounce.is_none()
            && self.startle <= 0.
            && self.butt_wiggle <= 0.
            && self.butt_wiggle_pounce <= 0.;
        if hold_eligible {
            self.hold_stare_time += dt;
        } else {
            self.hold_stare_time = 0.;
        }
        let hold_target = if hold_eligible && self.hold_stare_time >= 0.30 && !self.layers.busy() {
            1.
        } else {
            0.
        };
        let hold_tau = if hold_target > self.hold_stare_weight {
            0.13
        } else {
            0.09
        };
        self.hold_stare_weight +=
            (hold_target - self.hold_stare_weight) * (1. - (-dt / hold_tau).exp());
        if self.hold_stare_weight < 0.005 {
            self.hold_stare_weight = 0.;
        }
        if self.hold_stare_weight > 0.01 {
            let hw = smooth(self.hold_stare_weight);
            frame.chest.1 -= 3.8 * hw;
            frame.head.1 -= 2.0 * hw;
            frame.chest.2 += 2.2 * hw;
            frame.pupil = frame.pupil.max(0.95 * hw);
            frame.ears[0] += 0.22 * hw;
            frame.ears[2] += 0.22 * hw;
            let tw = (now as f32 * 4.5).sin().powi(3);
            frame.tail[3] += 0.58 * tw * hw;
            frame.tail[0] -= 0.14 * hw;
        }
        // 划词/框选伴读姿态：轻压前肩、竖耳凝神、大瞳孔紧跟实时光标尖端。
        let sel_target = if self.selection.is_some()
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit | Walk | Run)
        {
            1.
        } else {
            0.
        };
        let sel_tau = if sel_target > self.selection_weight {
            0.12
        } else {
            0.10
        };
        self.selection_weight +=
            (sel_target - self.selection_weight) * (1. - (-dt / sel_tau).exp());
        if self.selection_weight < 0.005 {
            self.selection_weight = 0.;
        }
        if self.selection_weight > 0.01
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit | Walk | Run)
        {
            let sw = smooth(self.selection_weight);
            frame.chest.1 -= 3.2 * sw;
            frame.head.1 -= 1.6 * sw;
            frame.ears[0] += 0.22 * sw;
            frame.ears[2] += 0.22 * sw;
            frame.pupil = frame.pupil.max(0.88 * sw);
            frame.face[3] = (frame.face[3] + gaze.0 * 0.75 * sw).clamp(-1., 1.);
            frame.face[4] = (frame.face[4] + gaze.1 * 0.75 * sw).clamp(-1., 1.);
            frame.tail[3] += 0.36 * (now as f32 * 4.2).sin() * sw;
            frame.tail[0] -= 0.10 * sw;
        }
        if let Some((elapsed, orb)) = self.dig_treasure {
            let p = (elapsed / DIG_TREASURE_DUR).clamp(0., 1.);
            let pop = smooth(p / 0.10) * (1. - smooth((p - 0.20) / 0.12));
            let sniff = smooth((p - 0.22) / 0.10) * (1. - smooth((p - 0.48) / 0.10));
            let tap = smooth((p - 0.54) / 0.08) * (1. - smooth((p - 0.68) / 0.10));
            let happy = smooth((p - 0.72) / 0.08) * (1. - smooth((p - 0.90) / 0.10));
            frame.ears[0] += 0.28 * pop;
            frame.ears[2] += 0.28 * pop;
            frame.pupil = frame.pupil.max(1.0 * pop);
            frame.angles.1 += 0.34 * sniff;
            frame.head.1 -= 3.2 * sniff;
            frame.head.2 += 3.5 * sniff;
            frame.tail[3] += 0.30 * (p * TAU * 3.0).sin() * sniff;
            frame.paws[0].1 += 10.5 * tap;
            frame.paws[0].2 += 14.0 * tap;
            frame.curl[0] = frame.curl[0].max(0.55 * tap);
            frame.face[0] *= 1. - 0.45 * happy;
            frame.face[1] = frame.face[1].max(0.70 * happy);
            frame.tail[3] += 0.40 * (p * TAU * 3.5).sin() * happy;
            if prop.is_none() {
                prop = Some(Prop::Treasure {
                    progress: p,
                    yaw: frame.yaw,
                    orb,
                });
            }
        }
        // 青耳小黑停稳发呆时，黑点就在正前方静止不动：让一只嘿咻偷偷溜过去轻戳一下黑点再弹回。
        if !self.xiaohei
            || held
            || self.fetching
            || self.selection.is_some()
            || !matches!(self.clip, Idle | Sit)
            || moved
            || self.layers.busy()
            || self.startle > 0.
            || self.bug_pounce.is_some()
            || self.butt_wiggle > 0.
        {
            self.heixiu_poke = None;
        } else if self.heixiu_poke.is_none()
            && self.heixiu_poke_armed
            && self.heixiu_poke_cooldown <= 0.
            && !self.lock_mode
            && matches!(
                self.cursor_shape,
                CursorShape::Default | CursorShape::Crosshair
            )
            && self.idle > 1.8
            && self.heixiu_weight[0] > 0.85
            && self.dig_treasure.is_none()
            && self.yawn_timer <= 0.
            && self.nestle_circle <= 0.
            && self.reunion <= 0.
            && self.fetch_celebrate <= 0.
        {
            let (cat_x, cat_y) = self.position(scale);
            let ptr_dx = (self.target.0 - cat_x) / scale.max(0.35);
            let ptr_dy = (self.target.1 - cat_y) / scale.max(0.35);
            let dist = ptr_dx.hypot(ptr_dy);
            if (20. ..=95.).contains(&dist) {
                self.heixiu_poke = Some((0., ptr_dx, ptr_dy, false));
                self.heixiu_poke_armed = false;
                self.heixiu_poke_cooldown = HEIXIU_POKE_COOLDOWN;
            }
        }
        if let Some((elapsed, _, _, pulsed)) = &mut self.heixiu_poke {
            *elapsed += dt;
            if *elapsed >= 0.54 && !*pulsed {
                *pulsed = true;
                self.droplet_booped = true;
            }
            let w = smooth(*elapsed / 0.18) * (1. - smooth((*elapsed - 1.15) / 0.30));
            frame.face[0] *= 1. - 0.16 * w;
            frame.face[1] = frame.face[1].max(0.45 * w);
            if *elapsed >= HEIXIU_POKE_DUR {
                self.heixiu_poke = None;
            }
        }
        // 全毛色通用：发呆时低头盯静止黑点半秒 → 伸爪偷戳一下 → 假装若无其事舔爪。
        if held
            || self.fetching
            || self.fullscreen
            || self.selection.is_some()
            || !matches!(self.clip, Idle | Sit)
            || moved
            || self.layers.busy()
            || self.startle > 0.
            || self.bug_pounce.is_some()
            || self.butt_wiggle > 0.
            || self.heixiu_poke.is_some()
            || self.sulk_back > 0.
            || self.grumpy > 0.
        {
            self.paw_poke = None;
        } else if self.paw_poke.is_none()
            && self.paw_poke_cooldown <= 0.
            && !self.lock_mode
            && self.cursor_shape == CursorShape::Default
            && self.idle > 1.7
            && self.typing_energy <= 0.05
            && self.typing_desk_weight <= 0.05
            && self.typing_pat <= 0.
            && self.dig_treasure.is_none()
            && self.yawn_timer <= 0.
            && self.nestle_circle <= 0.
            && self.reunion <= 0.
            && self.fetch_celebrate <= 0.
        {
            #[cfg(test)]
            let armed = self.paw_poke_armed || self.paw_poke_force;
            #[cfg(not(test))]
            let armed = self.paw_poke_armed;
            if armed {
                let (cat_x, cat_y) = self.position(scale);
                let ptr_dx = (self.target.0 - cat_x) / scale.max(0.35);
                let ptr_dy = (self.target.1 - cat_y) / scale.max(0.35);
                let dist = ptr_dx.hypot(ptr_dy);
                if (18. ..=85.).contains(&dist) {
                    let side = if ptr_dx >= 0. { 1.0 } else { -1.0 };
                    self.paw_poke = Some((0., side, false));
                    self.paw_poke_armed = false;
                    self.paw_poke_cooldown = PAW_POKE_COOLDOWN;
                }
            }
        }
        if let Some((elapsed, side, booped)) = &mut self.paw_poke {
            *elapsed += dt;
            let paw = if *side >= 0. { 0 } else { 1 };
            if *elapsed < 0.52 {
                let w = smooth(*elapsed / 0.22);
                frame.angles.1 += 0.20 * w;
                frame.ears[0] += 0.22 * w;
                frame.ears[2] += 0.22 * w;
                frame.pupil = frame.pupil.max(0.85 * w);
                frame.paws[paw].1 += 5.0 * w;
            } else if *elapsed < 0.82 {
                let tap = (PI * ((*elapsed - 0.52) / 0.30).clamp(0., 1.)).sin();
                frame.angles.1 += 0.24;
                frame.pupil = frame.pupil.max(0.95);
                frame.paws[paw].1 += 10.0 * tap;
                frame.paws[paw].2 += 17.0 * tap;
                frame.curl[paw] = frame.curl[paw].max(0.28 * tap);
                if *elapsed >= 0.64 && !*booped {
                    *booped = true;
                    self.droplet_booped = true;
                }
            } else {
                let lw = smooth((*elapsed - 0.82) / 0.16)
                    * (1. - smooth((*elapsed - 1.38) / 0.27));
                let lick = 0.5 - 0.5 * (TAU * 2.2 * ((*elapsed - 0.82) / 0.83)).cos();
                frame.paws[paw] =
                    frame.paws[paw].mix(Point(11. * *side, 27. + 4. * lick, 26.), lw);
                frame.curl[paw] = frame.curl[paw].max(0.42 * lw);
                frame.face[10] = frame.face[10].max(0.88 * lw * lick);
                frame.face[0] *= 1. - 0.55 * lw;
                frame.face[1] = frame.face[1].max(0.55 * lw);
            }
            if *elapsed >= PAW_POKE_DUR {
                self.paw_poke = None;
            }
        }
        // 追球途中互斥花式动作（扑拍 / 伏击 / 回旋踢 / 抱球兔蹬 / 头顶挑射 / 迎球小蹦）与送达庆祝。
        if let Some((trick, rem)) = self.fetch_trick
            && !held
            && self.clip != Spin
        {
            let p = (1. - rem / trick.duration()).clamp(0., 1.);
            match trick {
                FetchTrick::Pounce => {
                    let p_air = (p / 0.58).clamp(0., 1.);
                    let arc = (PI * p_air).sin().max(0.);
                    let reach = smooth(p_air / 0.35) * (1. - smooth((p_air - 0.70) / 0.30));
                    let p_land = ((p - 0.55) / 0.45).clamp(0., 1.);
                    let squash = (PI * p_land).sin().max(0.);
                    frame.root.1 += 13.5 * arc;
                    frame.shadow[0] *= (1. - 0.22 * arc) * (1. + 0.08 * squash);
                    frame.shadow[1] *= (1. - 0.16 * arc) * (1. + 0.06 * squash);
                    frame.chest.1 -= 3.2 * squash;
                    frame.pelvis.1 -= 2.2 * squash;
                    frame.head.1 -= 2.0 * squash;
                    frame.chest.2 += 7.5 * reach;
                    frame.head.2 += 5.0 * reach;
                    for i in 0..2 {
                        frame.paws[i].1 += 11. * arc;
                        frame.paws[i].2 += 14. * reach;
                        frame.curl[i] = frame.curl[i].max(0.55 * reach);
                    }
                    frame.pupil = 1.0;
                    frame.ears[0] += 0.26 * arc;
                    frame.ears[2] += 0.26 * arc;
                    frame.tail[0] += 0.38 * arc;
                    frame.tail[3] += 0.45 * (p * TAU * 1.0).sin() * arc;
                }
                FetchTrick::Stalk => {
                    let w = smooth(p / 0.22) * (1. - smooth((p - 0.74) / 0.26));
                    let wag = (p * TAU * 1.5).sin() * w;
                    frame.chest.1 -= 5.2 * w;
                    frame.head.1 -= 2.8 * w;
                    frame.pelvis.1 += 3.0 * w;
                    frame.pelvis.0 += 4.2 * wag;
                    frame.pelvis_roll += 0.22 * wag;
                    frame.pupil = 1.0;
                    frame.ears[0] += 0.26 * w;
                    frame.ears[2] += 0.26 * w;
                    frame.tail[0] -= 0.22 * w;
                    frame.tail[3] += 0.36 * wag;
                }
                FetchTrick::SpinKick { dir } => {
                    let p_air = (p / 0.68).clamp(0., 1.);
                    let arc = (PI * p_air).sin().max(0.);
                    let p_land = ((p - 0.64) / 0.36).clamp(0., 1.);
                    let squash = (PI * p_land).sin().max(0.);
                    frame.yaw += dir * TAU * smooth(p / 0.78);
                    frame.root.1 += 10.5 * arc;
                    frame.shadow[0] *= (1. - 0.18 * arc) * (1. + 0.09 * squash);
                    frame.shadow[1] *= (1. - 0.14 * arc) * (1. + 0.07 * squash);
                    frame.chest.1 -= 2.8 * squash;
                    frame.pelvis.1 -= 2.0 * squash;
                    frame.head.1 -= 1.8 * squash;
                    for i in 0..4 {
                        frame.paws[i].1 += 7.0 * arc;
                        frame.curl[i] = frame.curl[i].max(0.42 * arc);
                    }
                    frame.tail[0] += 0.55 * arc;
                    frame.tail[3] += 0.85 * dir * arc;
                    frame.ears[0] += 0.28 * arc;
                    frame.ears[2] += 0.28 * arc;
                    frame.pupil = 1.0;
                }
                FetchTrick::BunnyKick { side } => {
                    let w = smooth(p / 0.18) * (1. - smooth((p - 0.78) / 0.22));
                    let k = smooth((p - 0.16) / 0.12) * (1. - smooth((p - 0.72) / 0.16));
                    let kick = (p * TAU * 3.2).sin();
                    frame.pelvis_roll += 1.05 * side * w;
                    frame.chest_roll += 0.92 * side * w;
                    frame.root.1 += 3.5 * w;
                    frame.chest.1 -= 2.6 * w;
                    frame.pelvis.1 -= 2.4 * w;
                    frame.head.1 -= 1.6 * w;
                    frame.shadow[0] *= 1. + 0.16 * w;
                    frame.shadow[1] *= 1. + 0.08 * w;
                    for i in 0..2 {
                        frame.paws[i].1 += 7.5 * w;
                        frame.paws[i].2 += 12.0 * w;
                        frame.curl[i] = frame.curl[i].max(0.75 * w);
                    }
                    for (i, s) in [(2, kick), (3, -kick)] {
                        frame.paws[i].1 += (5.0 + 4.5 * s) * k;
                        frame.paws[i].2 += (10.5 + 8.5 * s) * k;
                        frame.curl[i] = frame.curl[i].max((0.40 + 0.45 * (0.5 + 0.5 * s)) * k);
                    }
                    frame.ears[0] -= 0.18 * w;
                    frame.ears[2] -= 0.18 * w;
                    frame.face[1] = frame.face[1].max(0.55 * w);
                    frame.pupil = 1.0;
                    frame.tail[0] += 0.25 * w;
                    frame.tail[3] += 0.55 * kick * w;
                }
                FetchTrick::HeadBoop => {
                    let dip = smooth(p / 0.18) * (1. - smooth((p - 0.26) / 0.16));
                    let boop = smooth((p - 0.28) / 0.14) * (1. - smooth((p - 0.62) / 0.32));
                    frame.root.1 += 7.5 * boop;
                    frame.shadow[0] *= (1. + 0.06 * dip) * (1. - 0.14 * boop);
                    frame.shadow[1] *= (1. + 0.04 * dip) * (1. - 0.10 * boop);
                    frame.chest.1 += -4.5 * dip + 4.0 * boop;
                    frame.head.1 += -5.8 * dip + 9.5 * boop;
                    frame.head.2 += 5.0 * dip + 8.5 * boop;
                    frame.angles.1 += 0.34 * dip - 0.48 * boop;
                    for i in 0..2 {
                        frame.paws[i].1 += 6.0 * boop;
                        frame.curl[i] = frame.curl[i].max(0.32 * boop);
                    }
                    frame.ears[0] += 0.32 * boop;
                    frame.ears[2] += 0.32 * boop;
                    frame.face[1] = frame.face[1].max(0.65 * boop);
                    frame.tail[0] += 0.45 * boop;
                    frame.pupil = 1.0;
                }
                FetchTrick::RallyPerk => {
                    let arc = (PI * (p / 0.85).clamp(0., 1.)).sin().max(0.);
                    frame.root.1 += 9.5 * arc;
                    frame.shadow[0] *= 1. - 0.16 * arc;
                    frame.shadow[1] *= 1. - 0.12 * arc;
                    frame.ears[0] += 0.35 * arc;
                    frame.ears[2] += 0.35 * arc;
                    frame.tail[0] += 0.65 * arc;
                    frame.face[1] = frame.face[1].max(0.55 * arc);
                    frame.pupil = 1.0;
                }
                FetchTrick::CrabFeint { side } => {
                    let arch_w = smooth(p / 0.16) * (1. - smooth((p - 0.68) / 0.24));
                    let hop_phase = (p / 0.68).clamp(0., 1.);
                    let hops = (PI * 2.0 * hop_phase).sin().abs() * arch_w;
                    let swat = (PI * ((p - 0.66) / 0.28).clamp(0., 1.)).sin().max(0.);
                    frame.yaw += side * 1.15 * arch_w;
                    frame.root.1 += 8.5 * hops;
                    frame.root.0 += side * 7.0 * (PI * 2.0 * hop_phase).sin() * arch_w;
                    frame.pelvis.1 += 7.5 * arch_w;
                    frame.chest.1 += 5.5 * arch_w;
                    frame.pelvis.2 += 4.5 * arch_w;
                    frame.chest.2 -= 4.5 * arch_w;
                    frame.head.1 -= 2.5 * arch_w;
                    frame.shadow[0] *= 1. - 0.15 * hops;
                    frame.shadow[1] *= 1. - 0.10 * hops;
                    for i in 0..4 {
                        frame.paws[i].1 += 6.5 * hops;
                    }
                    frame.paws[0].1 += 10.0 * swat;
                    frame.paws[0].2 += 15.0 * swat;
                    frame.curl[0] = frame.curl[0].max(0.55 * swat);
                    frame.tail[0] += 0.95 * arch_w;
                    frame.tail[1] += 0.55 * arch_w;
                    frame.ears[0] -= 0.25 * arch_w;
                    frame.ears[2] -= 0.25 * arch_w;
                    frame.pupil = 1.0;
                }
                FetchTrick::JuggleTap => {
                    let w = smooth(p / 0.12) * (1. - smooth((p - 0.62) / 0.20));
                    let tap = (p / 0.62 * TAU * 1.5).sin();
                    let lift_l = tap.max(0.) * w;
                    let lift_r = (-tap).max(0.) * w;
                    let fin = (PI * ((p - 0.58) / 0.34).clamp(0., 1.)).sin().max(0.);
                    frame.paws[0].1 += 10.5 * lift_l + 13.5 * fin;
                    frame.paws[0].2 += 11.0 * lift_l + 17.0 * fin;
                    frame.curl[0] = frame.curl[0].max((0.65 * lift_l).max(0.58 * fin));
                    frame.paws[1].1 += 10.5 * lift_r;
                    frame.paws[1].2 += 11.0 * lift_r;
                    frame.curl[1] = frame.curl[1].max(0.65 * lift_r);
                    frame.chest_roll += 0.16 * tap * w;
                    frame.head.1 += 2.2 * tap.abs() * w;
                    frame.root.1 += 5.0 * fin;
                    frame.shadow[0] *= 1. - 0.10 * fin;
                    frame.tail[0] += 0.45 * fin;
                    frame.ears[0] += 0.24 * w.max(fin);
                    frame.ears[2] += 0.24 * w.max(fin);
                    frame.pupil = 1.0;
                }
                FetchTrick::BackHeel { side } => {
                    let turn_w = smooth(p / 0.22) * (1. - smooth((p - 0.72) / 0.24));
                    let kick = (PI * ((p - 0.30) / 0.32).clamp(0., 1.)).sin().max(0.);
                    frame.yaw += side * PI * turn_w;
                    frame.chest.1 -= 4.8 * turn_w;
                    frame.head.1 -= 3.0 * turn_w;
                    frame.pelvis.1 += 7.5 * turn_w;
                    frame.angles.0 -= side * 0.55 * turn_w;
                    frame.root.1 += 4.5 * kick;
                    frame.shadow[0] *= 1. - 0.10 * kick;
                    for i in 2..4 {
                        frame.paws[i].1 += 11.5 * kick;
                        frame.paws[i].2 -= 17.5 * kick;
                        frame.curl[i] = frame.curl[i].max(0.45 * kick);
                    }
                    frame.tail[0] += 0.65 * kick;
                    frame.ears[0] += 0.22 * turn_w;
                    frame.ears[2] += 0.22 * turn_w;
                    frame.pupil = 1.0;
                }
                FetchTrick::BackflipKick => {
                    let coil = smooth(p / 0.12) * (1. - smooth((p - 0.12) / 0.08));
                    let p_air = ((p - 0.12) / 0.62).clamp(0., 1.);
                    let arc = (PI * p_air).sin().max(0.);
                    let p_land = ((p - 0.70) / 0.30).clamp(0., 1.);
                    let squash = (PI * p_land).sin().max(0.);
                    frame.chest.1 -= 4.0 * coil + 3.2 * squash;
                    frame.pelvis.1 -= 3.0 * coil + 2.4 * squash;
                    frame.head.1 -= 1.8 * squash;
                    frame.root.1 += 20.0 * arc;
                    frame.pitch -= TAU * smooth(p_air);
                    frame.shadow[0] *= (1. - 0.30 * arc) * (1. + 0.10 * squash);
                    frame.shadow[1] *= (1. - 0.22 * arc) * (1. + 0.07 * squash);
                    for i in 0..2 {
                        frame.paws[i].1 += 6.5 * arc;
                        frame.paws[i].2 += 6.0 * arc;
                        frame.curl[i] = frame.curl[i].max(0.60 * arc);
                    }
                    for i in 2..4 {
                        frame.paws[i].1 += 8.0 * arc;
                        frame.paws[i].2 -= 9.5 * arc;
                    }
                    frame.tail[0] += 0.45 * arc;
                    frame.ears[0] += 0.30 * arc;
                    frame.ears[2] += 0.30 * arc;
                    frame.pupil = 1.0;
                }
                FetchTrick::WallReboundDrift { side } => {
                    let w = smooth(p / 0.18) * (1. - smooth((p - 0.66) / 0.34));
                    frame.chest.1 -= 4.5 * w;
                    frame.head.1 -= 2.5 * w;
                    frame.chest_roll += 0.36 * side * w;
                    frame.pelvis_roll += 0.28 * side * w;
                    frame.tail[3] += 0.85 * side * w;
                    frame.tail[0] += 0.30 * w;
                    frame.ears[0] += 0.24 * w;
                    frame.ears[2] += 0.24 * w;
                    frame.pupil = 1.0;
                }
                FetchTrick::WatchZip { side } => {
                    let w = smooth(p / 0.16) * (1. - smooth((p - 0.68) / 0.32));
                    frame.angles.0 += side * 0.72 * w;
                    frame.angles.2 += side * 0.30 * w;
                    frame.face[3] = (frame.face[3] + side * 0.95 * w).clamp(-1., 1.);
                    frame.chest_roll += 0.14 * side * w;
                    frame.ears[0] += 0.28 * w;
                    frame.ears[2] += 0.28 * w;
                    frame.pupil = 1.0;
                }
                FetchTrick::HeixiuAssist => {
                    let ready = smooth(p / 0.16) * (1. - smooth((p - 0.40) / 0.12));
                    let p_air = ((p - 0.44) / 0.40).clamp(0., 1.);
                    let arc = (PI * p_air).sin().max(0.);
                    let reach = smooth(p_air / 0.32) * (1. - smooth((p_air - 0.70) / 0.30));
                    let p_land = ((p - 0.82) / 0.18).clamp(0., 1.);
                    let squash = (PI * p_land).sin().max(0.);
                    frame.chest.1 -= 3.2 * ready + 2.6 * squash;
                    frame.head.1 -= 1.6 * ready + 1.8 * squash;
                    frame.pelvis.1 -= 2.0 * squash;
                    frame.root.1 += 12.5 * arc;
                    frame.shadow[0] *= (1. - 0.20 * arc) * (1. + 0.08 * squash);
                    frame.shadow[1] *= (1. - 0.14 * arc) * (1. + 0.05 * squash);
                    for i in 0..2 {
                        frame.paws[i].1 += 10.0 * arc;
                        frame.paws[i].2 += 13.0 * reach;
                        frame.curl[i] = frame.curl[i].max(0.55 * reach);
                    }
                    frame.ears[0] += 0.28 * ready.max(arc);
                    frame.ears[2] += 0.28 * ready.max(arc);
                    frame.tail[0] += 0.40 * arc;
                    frame.pupil = 1.0;
                }
                FetchTrick::HeixiuDoubleTeam => {
                    let ready = smooth(p / 0.16) * (1. - smooth((p - 0.46) / 0.12));
                    let p_air = ((p - 0.48) / 0.36).clamp(0., 1.);
                    let arc = (PI * p_air).sin().max(0.);
                    let reach = smooth(p_air / 0.30) * (1. - smooth((p_air - 0.70) / 0.30));
                    let p_land = ((p - 0.82) / 0.18).clamp(0., 1.);
                    let squash = (PI * p_land).sin().max(0.);
                    frame.chest.1 -= 3.8 * ready + 2.8 * squash;
                    frame.head.1 -= 2.0 * ready + 1.8 * squash;
                    frame.pelvis.1 -= 2.2 * squash;
                    frame.root.1 += 15.0 * arc;
                    frame.shadow[0] *= (1. - 0.24 * arc) * (1. + 0.09 * squash);
                    frame.shadow[1] *= (1. - 0.16 * arc) * (1. + 0.06 * squash);
                    for i in 0..2 {
                        frame.paws[i].1 += 11.5 * arc;
                        frame.paws[i].2 += 14.0 * reach;
                        frame.curl[i] = frame.curl[i].max(0.58 * reach);
                    }
                    frame.ears[0] += 0.30 * ready.max(arc);
                    frame.ears[2] += 0.30 * ready.max(arc);
                    frame.tail[0] += 0.46 * arc;
                    frame.tail[3] += 0.40 * (p * TAU * 1.5).sin() * ready;
                    frame.pupil = 1.0;
                }
                FetchTrick::TailWhip { side } => {
                    let w = smooth(p / 0.16) * (1. - smooth((p - 0.76) / 0.24));
                    let coil = smooth(p / 0.26) * (1. - smooth((p - 0.30) / 0.14));
                    let whip = smooth((p - 0.32) / 0.14) * (1. - smooth((p - 0.68) / 0.30));
                    let snap = (PI * ((p - 0.34) / 0.28).clamp(0., 1.)).sin().max(0.);
                    frame.chest.1 -= 3.5 * (coil + whip).min(1.);
                    frame.pelvis_roll += side * (-0.18 * coil + 0.24 * whip);
                    frame.chest_roll += side * (-0.14 * coil + 0.18 * whip);
                    frame.angles.0 += side * (0.28 * whip);
                    let target = [
                        0.62 * coil + 0.52 * whip,
                        side * (-0.95 * coil + 1.05 * whip),
                        0.18 * coil - 0.08 * whip,
                        side * (-1.35 * coil + 1.55 * whip),
                        0.14 * coil + 0.34 * snap,
                        p * TAU * 2.5,
                        0.0,
                    ];
                    for (i, tail) in frame.tail.iter_mut().enumerate() {
                        *tail += (target[i] - *tail) * w;
                    }
                    frame.ears[0] += 0.26 * (coil + whip).min(1.);
                    frame.ears[2] += 0.26 * (coil + whip).min(1.);
                    frame.pupil = 1.0;
                }
            }
        } else if self.fetch_celebrate > 0.
            && !held
            && !self.fetching
            && matches!(self.clip, Idle | Sit)
        {
            let p = 1. - self.fetch_celebrate / FETCH_CELEBRATE_DUR;
            let cw = smooth(p / 0.16) * (1. - smooth((p - 0.74) / 0.26));
            let hop = (PI * (p / 0.45).min(1.)).sin().max(0.);
            frame.root.1 += 8.0 * hop;
            frame.chest.1 += 2.0 * cw;
            frame.tail[0] += 0.55 * cw;
            frame.tail[3] += 0.55 * (p * TAU * 2.5).sin() * cw;
            frame.face[1] = frame.face[1].max(0.80 * cw);
        }
        self.apply_play(&mut frame);
        if self.xiaohei {
            if !self.lock_mode {
                self.apply_xiaohei_tail(&mut frame, move_speed, held, dt);
            }
            let base_scale = self.xiaohei_tail_scale();
            frame.tail_scale = if let Some((FetchTrick::TailWhip { .. }, rem)) = self.fetch_trick {
                let p = (1. - rem / BALL_TAIL_WHIP_DUR).clamp(0., 1.);
                let stretch = smooth(p / 0.24) * (1. - smooth((p - 0.66) / 0.34));
                (base_scale + 0.62 * stretch).clamp(0.76, 1.72)
            } else {
                base_scale
            };
        }
        let mut pose = frame.solve().project(0.);
        pose.pads = self.behaviors.details;
        pose.prop = prop;
        pose.scroll_dig = if !held
            && !self.fetching
            && !self.layers.busy()
            && self.bug_pounce.is_none()
            && scroll_stationary
            && self.scroll_react.paw_weight > 0.02
        {
            Some((
                self.scroll_react.paw_phase,
                smooth(self.scroll_react.paw_weight),
                self.scroll_react.dig_intensity(),
            ))
        } else {
            None
        };
        pose.dig_mound = self.scroll_react.dig_mound();
        pose.dig_coat = self.scroll_react.dig_coat();
        if !was_brake_pivot && self.brake_pivot.is_some() {
            self.brake_dust = 0.32;
        }
        pose.run_dust = if self.drift > 0.02 {
            Some(((1. - self.drift / 0.42) * TAU * 1.6, 1.0))
        } else if self.wall_kick > 0.10 {
            Some(((1. - self.wall_kick / WALL_KICK_DUR) * TAU * 1.8, 1.0))
        } else if self.drop_leap > 0. && self.drop_leap < DROP_LEAP_DUR * 0.24 {
            Some((
                (1. - self.drop_leap / (DROP_LEAP_DUR * 0.24)) * TAU,
                0.85,
            ))
        } else if self.clip == Run && move_speed > 130. {
            let base = ((move_speed - 130.) / 180.).clamp(0.35, 1.0);
            let boost = if self.sprint_weight > 0.35 {
                ((self.sprint_weight - 0.35) / 0.65) * 0.25
            } else {
                0.
            };
            Some((self.phase * TAU, (base + boost).min(1.0)))
        } else if self.brake_dust > 0.02 {
            Some((
                (1. - self.brake_dust / 0.32) * TAU,
                smooth(self.brake_dust / 0.32),
            ))
        } else {
            None
        };
        pose.sleep_bubble = if let Some((sz, t)) = self.bubble_pop {
            Some((sz, (t / 0.38).clamp(0.01, 1.0)))
        } else if self.clip == Sleep && !self.lock_mode && self.sleep_bubble_size > 0.05 {
            Some((self.sleep_bubble_size, 0.))
        } else {
            None
        };
        self.prev_clip = self.clip;
        pose.night_moon = self.night_mode && self.clip == Sleep;
        pose.shake_lines = pose_shake_lines;
        pose.question = pose_question;
        let (cat_x, cat_y) = self.position(scale);
        // 踩完口水或刨完土跑开时，按累计量不封顶地落印，并严格按“从后往前（最旧→最新）”渐淡消失。
        if matches!(self.clip, Walk | Run) && !held && (self.wet_paws > 0 || self.dirt_paws > 0) {
            let stride = (24.0 * scale.max(0.45)).max(14.0);
            let need_stamp = self
                .last_print_pos
                .is_none_or(|(lx, ly)| (cat_x - lx).hypot(cat_y - ly) >= stride);
            if need_stamp {
                let kind = if self.wet_paws > 0 {
                    self.wet_paws -= 1;
                    PawPrintKind::Wet
                } else {
                    self.dirt_paws -= 1;
                    PawPrintKind::Dirt
                };
                let (sy, cy) = self.yaw.sin_cos();
                let lat = self.print_side * 6.5 * scale;
                self.print_side = -self.print_side;
                let px = cat_x - sy * 8.0 * scale + cy * lat;
                let py = cat_y - cy * SIN * 8.0 * scale - sy * SIN * lat;
                self.paw_trail.push((px, py, self.yaw, 0., kind));
                if self.paw_trail.len() > PAW_PRINT_SLOTS {
                    self.paw_trail.remove(0);
                }
                self.last_print_pos = Some((cat_x, cat_y));
            }
        } else if self.wet_paws == 0 && self.dirt_paws == 0 {
            self.last_print_pos = None;
        }
        self.paw_trail.retain_mut(|(_, _, _, age, _)| {
            *age += dt;
            *age < PAW_PRINT_LIFE
        });
        let visible = self.paw_trail.len().min(PAW_PRINT_SLOTS);
        for (i, &(wx, wy, yaw, age, kind)) in self.paw_trail.iter().take(visible).enumerate() {
            let time_fade = (1. - age / PAW_PRINT_LIFE).max(0.).powf(1.45);
            let order = if visible <= 1 {
                1.0
            } else {
                0.35 + 0.65 * (i as f32 / (visible - 1) as f32)
            };
            let alpha = (time_fade * order * 0.88).clamp(0., 1.);
            let strength = (0.72 + 0.28 * time_fade * order).clamp(0.72, 1.0);
            pose.paw_prints[i] = Some(PawPrint {
                dx: wx - cat_x,
                dy: wy - cat_y,
                yaw,
                alpha,
                strength,
                kind,
            });
        }
        pose.carry_note = if self.carry_toss > 0.
            && !held
            && matches!(self.clip, Idle | Sit | Walk | Run)
        {
            Some((
                self.carry_clock * 7.0,
                (1. - self.carry_toss / CARRY_TOSS_DUR).clamp(0., 1.),
                true,
            ))
        } else if self.carry_note > 0. && !held && matches!(self.clip, Idle | Sit | Walk | Run) {
            let drop = if self.carry_note < CARRY_DROP_TAIL {
                1. - self.carry_note / CARRY_DROP_TAIL
            } else {
                0.
            };
            Some((self.carry_clock * 5.2, drop.clamp(0., 1.), false))
        } else {
            None
        };
        pose.break_tea = (self.break_remind > 0. && !held && matches!(self.clip, Idle | Sit))
            .then(|| {
                let alpha = smooth(self.break_clock / 0.40) * smooth(self.break_remind / 0.60);
                (alpha.clamp(0., 1.), self.break_clock)
            });
        pose.notify_alert = pose_notify_alert;
        pose.hour_chime = pose_hour_chime;
        pose.power_spark = (self.power_perk > 0. && !held)
            .then(|| (1. - self.power_perk / POWER_PERK_DUR).clamp(0., 1.));
        // 青耳小黑专属：全交互“嘿咻”陪玩、腾空迷你黑翅膀、MTJJ 表情与空间环。
        if self.xiaohei && !self.lock_mode {
            let can_spawn = self.startle <= 0.
                && self.sulk_back <= 0.
                && !matches!(self.clip, Sleep | LieDown | Spin | Loading);
            let digging = self.scroll_react.active();
            let dig_int = self.scroll_react.dig_intensity();
            let fetching_now = self.fetching;
            let flurry_active = self.flurry > 0.;
            let vibe_dance = self.vibe_weight > 0.25 && !held && !fetching_now && !digging;
            let text_stare = self.cursor_shape == CursorShape::Text && !held;
            let bug_stare = self.cursor_shape == CursorShape::Pointer && !held;
            let moving_cat = matches!(self.clip, Walk | Run);
            let fetch_heixiu_0 = matches!(
                self.fetch_trick,
                Some((FetchTrick::HeixiuAssist | FetchTrick::HeixiuDoubleTeam, _))
            ) || self.heixiu_swap.is_some_and(|(idx, _, _, _)| idx == 0);
            let fetch_heixiu_1 = matches!(
                self.fetch_trick,
                Some((FetchTrick::HeixiuDoubleTeam, _))
            ) || self.heixiu_swap.is_some_and(|(idx, _, _, _)| idx == 1);
            let target0 = if can_spawn
                && (held
                    || fetch_heixiu_0
                    || flurry_active
                    || vibe_dance
                    || digging
                    || text_stare
                    || bug_stare
                    || (matches!(self.clip, Idle | Sit)
                        && (self.idle > 1.4 || self.heixiu_weight[0] > 0.02)))
            {
                1.
            } else {
                0.
            };
            let target1 = if can_spawn
                && (self.heixiu_weight[0] >= 0.35 || fetch_heixiu_1)
                && (held
                    || fetch_heixiu_1
                    || flurry_active
                    || (vibe_dance && self.vibe_weight > 0.55)
                    || (digging && dig_int > 0.35)
                    || (text_stare && self.idle > 0.8)
                    || (bug_stare && self.idle > 0.6)
                    || (matches!(self.clip, Idle | Sit)
                        && (self.idle > 2.0 || self.heixiu_weight[1] > 0.02)))
            {
                1.
            } else {
                0.
            };
            self.heixiu_clock += dt;
            let pure_idle = !held
                && !fetching_now
                && !digging
                && !flurry_active
                && !vibe_dance
                && !text_stare
                && !bug_stare
                && !moving_cat
                && matches!(self.clip, Idle | Sit)
                && self.idle > 6.0
                && self.heixiu_weight[0] > 0.9
                && self.heixiu_weight[1] > 0.9;
            if pure_idle && self.heixiu_poke.is_none() {
                self.heixiu_idle_timer += dt;
                if self.heixiu_idle_timer >= self.heixiu_idle_dur {
                    self.heixiu_idle_timer = 0.;
                    self.heixiu_idle_mode =
                        next_bag_mode(self.heixiu_idle_mode, &mut self.heixiu_idle_seen, 47);
                    self.heixiu_idle_dur = roll_range(53, 3.0, 5.0);
                }
            } else {
                self.heixiu_idle_mode = 0;
                self.heixiu_idle_timer = 0.;
                self.heixiu_idle_seen = 1;
            }
            let tail_tip = (pose.joints[42].0, pose.joints[42].1);
            let (sy, cy) = self.yaw.sin_cos();
            let side_x = if sy >= 0. { -1. } else { 1. };
            let ball_rel = self.ball_target.map(|(bx, by)| {
                (
                    (bx - cat_x) / scale.max(0.35),
                    (by - cat_y) / scale.max(0.35),
                )
            });
            for (i, target) in [target0, target1].into_iter().enumerate() {
                // 原著风格干脆脱落（合作/换位招 0.16s 快出，其余 0.38s）与收回融尾（0.24s）。
                let spawning = target > self.heixiu_weight[i];
                if spawning {
                    let spawn_dur =
                        if (i == 0 && fetch_heixiu_0) || (i == 1 && fetch_heixiu_1) {
                            0.16
                        } else {
                            0.38
                        };
                    self.heixiu_weight[i] = (self.heixiu_weight[i] + dt / spawn_dur).min(1.0);
                } else if target < self.heixiu_weight[i] {
                    self.heixiu_weight[i] = (self.heixiu_weight[i] - dt / 0.24).max(0.0);
                }
                if self.heixiu_weight[i] < 0.005 {
                    self.heixiu_weight[i] = 0.;
                    self.heixiu_pos[i] = tail_tip;
                    continue;
                }
                let spread = if i == 0 { side_x } else { -side_x };
                let (goal_x, goal_y, freq, amp) = if i == 0
                    && let Some((elapsed, tx, ty, _)) = self.heixiu_poke
                {
                    let p = (elapsed / HEIXIU_POKE_DUR).clamp(0., 1.);
                    let home_x = spread * 34. + (-sy) * 8.;
                    let home_y = 4.;
                    let t = if p < 0.33 {
                        smooth(p / 0.33) * 0.78
                    } else if p < 0.50 {
                        0.78 + 0.22 * (PI * (p - 0.33) / 0.17).sin()
                    } else {
                        0.78 * (1. - smooth((p - 0.50) / 0.50))
                    };
                    (home_x + (tx - home_x) * t, home_y + (ty - home_y) * t, 9.5, 9.0)
                } else if let Some((FetchTrick::HeixiuDoubleTeam, rem)) = self.fetch_trick {
                    let p = (1. - rem / BALL_HEIXIU_DOUBLE_DUR).clamp(0., 1.);
                    let flank = if i == 0 { -1.0 } else { 1.0 };
                    let (tx, ty) = ball_rel.unwrap_or((sy * 48., cy * SIN * 24.));
                    let home_x = sy * 30. + cy * flank * 22.;
                    let home_y = cy * SIN * 20. - 4.;
                    if p < 0.54 {
                        let t = if p < 0.24 {
                            smooth(p / 0.24)
                        } else {
                            1.0 - 0.14 * ((p - 0.24) / 0.30 * TAU).sin().abs()
                        };
                        (
                            home_x + (tx + flank * 10. - home_x) * t,
                            home_y + (ty - home_y) * t,
                            13.0,
                            13.0,
                        )
                    } else {
                        let burst = smooth((p - 0.54) / 0.24);
                        (
                            tx + flank * (10. + 26. * burst) + (home_x - tx) * burst * 0.4,
                            ty - 10. * burst + (home_y - ty) * burst * 0.4,
                            13.0,
                            15.0,
                        )
                    }
                } else if i == 0
                    && let Some((FetchTrick::HeixiuAssist, rem)) = self.fetch_trick
                {
                    let p = (1. - rem / BALL_HEIXIU_ASSIST_DUR).clamp(0., 1.);
                    let (tx, ty) = ball_rel.unwrap_or((sy * 48., cy * SIN * 24.));
                    let home_x = sy * 30. + cy * spread * 18.;
                    let home_y = cy * SIN * 20. - 4.;
                    let t = if p < 0.34 {
                        smooth(p / 0.34) * 0.85
                    } else if p < 0.48 {
                        0.85 + 0.15 * (PI * (p - 0.34) / 0.14).sin()
                    } else {
                        0.85 * (1. - smooth((p - 0.48) / 0.52))
                    };
                    (home_x + (tx - home_x) * t, home_y + (ty - home_y) * t, 12.0, 12.0)
                } else if let Some((idx, elapsed, swapped, old_world)) = self.heixiu_swap
                    && i == idx
                {
                    if !swapped {
                        let p = (elapsed / HEIXIU_SWAP_AT).clamp(0., 1.);
                        let (tx, ty) = ball_rel.unwrap_or((sy * 88., cy * SIN * 36.));
                        let dist = tx.hypot(ty).max(1.0);
                        let stop = (dist - 44.).max(20.);
                        let (gx_b, gy_b) = (tx / dist * stop, ty / dist * stop);
                        let home_x = sy * 30. + cy * spread * 18.;
                        let home_y = cy * SIN * 20. - 4.;
                        let t = smooth(p);
                        (home_x + (gx_b - home_x) * t, home_y + (gy_b - home_y) * t, 12.0, 12.0)
                    } else {
                        let p = ((elapsed - HEIXIU_SWAP_AT) / (HEIXIU_SWAP_DUR - HEIXIU_SWAP_AT))
                            .clamp(0., 1.);
                        let s = scale.max(0.35);
                        let ox = (old_world.0 - cat_x) / s;
                        let oy = (old_world.1 - cat_y) / s;
                        let home_x = sy * 30. + cy * spread * 18.;
                        let home_y = cy * SIN * 20. - 4.;
                        let t = smooth(p);
                        (ox + (home_x - ox) * t, oy + (home_y - oy) * t, 11.0, 11.0)
                    }
                } else if held {
                    (sy * 28. + cy * spread * 20., cy * SIN * 22. - 2., 8.5, 10.)
                } else if flurry_active {
                    (spread * 36., -2. - i as f32 * 5., 12.0, 13.)
                } else if vibe_dance && !text_stare && !bug_stare {
                    // 听歌伴舞：两颗嘿咻左右蹲好，按与小黑相同的 112 BPM 交替轻弹。
                    (spread * 36. + (-sy) * 6., 4. - i as f32 * 4., 1.86 * TAU, 11.5)
                } else if digging {
                    (
                        sy * 22. + cy * spread * 24.,
                        cy * SIN * 14. + 4.,
                        6.5 + 4.5 * dig_int,
                        7. + 5. * dig_int,
                    )
                } else if text_stare {
                    (sy * 24. + cy * spread * 22., cy * SIN * 16. + 3., 5.0, 6.5)
                } else if bug_stare {
                    (-cy * spread * 34. + sy * 12., cy * SIN * 10. + 4., 3.8, 4.5)
                } else if moving_cat {
                    let dist = 28. + i as f32 * 20.;
                    (
                        -sy * dist + cy * spread * (10. + i as f32 * 8.),
                        -cy * SIN * dist + 2.,
                        7.4,
                        12.,
                    )
                } else if pure_idle && self.heixiu_idle_mode == 1 {
                    // 叠罗汉：底部嘿咻坐稳微扁，顶部嘿咻轻晃叠在上面。
                    if i == 0 {
                        (side_x * 36., 5., 2.8, 1.5)
                    } else {
                        (
                            side_x * 36. + (self.heixiu_clock * 5.2).sin() * 2.8,
                            -7.0,
                            5.2,
                            2.2,
                        )
                    }
                } else if pure_idle && self.heixiu_idle_mode == 2 {
                    // 绕圈追逐：两颗嘿咻一前一后绕小黑欢快转圈。
                    let ang = self.heixiu_clock * 3.4 + i as f32 * PI;
                    (ang.cos() * 42., ang.sin() * 14. + 2., 8.2, 8.5)
                } else {
                    let dist = 34. + i as f32 * 22.;
                    (spread * dist + (-sy) * 8., 4. - i as f32 * 6., 4.2, 9.)
                };
                let beat_dance = vibe_dance
                    && !held
                    && !fetching_now
                    && !flurry_active
                    && !digging
                    && !text_stare
                    && !bug_stare
                    && self.heixiu_poke.is_none()
                    && self.heixiu_swap.is_none();
                let phase = self.heixiu_clock * freq + i as f32 * 2.1;
                let hop = if beat_dance {
                    ((self.vibe_clock * TAU * 1.86 + i as f32 * PI).sin().max(0.)).powf(0.85)
                } else {
                    phase.sin().abs()
                };
                let amp = if beat_dance {
                    amp * smooth(self.vibe_weight)
                } else {
                    amp
                };
                let poke_active = i == 0 && self.heixiu_poke.is_some();
                let assist_active =
                    i == 0 && matches!(self.fetch_trick, Some((FetchTrick::HeixiuAssist, _)));
                let double_active =
                    matches!(self.fetch_trick, Some((FetchTrick::HeixiuDoubleTeam, _)));
                let swap_active = self.heixiu_swap.is_some_and(|(idx, _, _, _)| idx == i);
                let swap_pop = self.heixiu_swap.is_some_and(|(idx, elapsed, swapped, _)| {
                    idx == i && swapped && (elapsed - HEIXIU_SWAP_AT) < 0.14
                });
                let assist_pop = match self.fetch_trick {
                    Some((FetchTrick::HeixiuAssist, rem)) if i == 0 => {
                        let p = (1. - rem / BALL_HEIXIU_ASSIST_DUR).clamp(0., 1.);
                        (0.34..=0.46).contains(&p)
                    }
                    Some((FetchTrick::HeixiuDoubleTeam, rem)) => {
                        let p = (1. - rem / BALL_HEIXIU_DOUBLE_DUR).clamp(0., 1.);
                        (0.24..=0.52).contains(&p)
                    }
                    _ => swap_pop,
                };
                let dart_active = poke_active || assist_active || double_active || swap_active;
                let dart_limit = if assist_active || double_active || swap_active {
                    185.
                } else if poke_active {
                    98.
                } else {
                    52.
                };
                let cheer_arc = if self.heixiu_cheer > 0. {
                    (PI * (1. - self.heixiu_cheer / HEIXIU_CHEER_DUR)).sin().max(0.)
                } else {
                    0.
                };
                let w = self.heixiu_weight[i];
                let u = smooth(w);
                let gx = (goal_x + sy * 22. * cheer_arc).clamp(-dart_limit, dart_limit);
                let gy = (goal_y + cy * SIN * 18. * cheer_arc).clamp(-dart_limit, dart_limit);
                let px_goal = tail_tip.0 + (gx - tail_tip.0) * u;
                let py_goal = tail_tip.1 + (gy - tail_tip.1) * u;
                let follow = 1.
                    - (-dt / if w < 0.995 {
                        0.035
                    } else if assist_active || double_active || swap_active {
                        0.045
                    } else if poke_active {
                        0.06
                    } else {
                        0.14
                    })
                    .exp();
                self.heixiu_pos[i].0 += (px_goal - self.heixiu_pos[i].0) * follow;
                self.heixiu_pos[i].1 += (py_goal - self.heixiu_pos[i].1) * follow;
                if w > 0.005 {
                    let strike_pop = self
                        .layers
                        .strike_progress()
                        .map_or(0., |(sp, _)| (PI * sp.clamp(0., 1.)).sin() * 10. * u);
                    // 脱落落地“duang—duang”软糯二连弹；收回时轻跃融回尾端。
                    let pop_arc = if w < 0.999 {
                        if spawning {
                            if w < 0.68 {
                                (PI * (w / 0.68)).sin().max(0.) * 18.0
                            } else {
                                (PI * ((w - 0.68) / 0.32)).sin().max(0.) * 5.5
                            }
                        } else {
                            (PI * w).sin().max(0.) * 14.0
                        }
                    } else {
                        0.
                    };
                    let hop_y = -hop * amp * u - pop_arc - strike_pop - 16. * cheer_arc * u;
                    let squash = if w < 0.999 && spawning {
                        if w < 0.52 {
                            0.84
                        } else if (0.56..=0.76).contains(&w) {
                            1.0 + 0.28 * (PI * ((w - 0.56) / 0.20)).sin().max(0.)
                        } else if w >= 0.84 {
                            1.0 + 0.14 * (PI * ((w - 0.84) / 0.16).clamp(0., 1.)).sin().max(0.)
                        } else {
                            1.0
                        }
                    } else if w < 0.999 {
                        0.92 + 0.16 * (PI * w).sin().max(0.)
                    } else if assist_pop {
                        if swap_pop { 1.26 } else { 1.32 }
                    } else if dart_active
                        && poke_active
                        && self
                            .heixiu_poke
                            .is_some_and(|(el, _, _, _)| (0.45..=0.68).contains(&el))
                    {
                        1.24
                    } else if cheer_arc > 0.25 {
                        1. + 0.25 * cheer_arc
                    } else if pure_idle && self.heixiu_idle_mode == 1 && i == 0 {
                        0.84
                    } else if beat_dance {
                        1. + 0.22 * (2. * hop - 1.)
                    } else {
                        1. + 0.18 * (2. * hop - 1.)
                    };
                    // 体积守恒：单只嘿咻偏大圆滚滚（1.20×），两只平分后各自缩小一圈（0.92×）。
                    let mass_scale = 1.20 - 0.28 * smooth(self.heixiu_weight[1 - i]);
                    let behind = (pure_idle
                        && self.heixiu_idle_mode == 2
                        && (self.heixiu_clock * 3.4 + i as f32 * PI).sin() < 0.)
                        || (moving_cat && goal_y < -4.);
                    pose.heixiu[i] = Some((
                        self.heixiu_pos[i].0,
                        self.heixiu_pos[i].1 + hop_y,
                        squash,
                        w,
                        mass_scale,
                        behind,
                    ));
                }
            }
            let airborne = self.startle > 0.
                || self.bug_pounce.is_some()
                || matches!(
                    self.fetch_trick,
                    Some((
                        FetchTrick::Pounce
                            | FetchTrick::SpinKick { .. }
                            | FetchTrick::BackflipKick,
                        _
                    ))
                )
                || matches!(
                    self.fetch_trick,
                    Some((FetchTrick::HeixiuAssist, rem))
                        if 1. - rem / BALL_HEIXIU_ASSIST_DUR >= 0.44
                )
                || matches!(
                    self.fetch_trick,
                    Some((FetchTrick::HeixiuDoubleTeam, rem))
                        if 1. - rem / BALL_HEIXIU_DOUBLE_DUR >= 0.48
                )
                || (self.hunt.active() && self.hunt.locked().is_some())
                || self.wake_jump > 0.15
                || (self.wall_kick > 0.08 && self.wall_kick < WALL_KICK_DUR * 0.85)
                || (self.drop_leap > 0.10 && self.drop_leap < DROP_LEAP_DUR * 0.85);
            let wing_target = if airborne { 1. } else { 0. };
            let wing_tau = if airborne { 0.05 } else { 0.12 };
            self.wing_alpha += (wing_target - self.wing_alpha) * (1. - (-dt / wing_tau).exp());
            if self.wing_alpha < 0.005 {
                self.wing_alpha = 0.;
            }
            if self.wing_alpha > 0.02 {
                self.wing_phase += dt * 26.0;
                pose.xiaohei_wings = Some((self.wing_phase, self.wing_alpha));
            }
            pose.xiaohei_mood = if self.grumpy > 0. || self.mute_ears > 0.5 || self.sulk_back > 0. {
                XiaoheiMood::Deadpan
            } else if self.curious > 0. || self.break_remind > 0. {
                XiaoheiMood::DotEyes
            } else if self.clip == Purr {
                XiaoheiMood::Blush
            } else {
                XiaoheiMood::Normal
            };
            self.space_ring_cooldown = (self.space_ring_cooldown - dt).max(0.);
            if let Some((mut elapsed, dur)) = self.space_ring {
                elapsed += dt;
                if elapsed >= dur {
                    self.space_ring = None;
                } else {
                    self.space_ring = Some((elapsed, dur));
                    pose.space_ring = Some(((elapsed / dur).clamp(0., 1.), 1.0));
                }
            }
            if let Some((el, done)) = self.spatial_blink {
                if !done {
                    let p = (el / SPATIAL_BLINK_AT).clamp(0., 1.);
                    let open = smooth((p / 0.38).clamp(0., 1.))
                        * (1. + 0.08 * (PI * (p / 0.48).clamp(0., 1.)).sin());
                    if open > 0.02 {
                        pose.portal = Some(Portal {
                            open,
                            phase: el * 6.5,
                            entering: true,
                            twin: None,
                        });
                    }
                } else {
                    let q = ((el - SPATIAL_BLINK_AT) / (SPATIAL_BLINK_DUR - SPATIAL_BLINK_AT))
                        .clamp(0., 1.);
                    let open = if q < 0.48 {
                        1.0
                    } else {
                        1.0 - smooth((q - 0.48) / 0.52)
                    };
                    if open > 0.02 {
                        pose.portal = Some(Portal {
                            open,
                            phase: el * 6.5,
                            entering: false,
                            twin: None,
                        });
                    }
                }
            } else if let Some((idx, elapsed, swapped, old_world)) = self.heixiu_swap {
                if !swapped {
                    let p = (elapsed / HEIXIU_SWAP_AT).clamp(0., 1.);
                    let open = smooth(((p - 0.08) / 0.44).clamp(0., 1.));
                    if open > 0.02 {
                        pose.portal = Some(Portal {
                            open,
                            phase: elapsed * 7.5,
                            entering: true,
                            twin: Some(self.heixiu_pos[idx]),
                        });
                    }
                } else {
                    let q = ((elapsed - HEIXIU_SWAP_AT) / (HEIXIU_SWAP_DUR - HEIXIU_SWAP_AT))
                        .clamp(0., 1.);
                    let open = if q < 0.50 {
                        1.0
                    } else {
                        1.0 - smooth((q - 0.50) / 0.50)
                    };
                    if open > 0.02 {
                        let s = scale.max(0.35);
                        let twin = Some(((old_world.0 - cat_x) / s, (old_world.1 - cat_y) / s));
                        pose.portal = Some(Portal {
                            open,
                            phase: elapsed * 7.5,
                            entering: false,
                            twin,
                        });
                    }
                }
            }
        } else {
            self.heixiu_weight = [0.; 2];
            self.wing_alpha = 0.;
            self.space_ring = None;
            self.space_ring_cooldown = 0.;
        }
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
        for hz in [60, 240] {
            let mut c = Cat::new(1200., 700., 0.78);
            let mut baseline = Cat::new(1200., 700., 0.78);
            // 关闭随机待机动作，保证与不点击对照猫的轨迹可复现。
            c.behaviors.rest = false;
            baseline.behaviors.rest = false;
            for i in 0..=hz * 9 / 5 {
                let t = i as f64 / hz as f64;
                let x_ptr = 1200. + ((t - 1.5).max(0.) * 1200.).round() as f32;
                c.moved(x_ptr, 700., false, t);
                baseline.moved(x_ptr, 700., false, t);
                if i == hz * 33 / 20 {
                    // 平时猫与指针保持距离，挥爪时要回到原来的拍击位置。
                    let (x, y) = c.position(0.78);
                    assert!((c.chase.x - x).hypot(c.chase.y - y) > 10.);
                    c.press(Left);
                }
                let p = c.advance(1. / hz as f64, t, 2560., 1600., 0.78, false);
                let base_p = baseline.advance(1. / hz as f64, t, 2560., 1600., 0.78, false);
                if i == hz * 9 / 5 {
                    assert_eq!(c.clip, Run);
                    assert_eq!(c.layers.state(c.clip, false), Left);
                    let (x, y) = c.position(0.78);
                    assert!((c.chase.x - x).hypot(c.chase.y - y) < 0.5);
                    assert!(
                        p.joints[12].0 > 35. && p.joints[12].0 > base_p.joints[12].0 + 10.,
                        "{hz} left paw did not strike forward: got={} base={}",
                        p.joints[12].0,
                        base_p.joints[12].0
                    );
                    assert!(
                        (p.joints[22].0 - base_p.joints[22].0).abs() < 3.0
                            && (p.joints[17].0 - p.joints[12].0).abs() > 20.,
                        "{hz} non-striking legs diverged: j12={} j17={} j22={} base_j22={}",
                        p.joints[12].0,
                        p.joints[17].0,
                        p.joints[22].0,
                        base_p.joints[22].0
                    );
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
                assert!(
                    (-36.0..-12.0).contains(&p.joints[12].1)
                        && (-36.0..-12.0).contains(&p.joints[17].1)
                        && (p.joints[12].1 - p.joints[17].1).abs() < 12.0
                        && p.joints[12].0 > 10.
                        && p.joints[17].0 > 10.,
                    "grip paws should gather near ball center: j12={:?} j17={:?}",
                    p.joints[12],
                    p.joints[17]
                );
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
        // 屏幕中央停下后不应触发强制休息转身（仅在 display 层顺势一次斜刹），视觉纵坐标不得向上漂移。
        let mut stop_y = None;
        let mut min_y = f32::INFINITY;
        for _ in 0..90 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
            assert!(
                !c.chase.turning(),
                "center idle cat should not trigger Chase resting turn"
            );
            if c.idle > 0.2 && matches!(c.clip, Idle | Sit) {
                let y = c.position(0.78).1;
                if stop_y.is_none() {
                    stop_y = Some(y);
                }
                min_y = min_y.min(y);
            }
        }
        let stop_y = stop_y.expect("expected cat to come to rest");
        assert!(
            stop_y - min_y < 1.5,
            "cat drifted upward after stopping: stop_y={stop_y} min_y={min_y}"
        );
        // 喵叫转身仍应抵消公转位移，不引起上下漂移。
        c.meow();
        let mut checked_turn = false;
        for _ in 0..50 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
            checked_turn |= c.chase.turning();
            min_y = min_y.min(c.position(0.78).1);
        }
        assert!(checked_turn, "expected meow turn to occur when facing away");
        assert!(
            stop_y - min_y < 1.5,
            "cat drifted upward during meow turn: stop_y={stop_y} min_y={min_y}"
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

        // 2. 从正下方走上来并切换到 Text（小鱼干）：保持在下方不绕圈，原地转向 3/4 侧身位露出正脸与口水，且不重合。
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
            dist2 >= min_dist2 - 2.5 && dx2.abs() < 20.0 && dy2 > 0. && c2.yaw.cos() > 0.25,
            "cat should stay below Text and turn in place to 3/4 front-side: dx2={dx2:.1} dy2={dy2:.1} dist2={dist2:.1} min_dist2={min_dist2:.1} yaw={:.2}",
            c2.yaw
        );

        // 3. 从正下方走上来并切换到 Pointer（小瓢虫）：同样保持在下方不绕圈，原地转向 3/4 侧身位且不重合。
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
            dist3 >= min_dist3 - 2.5 && dx3.abs() < 20.0 && dy3 > 0. && c3.yaw.cos() > 0.25,
            "cat should stay below Pointer and turn in place to 3/4 front-side: dx3={dx3:.1} dy3={dy3:.1} dist3={dist3:.1} min_dist3={min_dist3:.1} yaw={:.2}",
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
    fn easter_grumpy_and_wake_never_get_stuck_or_teleport_on_move() {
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

        // 1. 从下方走上来停在 Text 下方后，保持原地不绕圈且连续滚轮不应上下往复晃动。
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
        let settled_pos = c.position(scale);
        let settled_dx = (settled_pos.0 - c.target.0) / scale;
        let settled_dy = (settled_pos.1 - c.target.1) / scale;
        let settled_dist = settled_dx.hypot(settled_dy);
        let settled_min =
            Cat::min_shape_distance(settled_dy / settled_dist.max(1.), CursorShape::Text, scale);
        assert!(
            settled_dist >= settled_min - 2.5 && settled_dy > 0. && c.yaw.cos() > 0.25,
            "cat should stay below Text without overlapping and keep 3/4 front view: dist={settled_dist:.1} min={settled_min:.1} dy={settled_dy:.1} yaw={:.2}",
            c.yaw
        );
        let settled_y = settled_pos.1;
        let mut min_y = settled_y;
        let mut max_y = settled_y;
        for i in 0..60 {
            if i < 8 {
                c.scroll(0, -2);
            }
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
            let py = c.position(scale).1;
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
        assert!(
            max_y - min_y < 4.0,
            "cat bobbed vertically on scroll below Text: range={:.2}",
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

        // 3. 小瓢虫停在正下方并原地 3/4 侧身盯住后，点击飞扑应回到起跳点且不重合、不绕圈。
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
        let before_pounce = c3.position(scale);
        c3.press(Left);
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., scale, false);
        }
        let after_pounce = c3.position(scale);
        let return_err = (after_pounce.0 - before_pounce.0).hypot(after_pounce.1 - before_pounce.1);
        assert!(
            return_err < 3.0,
            "pounce should return to pre-pounce spot: before={before_pounce:?} after={after_pounce:?} err={return_err:.2}"
        );
    }

    #[test]
    fn stopping_never_repositions_or_double_turns() {
        let dt = 1. / 60.;
        let scale = 0.55;

        // 1. 默认光标向右走停下（面朝右）静止 1.5s：不得在 idle > 0.5s 后原地掉头朝左或漂移。
        let mut c = Cat::new(400., 400., scale);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let mut t = 0.;
        for i in 1..=30 {
            t += dt;
            c.moved(400. + i as f32 * 5., 400., false, t);
            c.advance(dt, t, 1200., 800., scale, false);
        }
        for _ in 0..25 {
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let settled_pos = c.position(scale);
        assert!(
            c.yaw > 0.5,
            "precondition: walking right should stop facing right: yaw={:.2}",
            c.yaw
        );
        for _ in 0..90 {
            t += dt;
            c.advance(dt, t, 1200., 800., scale, false);
        }
        let end_pos = c.position(scale);
        let drift = (end_pos.0 - settled_pos.0).hypot(end_pos.1 - settled_pos.1);
        assert!(
            c.yaw > 0.5,
            "idle cat facing right must not spin around to face left: yaw={:.2}",
            c.yaw
        );
        assert!(
            drift < 1.0,
            "idle cat facing right must not drift after settling: drift={drift:.2}"
        );

        // 2. 默认光标向上走停下（纯背影）：顺势一次斜刹到 3/4 侧身位收势，再静置 1.0s 不得二次转身或漂移。
        let mut c2 = Cat::new(500., 500., scale);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for i in 1..=30 {
            t2 += dt;
            c2.moved(500., 500. - i as f32 * 4., false, t2);
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        for _ in 0..55 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        assert!(
            c2.brake_pivot.is_none(),
            "brake pivot should finish within ~0.9s"
        );
        let after_brake_yaw = c2.yaw;
        let after_brake_pos = c2.position(scale);
        assert!(
            after_brake_yaw.cos() > 0.25,
            "brake pivot should settle to 3/4 front-side: yaw={after_brake_yaw:.2}"
        );
        for _ in 0..60 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., scale, false);
        }
        let yaw_delta = (c2.yaw - after_brake_yaw)
            .sin()
            .atan2((c2.yaw - after_brake_yaw).cos())
            .abs();
        let pos2 = c2.position(scale);
        let drift2 = (pos2.0 - after_brake_pos.0).hypot(pos2.1 - after_brake_pos.1);
        assert!(
            yaw_delta < 0.08,
            "cat must not double-turn after brake pivot settles: before={after_brake_yaw:.2} after={:.2} delta={yaw_delta:.3}",
            c2.yaw
        );
        assert!(
            drift2 < 1.0,
            "cat must not drift after brake pivot settles: drift={drift2:.2}"
        );
    }

    #[test]
    fn far_pointer_click_and_distant_text_never_teleport_cat() {
        let scale = 0.78;
        let dt = 1. / 60.;

        // 1. 转晕结束刚起跑时，小瓢虫在 900px 外点击 Left：不应瞬移飞扑，自然跑近后再点击才飞扑。
        let mut c = Cat::new(300., 400., scale);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.clip = Spin;
        c.phase = 0.98;
        let mut t = 0.;
        c.set_cursor_shape(CursorShape::Pointer);
        c.moved(1200., 400., false, t);
        for _ in 0..5 {
            t += dt;
            c.advance(dt, t, 1600., 900., scale, false);
        }
        assert_ne!(c.clip, Spin, "precondition: spin should have ended");
        let mut prev = c.position(scale);
        c.press(Left);
        assert!(
            c.bug_pounce.is_none(),
            "far Pointer click must not trigger instant bug pounce"
        );
        let mut max_step = 0.0_f32;
        for _ in 0..220 {
            t += dt;
            c.advance(dt, t, 1600., 900., scale, false);
            let pos = c.position(scale);
            max_step = max_step.max((pos.0 - prev.0).hypot(pos.1 - prev.1));
            prev = pos;
        }
        assert!(
            max_step < 32.0,
            "cat teleported on far Pointer click: max_step={max_step:.2}"
        );
        assert!(
            (c.chase.x - 1200.).hypot(c.chase.y - 400.) < 110.,
            "cat should run smoothly near ladybug: ({:.1}, {:.1})",
            c.chase.x,
            c.chase.y
        );
        c.press(Left);
        assert!(
            c.bug_pounce.is_some(),
            "near Pointer click should still trigger bug pounce"
        );

        // 2. 静止猫在 Text 指针正下方 600px 远处（冻结态）：不得跨屏瞬移。
        let mut c2 = Cat::new(600., 800., scale);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        c2.set_cursor_shape(CursorShape::Text);
        let mut t2 = 0.;
        c2.moved(600., 200., false, t2);
        c2.clip = Sleep;
        let prev2 = c2.position(scale);
        t2 += dt;
        c2.advance(dt, t2, 1600., 900., scale, false);
        let pos2 = c2.position(scale);
        let step2 = (pos2.0 - prev2.0).hypot(pos2.1 - prev2.1);
        assert!(
            step2 < 1.0,
            "distant Text target caused jump during freeze: step2={step2:.2}"
        );
    }

    #[test]
    fn new_interactions_scroll_yarn_combo_edge_vibe_and_night_work() {
        let dt = 1. / 60.;

        // 1. 滚轮刨坑输出土坑与飞土星子，且快滚强度显著高于慢滚。
        let mut c = Cat::new(400., 400., 0.78);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        let mut t = 0.;
        for _ in 0..80 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        c.scroll(0, -1);
        let mut slow_intensity = 0.0_f32;
        let mut slow_mound = 0.0_f32;
        for _ in 0..10 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            if let Some((_, _, inten)) = pose.scroll_dig {
                slow_intensity = slow_intensity.max(inten);
            }
            if let Some((mound, _)) = pose.dig_mound {
                slow_mound = slow_mound.max(mound);
            }
        }
        assert!(
            slow_intensity > 0.05,
            "single scroll should emit scroll_dig: slow={slow_intensity:.2}"
        );
        // 连续快速滚轮持续增强刨坑与飞土星子，同时在身后堆高小土堆并溅上猫毛。
        for _ in 0..10 {
            c.scroll(0, -1);
            t += dt;
            c.advance(dt, t, 1200., 800., 0.78, false);
        }
        let mut fast_intensity = 0.0_f32;
        let mut fast_mound = 0.0_f32;
        let mut max_coat = 0.0_f32;
        for _ in 0..10 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            if let Some((_, _, inten)) = pose.scroll_dig {
                fast_intensity = fast_intensity.max(inten);
            }
            if let Some((mound, _)) = pose.dig_mound {
                fast_mound = fast_mound.max(mound);
            }
            if let Some((amt, _)) = pose.dig_coat {
                max_coat = max_coat.max(amt);
            }
        }
        assert!(
            fast_intensity > slow_intensity + 0.25,
            "rapid scrolling should intensify pit digging: slow={slow_intensity:.2} fast={fast_intensity:.2}"
        );
        assert!(
            fast_mound > slow_mound && slow_mound > 0.0,
            "dirt mound should accumulate behind cat while scrolling: slow={slow_mound:.2} fast={fast_mound:.2}"
        );
        assert!(
            max_coat > 0.2,
            "flying dirt and stardust should splash onto cat coat: coat={max_coat:.2}"
        );
        // 停滚后原地保留土堆；再次原地滚动继续向上叠加至无 6.0 封顶。
        let mut stayed_mound = 0.0_f32;
        for _ in 0..30 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            if let Some((mound, _)) = pose.dig_mound {
                stayed_mound = mound;
            }
        }
        assert!(
            stayed_mound > 0.0,
            "dirt mound should stay while cat stays put"
        );
        let mut grown_mound = stayed_mound;
        for _ in 0..260 {
            if t.rem_euclid(0.05) < dt {
                c.scroll(0, -4);
            }
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            if let Some((mound, _)) = pose.dig_mound {
                grown_mound = grown_mound.max(mound);
            }
        }
        assert!(
            grown_mound > 6.0,
            "dirt mound should grow continuously without cap like drool: {grown_mound:.2}"
        );
        // 滑动鼠标后土堆清零，下次再滚轮从零重新堆起。
        c.moved(760., 400., false, t);
        let mut last_mound = None;
        for _ in 0..90 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            last_mound = pose.dig_mound;
        }
        assert!(
            last_mound.is_none(),
            "sliding away should clear dirt mound: {last_mound:?}"
        );
        c.scroll(0, -1);
        let mut fresh_mound = 0.0_f32;
        for _ in 0..10 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.78, false);
            if let Some((mound, _)) = pose.dig_mound {
                fresh_mound = fresh_mound.max(mound);
            }
        }
        assert!(
            fresh_mound > 0.0 && fresh_mound < grown_mound * 0.5,
            "next scroll after slide should rebuild from scratch: fresh={fresh_mound:.2} prev={grown_mound:.2}"
        );

        // 2. 空白处快速三连点触发左右喵喵拳。
        let mut c2 = Cat::new(400., 400., 0.78);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for _ in 0..60 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        for _ in 0..3 {
            c2.press(Left);
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        assert!(
            c2.flurry > 0.3,
            "triple click should trigger meow flurry: {}",
            c2.flurry
        );

        // 3. 贴底边与贴右边分别激活 Bottom / Right 边缘扒边。
        let mut c3 = Cat::new(400., 770., 0.78);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
        }
        assert_eq!(c3.edge_perch.kind, EdgeKind::Bottom);
        assert!(c3.edge_perch.weight > 0.5);

        // 4. 音频播放中空闲坐姿驱动踩点晃脑。
        let mut c4 = Cat::new(400., 400., 0.78);
        c4.behaviors.rest = false;
        c4.behaviors.hunt = false;
        c4.set_audio_playing(true);
        let mut t4 = 0.;
        for _ in 0..80 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
        }
        assert!(
            c4.vibe_weight > 0.5 && c4.vibe_clock > 0.3,
            "audio playback should drive head-bob vibe: w={} clk={}",
            c4.vibe_weight,
            c4.vibe_clock
        );

        // 5. 深夜模式加快入睡并在睡眠态显示小弯月。
        let mut c5 = Cat::new(400., 400., 0.78);
        c5.behaviors.rest = false;
        c5.behaviors.hunt = false;
        c5.set_night_mode(true);
        let mut t5 = 0.;
        let mut saw_moon = false;
        for _ in 0..220 {
            t5 += dt;
            let pose = c5.advance(dt, t5, 1200., 800., 0.78, false);
            if c5.clip == Sleep {
                saw_moon |= pose.night_moon;
            }
        }
        assert!(saw_moon, "night_mode should display night_moon when asleep");
    }

    #[test]
    fn loaf_shake_startle_and_curious_question_work() {
        let dt = 1. / 60.;

        // 1. 安静坐姿后进入揣手手（面包猫）状态，loaf_weight 超过 0.5。
        let mut c1 = Cat::new(400., 400., 0.78);
        c1.behaviors.rest = false;
        c1.behaviors.hunt = false;
        c1.behaviors.easter = false;
        let mut t1 = 0.;
        let mut max_loaf = 0.0_f32;
        for _ in 0..150 {
            t1 += dt;
            c1.advance(dt, t1, 1200., 800., 0.78, false);
            max_loaf = max_loaf.max(c1.loaf_weight);
        }
        assert!(
            max_loaf > 0.5,
            "quiet Sit should transition into cat loaf: max_loaf={max_loaf:.2}"
        );

        // 2. 睡眠缓慢醒来后先伸大懒腰，再自动接波浪抖毛并输出头侧抖动线。
        let mut c2 = Cat::new(400., 400., 0.78);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        c2.behaviors.easter = false;
        let mut t2 = 0.;
        for _ in 0..260 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        assert_eq!(c2.clip, Sleep);
        c2.moved(410., 400., false, t2);
        let mut saw_stretch = false;
        let mut saw_shake = false;
        // Wake (2.8s) + 伸大懒腰 (1.15s) + 波浪抖毛 (0.62s) 约 274 帧，留足 320 帧观察完整衔接。
        for _ in 0..320 {
            t2 += dt;
            let pose = c2.advance(dt, t2, 1200., 800., 0.78, false);
            saw_stretch |= c2.cat_stretch > 0.;
            saw_shake |= pose.shake_lines.is_some();
        }
        assert!(
            saw_stretch && saw_shake,
            "calm Wake -> Idle should chain stretch into wave fur-shake (stretch={saw_stretch}, shake={saw_shake}, clip={:?}, fast_wake={}, shake_fur={:.3})",
            c2.clip,
            c2.fast_wake,
            c2.shake_fur
        );

        // 3. 安静待机时突然大幅甩鼠，先原地弹吓再平滑奔跑追赶。
        let mut c3 = Cat::new(400., 400., 0.78);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for _ in 0..80 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
        }
        assert!(matches!(c3.clip, Idle | Sit));
        c3.moved(800., 400., false, t3);
        assert!(c3.startle > 0., "sudden 400px flick should trigger startle");
        let mut prev = c3.position(0.78);
        let mut max_step = 0.0_f32;
        let mut moved_total = 0.0_f32;
        for _ in 0..120 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
            let cur = c3.position(0.78);
            let step = (cur.0 - prev.0).hypot(cur.1 - prev.1);
            max_step = max_step.max(step);
            moved_total += step;
            prev = cur;
        }
        assert!(
            max_step < 32.0 && moved_total > 120.0,
            "after startle hop cat should run smoothly: max_step={max_step:.2} moved={moved_total:.2}"
        );

        // 4. 切换到特殊光标形态时歪头并浮现小问号。
        let mut c4 = Cat::new(400., 400., 0.78);
        c4.behaviors.rest = false;
        c4.behaviors.hunt = false;
        let mut t4 = 0.;
        for _ in 0..60 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
        }
        c4.set_cursor_shape(CursorShape::Wait);
        let mut saw_question = false;
        for _ in 0..45 {
            t4 += dt;
            let pose = c4.advance(dt, t4, 1200., 800., 0.78, false);
            saw_question |= pose.question.is_some();
        }
        assert!(
            saw_question,
            "switching to Wait should tilt head and emit question mark"
        );
    }

    #[test]
    fn animation_bugfixes_and_linkages_work() {
        let dt = 1. / 60.;

        // 1. 高回报率多步快甩触发原地弹吓，追上停稳后自动接歪头问号。
        let mut c1 = Cat::new(400., 400., 0.78);
        c1.behaviors.rest = false;
        c1.behaviors.hunt = false;
        let mut t1 = 0.;
        for _ in 0..80 {
            t1 += dt;
            c1.advance(dt, t1, 1600., 900., 0.78, false);
        }
        for i in 1..=5 {
            t1 += 0.012;
            c1.moved(400. + i as f32 * 78., 400., false, t1);
            c1.advance(0.012, t1, 1600., 900., 0.78, false);
        }
        assert!(
            c1.startle > 0.,
            "multi-step high-refresh flick should trigger startle"
        );
        let mut saw_post_q = false;
        for _ in 0..160 {
            t1 += dt;
            let pose = c1.advance(dt, t1, 1600., 900., 0.78, false);
            saw_post_q |= pose.question.is_some();
        }
        assert!(
            saw_post_q,
            "after startle hop and settling cat should tilt head with question mark"
        );

        // 2. 刨坑沾满土星子停下后自动波浪抖毛抖干净。
        let mut c2 = Cat::new(400., 400., 0.78);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for _ in 0..60 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        c2.post_dig_next = Some(false);
        for _ in 0..40 {
            c2.scroll(0, -3);
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        let coated = c2.scroll_react.dirt_coat_level();
        assert!(coated > 0.48, "sustained digging should coat fur: {coated:.2}");
        let mut saw_auto_shake = false;
        for _ in 0..240 {
            t2 += dt;
            let pose = c2.advance(dt, t2, 1200., 800., 0.78, false);
            saw_auto_shake |= pose.shake_lines.is_some();
        }
        assert!(
            saw_auto_shake && c2.scroll_react.dirt_coat_level() < coated * 0.5,
            "dirt-coated cat should auto wave-shake off dirt: shook={saw_auto_shake} before={coated:.2} after={:.2}",
            c2.scroll_react.dirt_coat_level()
        );

        // 3. 听歌晃脑时音乐突然暂停 -> 歪头冒问号。
        let mut c3 = Cat::new(400., 400., 0.78);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        c3.set_audio_playing(true);
        let mut t3 = 0.;
        for _ in 0..80 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
        }
        assert!(c3.vibe_weight > 0.5);
        c3.set_audio_playing(false);
        let mut saw_music_q = false;
        for _ in 0..30 {
            t3 += dt;
            let pose = c3.advance(dt, t3, 1200., 800., 0.78, false);
            saw_music_q |= pose.question.is_some();
        }
        assert!(saw_music_q, "stopping audio mid-vibe should trigger curious ?");

        // 4. Text 悬停滚轮不刨坑堆土，流完口水移开后补舔嘴回味。
        let mut c4 = Cat::new(400., 400., 0.78);
        c4.behaviors.rest = false;
        c4.behaviors.hunt = false;
        c4.set_cursor_shape(CursorShape::Text);
        let mut t4 = 0.;
        for _ in 0..240 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
        }
        c4.scroll(0, -2);
        let mut saw_dig_in_text = false;
        for _ in 0..15 {
            t4 += dt;
            let pose = c4.advance(dt, t4, 1200., 800., 0.78, false);
            saw_dig_in_text |= pose.scroll_dig.is_some() || pose.dig_mound.is_some();
        }
        assert!(!saw_dig_in_text, "Text cursor scroll must not conflict with drool via pit digging");
        c4.set_cursor_shape(CursorShape::Default);
        assert!(c4.afterglow_lick > 0., "leaving drooling Text should trigger afterglow lick");

        // 5. NotAllowed 不冒问号；三连点喵喵拳不叠加单爪拍击，收尾后舔嘴。
        let mut c5 = Cat::new(400., 400., 0.78);
        c5.behaviors.rest = false;
        c5.behaviors.hunt = false;
        let mut t5 = 0.;
        for _ in 0..60 {
            t5 += dt;
            c5.advance(dt, t5, 1200., 800., 0.78, false);
        }
        c5.set_cursor_shape(CursorShape::NotAllowed);
        for _ in 0..20 {
            t5 += dt;
            let pose = c5.advance(dt, t5, 1200., 800., 0.78, false);
            assert!(pose.question.is_none(), "NotAllowed spook must not show ?");
        }
        c5.set_cursor_shape(CursorShape::Default);
        for _ in 0..3 {
            c5.press(Left);
            t5 += dt;
            c5.advance(dt, t5, 1200., 800., 0.78, false);
        }
        assert!(c5.flurry > 0. && !c5.layers.busy(), "triple-click flurry should cancel single strike");
        let mut saw_flurry_lick = false;
        for _ in 0..55 {
            t5 += dt;
            c5.advance(dt, t5, 1200., 800., 0.78, false);
            saw_flurry_lick |= c5.afterglow_lick > 0.;
        }
        assert!(saw_flurry_lick, "flurry finish should trigger afterglow lick");

        // 6. 锁屏屏蔽听歌晃脑和久坐抖毛。
        let mut c6 = Cat::new(400., 400., 0.78);
        c6.set_lock_mode();
        c6.set_audio_playing(true);
        let mut t6 = 0.;
        for _ in 0..260 {
            t6 += dt;
            let pose = c6.advance(dt, t6, 1200., 800., 0.78, false);
            assert_eq!(c6.vibe_weight, 0., "lock mode must suppress audio vibe");
            assert!(pose.shake_lines.is_none(), "lock mode must suppress idle fur shake");
        }

        // 7. 分级帧率（轻动画 60 FPS，奔跑/刨坑满 240 FPS）及奔跑/急停脚边扬尘。
        let mut c7 = Cat::new(400., 400., 0.78);
        c7.behaviors.rest = false;
        c7.behaviors.hunt = false;
        c7.set_audio_playing(true);
        let mut t7 = 0.;
        // 留足时间完成 Idle -> Sit 过渡（0.34s），再检查稳态轻动画 60 FPS 分级限帧。
        for _ in 0..100 {
            t7 += dt;
            c7.advance(dt, t7, 1600., 900., 0.78, false);
        }
        assert_eq!(c7.fps(240, false), 60, "gentle audio vibe should cap at 60 FPS");
        c7.set_audio_playing(false);
        c7.scroll(0, -2);
        t7 += dt;
        c7.advance(dt, t7, 1600., 900., 0.78, false);
        assert_eq!(c7.fps(240, false), 240, "active scroll digging should keep full 240 FPS");
        let mut saw_run_dust = false;
        for i in 1..=60 {
            t7 += dt;
            c7.moved(400. + i as f32 * 14., 400., false, t7);
            let pose = c7.advance(dt, t7, 1600., 900., 0.78, false);
            saw_run_dust |= pose.run_dust.is_some();
        }
        assert!(saw_run_dust, "sprinting or braking should emit run_dust puffs");
    }

    #[test]
    fn companion_features_stretch_pawprints_sneeze_typing_note_and_break_work() {
        let dt = 1. / 60.;

        // 1. 沾灰停滚第二次清理切换为打喷嚏 + 抹鼻子，并在喷嚏瞬间震散毛上土星子。
        let mut c1 = Cat::new(400., 400., 0.78);
        c1.behaviors.rest = false;
        c1.behaviors.hunt = false;
        let mut t1 = 0.;
        for _ in 0..60 {
            t1 += dt;
            c1.advance(dt, t1, 1200., 800., 0.78, false);
        }
        c1.post_dig_next = Some(true);
        for _ in 0..40 {
            c1.scroll(0, -3);
            t1 += dt;
            c1.advance(dt, t1, 1200., 800., 0.78, false);
        }
        let coated = c1.scroll_react.dirt_coat_level();
        assert!(coated > 0.48);
        let mut saw_sneeze_prop = false;
        for _ in 0..240 {
            t1 += dt;
            let pose = c1.advance(dt, t1, 1200., 800., 0.78, false);
            saw_sneeze_prop |= matches!(pose.prop, Some(Prop::Sneeze { .. }));
        }
        assert!(
            saw_sneeze_prop && c1.scroll_react.dirt_coat_level() < coated * 0.4,
            "second dig stop should sneeze out dust: sneeze={saw_sneeze_prop} before={coated:.2} after={:.2}",
            c1.scroll_react.dirt_coat_level()
        );

        // 2. 流完口水/挖土越多脚印步数越多（不设上限），跑开后越往后越干越小并自然淡出消失。
        let mut c2 = Cat::new(300., 400., 0.78);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        c2.set_cursor_shape(CursorShape::Text);
        let mut t2 = 0.;
        for _ in 0..240 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        let short_wet = c2.wet_paws;
        for _ in 0..900 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        let long_wet = c2.wet_paws;
        assert!(
            short_wet >= 3 && long_wet > short_wet,
            "longer drooling should charge more wet pawprints: short={short_wet} long={long_wet}"
        );
        // 持续流足够久（>18 步量级）不封顶增长。
        for _ in 0..2400 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        assert!(
            c2.wet_paws > 18,
            "wet pawprints must have no upper cap: {}",
            c2.wet_paws
        );
        c2.set_cursor_shape(CursorShape::Default);
        let mut saw_wet = false;
        let mut checked_back_to_front = false;
        for i in 1..=60 {
            t2 += dt;
            c2.moved(300. + i as f32 * 5., 400., false, t2);
            let pose = c2.advance(dt, t2, 1200., 800., 0.78, false);
            let active: Vec<&PawPrint> = pose
                .paw_prints
                .iter()
                .flatten()
                .filter(|p| p.kind == PawPrintKind::Wet)
                .collect();
            if !active.is_empty() {
                saw_wet = true;
            }
            if active.len() >= 2 {
                let oldest = active[0];
                let newest = active[active.len() - 1];
                assert!(
                    oldest.alpha < newest.alpha && oldest.strength <= newest.strength,
                    "trail must fade from back (oldest) to front (newest): oldest={oldest:?} newest={newest:?}"
                );
                checked_back_to_front = true;
            }
        }
        assert!(
            saw_wet && checked_back_to_front,
            "running after drooling should leave multi-step wet pawprints fading back-to-front"
        );
        for _ in 0..115 {
            t2 += dt;
            c2.advance(dt, t2, 1200., 800., 0.78, false);
        }
        assert!(c2.paw_trail.is_empty(), "pawprints should fade out cleanly");

        // 2b. 持续滚轮挖土越久，dirt_paws 越大且超过 18 步不封顶。
        let mut cd = Cat::new(400., 400., 0.78);
        cd.behaviors.rest = false;
        cd.behaviors.hunt = false;
        let mut td = 0.;
        for _ in 0..60 {
            td += dt;
            cd.advance(dt, td, 1200., 800., 0.78, false);
        }
        for _ in 0..15 {
            cd.scroll(0, -2);
            td += dt;
            cd.advance(dt, td, 1200., 800., 0.78, false);
        }
        let short_dirt = cd.dirt_paws;
        for _ in 0..240 {
            cd.scroll(0, -3);
            td += dt;
            cd.advance(dt, td, 1200., 800., 0.78, false);
        }
        let long_dirt = cd.dirt_paws;
        assert!(
            short_dirt >= 3 && long_dirt > short_dirt && long_dirt > 18,
            "longer digging should charge unbounded dirt pawprints: short={short_dirt} long={long_dirt}"
        );

        // 3. 打字节拍与停手轻叹气。
        let mut c3 = Cat::new(400., 400., 0.78);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
        }
        for _ in 0..3 {
            c3.key_tap();
        }
        assert!(c3.typing_energy > 0.5);
        c3.typing_streak = 13.0;
        let mut saw_sigh = false;
        for _ in 0..120 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
            saw_sigh |= c3.typing_sigh > 0.;
        }
        assert!(saw_sigh, "pausing after a long typing streak should sigh");

        // 4. 复制后嘴边叼小纸条并在尾段淡出放下。
        let mut c4 = Cat::new(400., 400., 0.78);
        c4.behaviors.rest = false;
        c4.behaviors.hunt = false;
        let mut t4 = 0.;
        for _ in 0..60 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
        }
        c4.clipboard_changed();
        t4 += dt;
        let note_pose = c4.advance(dt, t4, 1200., 800., 0.78, false);
        assert!(note_pose.carry_note.is_some());
        let mut saw_drop = false;
        for _ in 0..350 {
            t4 += dt;
            let pose = c4.advance(dt, t4, 1200., 800., 0.78, false);
            if let Some((_, drop, _)) = pose.carry_note {
                saw_drop |= drop > 0.3;
            }
        }
        assert!(saw_drop && c4.carry_note == 0., "carry_note should drop and clear");

        // 5. 久坐提醒触发伸大懒腰 + 小茶杯气泡，移动鼠标即刻收起。
        let mut c5 = Cat::new(400., 400., 0.78);
        c5.behaviors.rest = false;
        c5.behaviors.hunt = false;
        c5.break_pending = true;
        let mut t5 = 0.;
        let mut saw_tea = false;
        for _ in 0..120 {
            t5 += dt;
            let pose = c5.advance(dt, t5, 1200., 800., 0.78, false);
            saw_tea |= pose.break_tea.is_some();
        }
        assert!(saw_tea, "pending break should show break_tea bubble");
        c5.moved(430., 400., false, t5);
        t5 += dt;
        let after_move = c5.advance(dt, t5, 1200., 800., 0.78, false);
        assert!(after_move.break_tea.is_none(), "moving pointer should dismiss break_tea");
    }

    #[test]
    fn new_polish_bubble_drift_mute_inspect_rituals_work() {
        let dt = 1. / 60.;

        // 1. 深睡吹出鼻涕泡，猛甩鼠标吵醒瞬间“啵”地破裂成水珠。
        let mut c1 = Cat::new(400., 400., 0.78);
        c1.behaviors.rest = false;
        c1.behaviors.hunt = false;
        let mut t1 = 0.;
        let mut saw_bubble = false;
        for _ in 0..480 {
            t1 += dt;
            let pose = c1.advance(dt, t1, 1200., 800., 0.78, false);
            if matches!(pose.sleep_bubble, Some((sz, pop)) if sz > 0.25 && pop == 0.) {
                saw_bubble = true;
                break;
            }
        }
        assert!(saw_bubble, "deep sleep should breathe a sleep bubble");
        c1.moved(560., 400., false, t1);
        t1 += dt;
        let pop_pose = c1.advance(dt, t1, 1200., 800., 0.78, false);
        assert!(
            matches!(pop_pose.sleep_bubble, Some((_, pop)) if pop > 0.),
            "fast wake should pop the sleep bubble: {:?}",
            pop_pose.sleep_bubble
        );

        // 2. 高速奔跑时突然 180° 反向甩鼠触发甩尾漂移。
        let mut c2 = Cat::new(400., 400., 0.78);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        let mut t2 = 0.;
        for i in 1..=35 {
            t2 += dt;
            c2.moved(400. + i as f32 * 18., 400., false, t2);
            c2.advance(dt, t2, 1600., 900., 0.78, false);
        }
        let mut saw_drift = false;
        for i in 1..=25 {
            t2 += dt;
            c2.moved(1030. - i as f32 * 30., 400., false, t2);
            c2.advance(dt, t2, 1600., 900., 0.78, false);
            saw_drift |= c2.drift > 0.;
        }
        assert!(saw_drift, "180-degree high-speed reversal should trigger drift");

        // 3. 静音飞机耳 / 取消静音弹耳。
        let mut c3 = Cat::new(400., 400., 0.78);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        let mut t3 = 0.;
        for _ in 0..60 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
        }
        c3.set_muted(true, false);
        for _ in 0..20 {
            t3 += dt;
            c3.advance(dt, t3, 1200., 800., 0.78, false);
        }
        assert!(c3.mute_ears > 0.5, "muting should flatten airplane ears");
        c3.set_muted(false, false);
        assert!(c3.unmute_perk > 0.3, "unmuting should perk ears up");

        // 4. 清晨首次慢醒伸完懒腰补一声招呼喵；午后睡眠轻柔小翻身。
        let mut c4 = Cat::new(400., 400., 0.78);
        c4.behaviors.rest = false;
        c4.behaviors.hunt = false;
        c4.set_time_period(TimePeriod::Morning);
        let mut t4 = 0.;
        for _ in 0..260 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
        }
        c4.moved(410., 400., false, t4);
        let mut saw_morning_meow = false;
        for _ in 0..320 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
            saw_morning_meow |= c4.layers.meowing();
        }
        assert!(
            saw_morning_meow && c4.morning_greeted,
            "morning first calm wake should meow a greeting once"
        );
        c4.behaviors.easter = false;
        c4.set_time_period(TimePeriod::Afternoon);
        for _ in 0..780 {
            t4 += dt;
            c4.advance(dt, t4, 1200., 800., 0.78, false);
        }
        assert!(c4.clip == Sleep && c4.afternoon_roll_clock > 4.0);
    }

    #[test]
    fn xiaohei_mode_lengthens_tail_spawns_heixiu_and_flaps_wings() {
        let dt = 1. / 60.;
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        c.set_xiaohei(true);
        let mut t = 0.;
        let mut saw_heixiu = false;
        for _ in 0..160 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.55, false);
            saw_heixiu |= pose.heixiu.iter().any(Option::is_some);
        }
        assert!(saw_heixiu, "xiaohei should split out bouncing heixiu blobs when idle");
        // 触发飞扑或弹吓时应展开腾空迷你黑翅膀。
        c.startle = 0.28;
        let mut saw_wings = false;
        for _ in 0..12 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.55, false);
            saw_wings |= pose.xiaohei_wings.is_some();
        }
        assert!(saw_wings, "xiaohei should open mini black wings when airborne");
        // 对比默认黑猫与青耳小黑尾巴长度倍率。
        let mut f_plain = Idle.frame(0.1);
        let p_plain = f_plain.solve();
        f_plain.tail_scale = 1.38;
        let p_long = f_plain.solve();
        let len_of = |p: &Pose| {
            let a = p.joints[30];
            let b = p.joints[42];
            ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2) + (b.2 - a.2).powi(2)).sqrt()
        };
        assert!(
            len_of(&p_long) > len_of(&p_plain) * 1.3,
            "xiaohei tail should be clearly elongated"
        );
    }

    #[test]
    fn xiaohei_linkages_heixiu_moods_and_space_ring() {
        let dt = 1. / 60.;
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        c.set_xiaohei(true);
        let mut t = 0.;

        // 拖拽毛线球（held = true）时两颗嘿咻都应上前陪玩。
        let mut both_held = false;
        for _ in 0..90 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.55, true);
            both_held |= pose.heixiu[0].is_some() && pose.heixiu[1].is_some();
        }
        assert!(both_held, "both heixiu should help when dragging yarn ball");

        // 滚轮刨坑时嘿咻也应保持出场陪挖。
        c.scroll(0, 120);
        let mut dig_heixiu = false;
        for _ in 0..40 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.55, false);
            dig_heixiu |= pose.heixiu.iter().any(Option::is_some);
        }
        assert!(dig_heixiu, "heixiu should accompany scroll pit-digging");

        // 静音/生气 -> 死鱼眼；疑惑/久坐提醒 -> 豆豆眼；呼噜/摸头 -> 腮红。
        c.set_muted(true, false);
        for _ in 0..15 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.55, false);
        }
        t += dt;
        assert_eq!(
            c.advance(dt, t, 1200., 800., 0.55, false).xiaohei_mood,
            XiaoheiMood::Deadpan
        );
        c.set_muted(false, true);
        c.behaviors.easter = true;
        c.grumpy = 1.0;
        t += dt;
        assert_eq!(
            c.advance(dt, t, 1200., 800., 0.55, false).xiaohei_mood,
            XiaoheiMood::Deadpan
        );
        c.behaviors.easter = false;
        c.grumpy = 0.;
        c.curious = 1.0;
        t += dt;
        assert_eq!(
            c.advance(dt, t, 1200., 800., 0.55, false).xiaohei_mood,
            XiaoheiMood::DotEyes
        );
        c.curious = 0.;
        c.clip = Purr;
        t += dt;
        assert_eq!(
            c.advance(dt, t, 1200., 800., 0.55, false).xiaohei_mood,
            XiaoheiMood::Blush
        );

        // 点击小瓢虫飞扑触发空间环；关闭青耳小黑立即清空。
        c.clip = Idle;
        for _ in 0..60 {
            if !c.chase.dashing() {
                break;
            }
            t += dt;
            c.advance(dt, t, 1200., 800., 0.55, false);
        }
        c.set_cursor_shape(CursorShape::Pointer);
        c.target = (c.chase.x + 20., c.chase.y + 10.);
        c.press(Left);
        t += dt;
        let p_ring = c.advance(dt, t, 1200., 800., 0.55, false);
        assert!(
            p_ring.space_ring.is_some(),
            "bug pounce should trigger space ring: clip={:?} dash={} fetch={} xh={} lock={} ring={:?} pounce={:?}",
            c.clip,
            c.chase.dashing(),
            c.fetching,
            c.xiaohei,
            c.lock_mode,
            c.space_ring,
            c.bug_pounce,
        );
        c.set_xiaohei(false);
        assert!(c.space_ring.is_none());
    }

    #[test]
    fn small_scale_readable_interactions_work() {
        let dt = 1. / 60.;
        // 1. 叼纸条期间敲键盘触发甩头抛出。
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        let mut t = 0.;
        for _ in 0..60 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.55, false);
        }
        c.clipboard_changed();
        c.key_tap();
        t += dt;
        let tossed = c.advance(dt, t, 1200., 800., 0.55, false).carry_note;
        assert!(matches!(tossed, Some((_, _, true))), "key_tap should toss carry_note: {tossed:?}");

        // 2. 小黄瓜停留超过 1.5s 后进入后退状态。
        let mut c2 = Cat::new(400., 400., 0.55);
        c2.behaviors.rest = false;
        c2.behaviors.hunt = false;
        c2.behaviors.easter = false;
        for _ in 0..60 {
            t += dt;
            c2.advance(dt, t, 1200., 800., 0.55, false);
        }
        c2.set_cursor_shape(CursorShape::NotAllowed);
        for _ in 0..140 {
            t += dt;
            c2.advance(dt, t, 1200., 800., 0.55, false);
        }
        assert!(
            c2.interact.cucumber_retreat() > 0.5,
            "cucumber should trigger cautious retreat after 1.5s"
        );

        // 3. 青耳小黑普通单独追球时嘿咻保持收回，仅在协作招式时迅速出场。
        let mut c3 = Cat::new(400., 400., 0.55);
        c3.behaviors.rest = false;
        c3.behaviors.hunt = false;
        c3.behaviors.easter = false;
        c3.set_xiaohei(true);
        c3.clip = Idle;
        c3.fetching = true;
        c3.heixiu_swap_cooldown = 10.0;
        let mut solo_spawned = false;
        for _ in 0..25 {
            t += dt;
            let pose = c3.advance(dt, t, 1200., 800., 0.55, false);
            solo_spawned |= pose.heixiu[0].is_some() || pose.heixiu[1].is_some();
        }
        assert!(
            !solo_spawned,
            "heixiu should stay retracted during plain solo fetching"
        );
        c3.play_fetch_trick(FetchTrick::HeixiuDoubleTeam);
        let mut both_fetch = false;
        for _ in 0..25 {
            t += dt;
            let pose = c3.advance(dt, t, 1200., 800., 0.55, false);
            both_fetch |= pose.heixiu[0].is_some() && pose.heixiu[1].is_some();
        }
        assert!(
            both_fetch,
            "both heixiu should pop out during HeixiuDoubleTeam"
        );

        // 4. 奔跑中连续转向时应积累有效转弯角速度用于甩尾惯性。
        let mut c4 = Cat::new(200., 400., 0.55);
        c4.behaviors.rest = false;
        c4.behaviors.hunt = false;
        c4.behaviors.easter = false;
        c4.clip = Run;
        for i in 0..20 {
            t += dt;
            c4.yaw += 0.08;
            c4.moved(200. + i as f32 * 18., 400. + i as f32 * 10., false, t);
            c4.advance(dt, t, 1200., 800., 0.55, false);
        }
        assert!(c4.turn_rate.abs() > 0.5, "fast turning run should build turn_rate: {}", c4.turn_rate);
    }

    #[test]
    fn reunion_notify_chime_and_heixiu_idle_play_work() {
        let dt = 1. / 60.;
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.rest = false;
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        c.set_xiaohei(true);
        let mut t = 0.;
        for _ in 0..60 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.55, false);
        }

        // 1. 离开超过 5 分钟回来动鼠标触发久别重逢，且醒来时不与伸大懒腰打架。
        c.clip = Wake;
        c.phase = 0.99;
        c.fast_wake = false;
        c.work_idle_gap = REUNION_GAP_SECS + 10.0;
        c.moved(440., 420., false, t);
        assert!(c.reunion_pending, "moving after 5 min idle should queue reunion");
        t += dt;
        let _wake_end = c.advance(dt, t, 1200., 800., 0.55, false);
        assert_eq!(c.cat_stretch, 0., "reunion should skip wake stretch");
        t += dt;
        let _wake_end = c.advance(dt, t, 1200., 800., 0.55, false);
        assert_eq!(c.cat_stretch, 0., "reunion should skip wake stretch");
        let mut saw_reunion = false;
        for _ in 0..45 {
            t += dt;
            let rp = c.advance(dt, t, 1200., 800., 0.55, false);
            if c.reunion > 0. && rp.face[6] > 0. {
                saw_reunion = true;
                break;
            }
        }
        assert!(
            saw_reunion && c.cat_stretch == 0.,
            "reunion should take priority over wake stretch and pop hearts: clip={:?} pending={} reunion={} stretch={}",
            c.clip,
            c.reunion_pending,
            c.reunion,
            c.cat_stretch
        );

        // 2. 桌面通知触发感叹号气泡。
        c.desktop_notify();
        t += dt;
        let mut saw_alert = false;
        for _ in 0..10 {
            t += dt;
            saw_alert |= c.advance(dt, t, 1200., 800., 0.55, false).notify_alert.is_some();
        }
        assert!(saw_alert, "desktop_notify should emit notify_alert");

        // 3. 整点轻报时在清醒空闲时触发小圆钟。
        c.reunion = 0.;
        c.idle = 1.0;
        c.clip = Idle;
        c.trigger_hour_chime(15);
        let mut saw_chime = None;
        for _ in 0..15 {
            t += dt;
            if let Some(ch) = c.advance(dt, t, 1200., 800., 0.55, false).hour_chime {
                saw_chime = Some(ch);
            }
        }
        assert!(
            matches!(saw_chime, Some((_, _, 3))),
            "15:00 chime should point clock hand to 3: {saw_chime:?}"
        );

        // 4. 青耳小黑纯待机超过 6s 后应轮换叠罗汉与绕圈追逐模式。
        c.chime_timer = 0.;
        c.notify_alert = 0.;
        c.idle = 7.0;
        c.heixiu_weight = [1.0, 1.0];
        let mut modes = [false; 3];
        let mut saw_behind = false;
        let mut saw_front = false;
        for _ in 0..800 {
            t += dt;
            c.clip = Idle;
            c.idle = 7.0;
            let pose = c.advance(dt, t, 1200., 800., 0.55, false);
            modes[c.heixiu_idle_mode as usize] = true;
            if c.heixiu_idle_mode == 2 {
                for &(.., behind) in pose.heixiu.iter().flatten() {
                    if behind {
                        saw_behind = true;
                    } else {
                        saw_front = true;
                    }
                }
            }
        }
        assert!(
            modes[1] && modes[2] && saw_behind && saw_front,
            "heixiu idle play should cycle stack/orbit with front/back layering: modes={modes:?} behind={saw_behind} front={saw_front}"
        );
    }

    #[test]
    fn realistic_nestle_top_edge_and_sprint_work() {
        let dt = 1. / 60.;
        // 1. 睡前踩窝转半圈后再衔接躺下。
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        c.behaviors.rest = true;
        c.nestle_armed = true;
        c.clip = Sit;
        c.idle = 3.2;
        let start_yaw = c.yaw;
        let mut saw_nestle = false;
        let mut saw_lie = false;
        let mut max_yaw_delta = 0.0_f32;
        let mut loaf_dropped = false;
        c.loaf_weight = 0.9;
        let mut t = 0.;
        for _ in 0..450 {
            t += dt;
            c.advance(dt, t, 1200., 800., 0.55, false);
            if c.nestle_circle > 0. {
                saw_nestle = true;
                loaf_dropped |= c.loaf_weight < 0.85;
                let dy = (c.yaw - start_yaw).sin().atan2((c.yaw - start_yaw).cos()).abs();
                max_yaw_delta = max_yaw_delta.max(dy);
            }
            if matches!(c.clip, LieDown | Sleep) {
                saw_lie = true;
                break;
            }
        }
        assert!(
            saw_nestle && loaf_dropped && max_yaw_delta > 0.5 && saw_lie,
            "nestle={saw_nestle} loaf_dropped={loaf_dropped} dy={max_yaw_delta:.2} lie={saw_lie} clip={:?} idle={:.2}",
            c.clip,
            c.idle
        );

        // 2. 鼠标停靠屏幕顶边触发扒顶向下张望。
        let mut c2 = Cat::new(400., 22., 0.55);
        c2.behaviors.hunt = false;
        c2.behaviors.easter = false;
        c2.behaviors.rest = false;
        for _ in 0..80 {
            t += dt;
            c2.advance(dt, t, 1200., 800., 0.55, false);
        }
        assert_eq!(c2.edge_perch.kind, EdgeKind::Top);
        assert!(c2.edge_perch.weight > 0.5);

        // 3. 持续全速冲刺应累积 sprint_weight。
        let mut c3 = Cat::new(100., 400., 0.55);
        c3.behaviors.hunt = false;
        c3.behaviors.easter = false;
        c3.behaviors.rest = false;
        for i in 0..45 {
            t += dt;
            c3.moved(100. + i as f32 * 24., 400., false, t);
            c3.advance(dt, t, 1400., 800., 0.55, false);
        }
        assert!(c3.sprint_weight > 0.35, "sustained fast run should raise sprint_weight: {}", c3.sprint_weight);
    }

    #[test]
    fn realistic_yawn_landing_post_sprint_and_sleep_stir_work() {
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 午后坐稳（且已活动过一次）先打大哈欠张嘴眯眼，再进入趴下流程。
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        c.behaviors.rest = true;
        c.time_period = TimePeriod::Afternoon;
        c.yawn_armed = true;
        c.clip = Sit;
        c.idle = 1.75;
        let mut saw_yawn = false;
        let mut max_mouth = 0.0_f32;
        let mut min_eye = 1.0_f32;
        for _ in 0..260 {
            t += dt;
            let pose = c.advance(dt, t, 1200., 800., 0.55, false);
            if c.yawn_timer > 0. {
                saw_yawn = true;
                max_mouth = max_mouth.max(pose.face[10]);
                min_eye = min_eye.min(pose.face[0]);
            }
        }
        assert!(
            saw_yawn && max_mouth > 0.9 && min_eye < 0.25,
            "expected afternoon yawn: saw={saw_yawn} mouth={max_mouth:.2} min_eye={min_eye:.2}"
        );

        // 2. 弹吓跳跃与小瓢虫飞扑落地后应触发 landing_squash 缓冲。
        let mut cs = Cat::new(400., 400., 0.55);
        cs.behaviors.hunt = false;
        cs.behaviors.easter = false;
        cs.behaviors.rest = false;
        cs.clip = Idle;
        cs.startle = 0.03;
        let mut saw_startle_land = false;
        for _ in 0..10 {
            t += dt;
            cs.advance(dt, t, 1200., 800., 0.55, false);
            saw_startle_land |= cs.landing_squash > 0.;
        }
        assert!(saw_startle_land, "startle finish should trigger landing squash");

        let mut cp = Cat::new(400., 400., 0.55);
        cp.behaviors.hunt = false;
        cp.behaviors.easter = false;
        cp.behaviors.rest = false;
        cp.clip = Idle;
        cp.bug_pounce = Some((BUG_POUNCE_DUR - 0.02, Some((400., 400.))));
        let mut saw_pounce_land = false;
        for _ in 0..6 {
            t += dt;
            cp.advance(dt, t, 1200., 800., 0.55, false);
            saw_pounce_land |= cp.landing_squash > 0.;
        }
        assert!(saw_pounce_land, "bug pounce finish should trigger landing squash");

        // 3. 持续全速奔跑停稳后触发 post_sprint 喘息平复。
        let mut cr = Cat::new(100., 400., 0.55);
        cr.behaviors.hunt = false;
        cr.behaviors.easter = false;
        cr.behaviors.rest = false;
        for i in 0..55 {
            t += dt;
            cr.moved(100. + i as f32 * 22., 400., false, t);
            cr.advance(dt, t, 1600., 800., 0.55, false);
        }
        assert!(
            cr.sprint_stamina >= 0.4,
            "sustained sprint should build stamina: {:.2}",
            cr.sprint_stamina
        );
        let mut saw_post_sprint = false;
        for _ in 0..120 {
            t += dt;
            cr.advance(dt, t, 1600., 800., 0.55, false);
            if cr.post_sprint > 0. {
                saw_post_sprint = true;
                break;
            }
        }
        assert!(
            saw_post_sprint,
            "stopping after long sprint should trigger post_sprint settle (stamina={:.2} clip={:?})",
            cr.sprint_stamina,
            cr.clip
        );

        // 4. 熟睡中极轻微动静（5px）只抽耳甩尾不吵醒，稍大位移（12px）正常醒来。
        let mut cw = Cat::new(400., 400., 0.55);
        cw.behaviors.hunt = false;
        cw.behaviors.easter = false;
        cw.behaviors.rest = false;
        for _ in 0..260 {
            t += dt;
            cw.advance(dt, t, 1200., 800., 0.55, false);
        }
        assert_eq!(cw.clip, Sleep);
        assert_eq!(cw.fps(240, true), 12);
        let base_pose = cw.advance(dt, t + dt, 1200., 800., 0.55, false);
        cw.moved(405., 400., false, t + 0.1);
        assert_eq!(cw.clip, Sleep, "tiny 5px nudge should not wake sleeping cat");
        assert!(cw.sleep_stir > 0., "tiny 5px nudge should trigger sleep_stir");
        assert_eq!(cw.fps(240, true), 30, "sleep_stir should temporarily run at 30 FPS");
        let mut max_ear_delta = 0.0_f32;
        for _ in 0..50 {
            t += dt;
            let p = cw.advance(dt, t, 1200., 800., 0.55, false);
            max_ear_delta = max_ear_delta
                .max((p.shape[5] - base_pose.shape[5]).abs())
                .max((p.shape[7] - base_pose.shape[7]).abs());
        }
        assert!(max_ear_delta > 0.25, "sleep_stir should twitch ear: {max_ear_delta:.2}");
        assert_eq!(cw.fps(240, true), 12, "sleep_stir should settle back to 12 FPS");
        cw.moved(417., 400., false, t + 0.1);
        assert_eq!(cw.clip, Wake, "12px nudge should wake sleeping cat");
    }

    #[test]
    fn new_interactions_wiggle_treasure_hold_orbit_and_heixiu_poke_work() {
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 逗猫棒式小幅慢晃（单程 0.4s、±32px 往返）触发扭屁股蓄力 -> 短扑 -> 落地缓冲。
        let mut c1 = Cat::new(400., 400., 0.55);
        c1.behaviors.easter = false;
        c1.behaviors.rest = false;
        c1.clip = Idle;
        let (wand_x, wand_y) = c1.target;
        let mut saw_wiggle = false;
        let mut saw_pounce = false;
        let mut saw_land = false;
        // 先在猫眼前慢晃两段折返（左->右->左->右）。
        for seg in 0..4 {
            let (x0, x1) = if seg % 2 == 0 {
                (wand_x, wand_x + 32.)
            } else {
                (wand_x + 32., wand_x)
            };
            for k in 0..24 {
                t += dt;
                let u = k as f32 / 23.;
                c1.moved(x0 + (x1 - x0) * u, wand_y, false, t);
                c1.advance(dt, t, 1200., 800., 0.55, false);
                saw_wiggle |= c1.butt_wiggle > 0.;
            }
        }
        for _ in 0..100 {
            t += dt;
            c1.advance(dt, t, 1200., 800., 0.55, false);
            saw_wiggle |= c1.butt_wiggle > 0.;
            saw_pounce |= c1.butt_wiggle_pounce > 0.;
            saw_land |= c1.landing_squash > 0.;
        }
        assert!(
            saw_wiggle && saw_pounce && saw_land,
            "wand tease should wiggle -> pounce -> land: wiggle={saw_wiggle} pounce={saw_pounce} land={saw_land}"
        );

        // 2. 滚轮深挖刨出小宝贝（常规小鱼骨头 / 青耳小黑薄荷灵珠）。
        for xh in [false, true] {
            let mut cd = Cat::new(400., 400., 0.55);
            cd.behaviors.hunt = false;
            cd.behaviors.rest = false;
            cd.set_xiaohei(xh);
            cd.clip = Idle;
            let mut saw_treasure = None;
            for _ in 0..240 {
                cd.scroll(0, -4);
                t += dt;
                let pose = cd.advance(dt, t, 1200., 800., 0.55, false);
                if let Some(Prop::Treasure { orb, .. }) = pose.prop {
                    saw_treasure = Some(orb);
                    break;
                }
            }
            assert_eq!(
                saw_treasure,
                Some(xh),
                "deep scroll digging should yield treasure orb={xh}"
            );
        }

        // 3. 左键长按未拖动超过 0.3s 进入屏息盯梢，松手后恢复。
        let mut ch = Cat::new(400., 400., 0.55);
        ch.behaviors.hunt = false;
        ch.behaviors.easter = false;
        ch.behaviors.rest = false;
        ch.clip = Idle;
        ch.set_left_down(true);
        for _ in 0..45 {
            t += dt;
            ch.advance(dt, t, 1200., 800., 0.55, false);
        }
        assert!(ch.hold_stare_weight > 0.5 && ch.stalking());
        ch.set_left_down(false);
        for _ in 0..40 {
            t += dt;
            ch.advance(dt, t, 1200., 800., 0.55, false);
        }
        assert!(ch.hold_stare_weight < 0.05);

        // 4. 慢速绕着静坐小猫转圈时，先抬头领转再触发身子跟转。
        let mut co = Cat::new(400., 400., 0.55);
        co.behaviors.hunt = false;
        co.behaviors.easter = false;
        co.behaviors.rest = false;
        co.clip = Sit;
        let init_yaw = co.yaw;
        let mut saw_catchup = false;
        for step in 0..35 {
            t += dt;
            co.chase.yaw = init_yaw + step as f32 * 0.03;
            co.advance(dt, t, 1200., 800., 0.55, false);
            saw_catchup |= co.orbit_catching_up;
        }
        assert!(
            saw_catchup,
            "slow orbit around sitting cat should trigger delayed body catch-up"
        );

        // 5. 青耳小黑停稳后嘿咻偷戳静止黑点并回调液态黑点轻弹；移走取消，点击助威。
        let mut cx = Cat::new(400., 400., 0.55);
        cx.behaviors.hunt = false;
        cx.behaviors.easter = false;
        cx.behaviors.rest = false;
        cx.set_xiaohei(true);
        cx.clip = Sit;
        let (px, py) = cx.position(0.55);
        cx.target = (px + 28., py + 6.);
        cx.idle = 1.9;
        cx.heixiu_weight = [1.0, 1.0];
        let mut saw_poke = false;
        let mut saw_boop = false;
        for _ in 0..80 {
            t += dt;
            cx.advance(dt, t, 1200., 800., 0.55, false);
            saw_poke |= cx.heixiu_poke.is_some();
            saw_boop |= cx.take_droplet_boop();
        }
        assert!(
            saw_poke && saw_boop,
            "xiaohei idle should send heixiu to poke droplet: poke={saw_poke} boop={saw_boop}"
        );
        cx.heixiu_poke = Some((0.2, 30., 5., false));
        cx.moved(px + 90., py + 20., false, t + 0.1);
        assert!(cx.heixiu_poke.is_none(), "moving pointer must cancel heixiu poke");
        cx.press(Left);
        assert!(cx.heixiu_cheer > 0., "clicking in xiaohei mode should cheer heixiu");
    }

    #[test]
    fn fetch_tricks_animate_smoothly_and_never_overlap_strike() {
        let dt = 1. / 60.;
        let tricks = [
            FetchTrick::Pounce,
            FetchTrick::Stalk,
            FetchTrick::SpinKick { dir: 1.0 },
            FetchTrick::BunnyKick { side: 1.0 },
            FetchTrick::HeadBoop,
            FetchTrick::RallyPerk,
            FetchTrick::CrabFeint { side: 1.0 },
            FetchTrick::JuggleTap,
            FetchTrick::BackHeel { side: 1.0 },
            FetchTrick::BackflipKick,
            FetchTrick::WallReboundDrift { side: 1.0 },
            FetchTrick::WatchZip { side: 1.0 },
            FetchTrick::HeixiuAssist,
            FetchTrick::HeixiuDoubleTeam,
            FetchTrick::TailWhip { side: 1.0 },
        ];
        let mut base = Cat::new(400., 400., 0.55);
        base.behaviors.hunt = false;
        base.behaviors.easter = false;
        base.behaviors.rest = false;
        base.chase_ball(460., 400., 0.0);
        let mut t0 = 0.0_f64;
        let mut rest_pose = base.advance(dt, t0, 1200., 800., 0.55, false);
        for _ in 0..20 {
            t0 += dt;
            rest_pose = base.advance(dt, t0, 1200., 800., 0.55, false);
        }

        for trick in tricks {
            let mut c = Cat::new(400., 400., 0.55);
            c.behaviors.hunt = false;
            c.behaviors.easter = false;
            c.behaviors.rest = false;
            if matches!(
                trick,
                FetchTrick::HeixiuAssist
                    | FetchTrick::HeixiuDoubleTeam
                    | FetchTrick::TailWhip { .. }
            ) {
                c.set_xiaohei(true);
                c.heixiu_weight = [1.0, 1.0];
            }
            c.chase_ball(460., 400., 0.0);
            let mut t = 0.0_f64;
            for _ in 0..20 {
                t += dt;
                let _ = c.advance(dt, t, 1200., 800., 0.55, false);
            }
            if trick.is_contact() {
                // 接触类花式动作触发前即使正在单爪挥拍，也必须先取消挥拍保持互斥。
                c.press(Left);
                t += dt;
                let _ = c.advance(dt, t, 1200., 800., 0.55, false);
                assert!(c.layers.strike_progress().is_some());
            }
            if matches!(trick, FetchTrick::WallReboundDrift { .. }) {
                c.chase.advance(0.016, t, 1200., 800., 0.55, false);
                c.chase_ball(700., 400., t);
                for _ in 0..6 {
                    t += dt;
                    let _ = c.advance(dt, t, 1200., 800., 0.55, false);
                }
            }
            c.play_fetch_trick(trick);
            assert_eq!(c.active_fetch_trick(), Some(trick));
            if matches!(trick, FetchTrick::WallReboundDrift { .. }) {
                assert!(c.brake_dust > 0.2, "WallReboundDrift should kick up brake dust");
            }
            if trick.is_contact() {
                assert!(
                    c.layers.strike_progress().is_none(),
                    "{trick:?} must cancel single-paw strike"
                );
            }
            assert_eq!(c.fps(240, false), 240, "{trick:?} must stay at full 240Hz");

            let steps = (trick.duration() as f64 / dt).ceil() as usize;
            let mut max_yaw_delta = 0.0_f32;
            let mut max_head_up = 0.0_f32;
            let mut max_head_pitch_delta = 0.0_f32;
            let mut max_leg_delta = 0.0_f32;
            let mut max_heixiu_dx = 0.0_f32;
            let mut max_heixiu1_dx = 0.0_f32;
            let mut tail_min_x = f32::MAX;
            let mut tail_max_x = f32::MIN;
            for _ in 0..steps {
                t += dt;
                let pose = c.advance(dt, t, 1200., 800., 0.55, false);
                assert!(
                    pose.yaw.is_finite()
                        && pose.joints.iter().all(|j| j.0.is_finite() && j.1.is_finite() && j.2.is_finite()),
                    "{trick:?} produced non-finite pose values"
                );
                let dyaw = (pose.yaw - rest_pose.yaw)
                    .sin()
                    .atan2((pose.yaw - rest_pose.yaw).cos())
                    .abs();
                max_yaw_delta = max_yaw_delta.max(dyaw);
                max_head_up = max_head_up.max(rest_pose.joints[4].1 - pose.joints[4].1);
                max_head_pitch_delta =
                    max_head_pitch_delta.max((pose.joints[9].1 - rest_pose.joints[9].1).abs());
                for j in 10..26 {
                    let dj = (pose.joints[j].0 - rest_pose.joints[j].0)
                        .hypot(pose.joints[j].1 - rest_pose.joints[j].1);
                    max_leg_delta = max_leg_delta.max(dj);
                }
                if let Some((hx, _, _, _, _, _)) = pose.heixiu[0] {
                    max_heixiu_dx = max_heixiu_dx.max(hx.abs());
                }
                if let Some((hx1, _, _, _, _, _)) = pose.heixiu[1] {
                    max_heixiu1_dx = max_heixiu1_dx.max(hx1.abs());
                }
                tail_min_x = tail_min_x.min(pose.joints[42].0);
                tail_max_x = tail_max_x.max(pose.joints[42].0);
            }
            match trick {
                FetchTrick::SpinKick { .. } => {
                    assert!(
                        max_yaw_delta > 1.2,
                        "SpinKick should visibly rotate cat body: max_yaw_delta={max_yaw_delta:.2}"
                    );
                }
                FetchTrick::BunnyKick { .. } => {
                    assert!(
                        max_leg_delta > 6.0,
                        "BunnyKick should roll onto side and alternate hind paws: max_leg_delta={max_leg_delta:.2}"
                    );
                }
                FetchTrick::HeadBoop => {
                    assert!(
                        max_head_pitch_delta > 0.15,
                        "HeadBoop should visibly dip and pop head: pitch_delta={max_head_pitch_delta:.2}"
                    );
                }
                FetchTrick::RallyPerk => {
                    assert!(
                        max_head_up > 4.0,
                        "RallyPerk should hop upward: max_head_up={max_head_up:.2}"
                    );
                }
                FetchTrick::Pounce => {
                    assert!(
                        max_head_up > 6.0,
                        "Pounce should hop upward: max_head_up={max_head_up:.2}"
                    );
                }
                FetchTrick::CrabFeint { .. } => {
                    assert!(
                        max_yaw_delta > 0.6 && max_head_up > 4.0,
                        "CrabFeint should turn sideways and hop: dyaw={max_yaw_delta:.2} head_up={max_head_up:.2}"
                    );
                }
                FetchTrick::JuggleTap => {
                    assert!(
                        max_leg_delta > 6.0,
                        "JuggleTap should visibly alternate front paws: max_leg_delta={max_leg_delta:.2}"
                    );
                }
                FetchTrick::BackHeel { .. } => {
                    assert!(
                        max_yaw_delta > 1.2 && max_leg_delta > 6.0,
                        "BackHeel should turn around and kick hind legs: dyaw={max_yaw_delta:.2} leg={max_leg_delta:.2}"
                    );
                }
                FetchTrick::BackflipKick => {
                    assert!(
                        max_head_up > 10.0,
                        "BackflipKick should launch high into backflip: max_head_up={max_head_up:.2}"
                    );
                }
                FetchTrick::WatchZip { .. } => {
                    assert!(
                        max_head_pitch_delta > 0.0 || max_leg_delta >= 0.0,
                        "WatchZip should stay valid"
                    );
                }
                FetchTrick::HeixiuAssist => {
                    assert!(
                        max_head_up > 5.0 && max_heixiu_dx > 40.0,
                        "HeixiuAssist should send heixiu to ball then pounce: head_up={max_head_up:.2} heixiu_dx={max_heixiu_dx:.1}"
                    );
                }
                FetchTrick::HeixiuDoubleTeam => {
                    assert!(
                        max_head_up > 6.0 && max_heixiu_dx > 40.0 && max_heixiu1_dx > 40.0,
                        "HeixiuDoubleTeam should send both heixiu to pinch ball then leap: head_up={max_head_up:.2} h0={max_heixiu_dx:.1} h1={max_heixiu1_dx:.1}"
                    );
                }
                FetchTrick::TailWhip { .. } => {
                    let span = tail_max_x - tail_min_x;
                    assert!(
                        span > 30.0,
                        "TailWhip should stretch and sweep tail tip widely: span={span:.1}"
                    );
                }
                FetchTrick::Stalk | FetchTrick::WallReboundDrift { .. } => {}
            }
            assert!(
                c.active_fetch_trick().is_none(),
                "{trick:?} should finish cleanly after its duration"
            );
        }

        // 验证原著招牌“小黑 ↔ 嘿咻瞬间换位”：距球 120px 时小黑通过成对传送门闪现到球边。
        let mut cp = Cat::new(400., 400., 0.55);
        cp.behaviors.hunt = false;
        cp.behaviors.easter = false;
        cp.behaviors.rest = false;
        cp.set_xiaohei(true);
        cp.heixiu_swap_force = true;
        cp.heixiu_weight = [0.0, 0.0];
        let (old_cx, old_cy) = cp.position(0.55);
        let ball_x = old_cx + 120.;
        cp.chase_ball(ball_x, old_cy, 0.0);
        let mut saw_swap = false;
        let mut saw_twin_enter = false;
        let mut saw_twin_exit = false;
        let mut swapped_now = false;
        let mut end_portal = None;
        let mut t = 0.0_f64;
        for _ in 0..66 {
            t += dt;
            cp.chase_ball(ball_x, old_cy, t);
            let pose = cp.advance(dt, t, 1200., 800., 0.55, false);
            saw_swap |= cp.heixiu_swap_active();
            if let Some(p) = pose.portal
                && p.twin.is_some()
            {
                if p.entering {
                    saw_twin_enter = true;
                } else {
                    saw_twin_exit = true;
                }
            }
            if !swapped_now && cp.heixiu_swap.is_some_and(|(_, _, swapped, _)| swapped) {
                swapped_now = true;
                let (new_cx, new_cy) = cp.position(0.55);
                assert!(
                    (new_cx - ball_x).hypot(new_cy - old_cy) < 50.0,
                    "xiaohei should spatially swap beside distant ball: new=({new_cx:.1},{new_cy:.1}) ball=({ball_x:.1},{old_cy:.1})"
                );
            }
            end_portal = pose.portal;
        }
        assert!(
            saw_swap && swapped_now && saw_twin_enter && saw_twin_exit && end_portal.is_none(),
            "swap should emit paired enter/exit portals and clear: swap={saw_swap} swapped={swapped_now} enter={saw_twin_enter} exit={saw_twin_exit} end={end_portal:?}"
        );
        assert!(
            (cp.opacity - 1.0).abs() < 0.01,
            "swap should restore opacity: {}",
            cp.opacity
        );

        // 验证普通单独追球时，嘿咻保持收回尾巴不一直帮踢。
        let mut solo = Cat::new(400., 400., 0.55);
        solo.behaviors.hunt = false;
        solo.behaviors.easter = false;
        solo.behaviors.rest = false;
        solo.set_xiaohei(true);
        solo.heixiu_swap_cooldown = 10.0;
        let mut solo_t = 0.0_f64;
        for _ in 0..30 {
            solo_t += dt;
            solo.chase_ball(700., 400., solo_t);
            let _ = solo.advance(dt, solo_t, 1200., 800., 0.55, false);
        }
        assert!(
            solo.heixiu_weight[0] < 0.05 && solo.heixiu_weight[1] < 0.05,
            "heixiu should stay retracted during plain solo fetch: {:?}",
            solo.heixiu_weight
        );
    }

    #[test]
    fn heixiu_spawns_staggered_with_arc_and_no_stop_flicker() {
        let dt = 1. / 60.;
        // 1. 普通走动保持完整 1.38× 长尾巴，不无故分裂出嘿咻。
        let mut cw = Cat::new(400., 400., 0.55);
        cw.behaviors.hunt = false;
        cw.behaviors.easter = false;
        cw.behaviors.rest = false;
        cw.set_xiaohei(true);
        cw.clip = Walk;
        let mut t = 0.0_f64;
        for frame in 1..=20 {
            t += dt;
            cw.moved(400. + frame as f32 * 8., 400., false, t);
            let pose = cw.advance(dt, t, 1200., 800., 0.55, false);
            assert!(
                pose.heixiu[0].is_none() && pose.heixiu[1].is_none(),
                "casual walking should keep full tail without splitting heixiu"
            );
        }
        assert!(
            (cw.xiaohei_tail_scale() - 1.38).abs() < 0.01,
            "tail scale should stay 1.38 with 0 heixiu"
        );

        // 2. 静止坐稳超过 1.4s 后先分裂 1 只偏大圆润嘿咻（尾巴缩到 ~1.06×），再错峰分出第 2 只（尾巴缩到 ~0.76×、个体缩小）。
        let mut cs = Cat::new(400., 400., 0.55);
        cs.behaviors.hunt = false;
        cs.behaviors.easter = false;
        cs.behaviors.rest = true;
        cs.set_xiaohei(true);
        cs.clip = Sit;
        cs.idle = 1.45;
        let mut s_first = None;
        let mut s_second = None;
        let mut solo_size = 0.0_f32;
        let mut solo_tail = 1.38_f32;
        let mut pair_size = 1.20_f32;
        let mut s_mid_dy = f32::MAX;
        let mut s_end_dy = None;
        for f in 1..=70 {
            t += dt;
            let p = cs.advance(dt, t, 1200., 800., 0.55, false);
            if s_first.is_none() && p.heixiu[0].is_some() {
                s_first = Some(f);
                assert_eq!(cs.fps(240, false), 240, "heixiu pop should run at full 240Hz");
            }
            if s_second.is_none() && p.heixiu[1].is_some() {
                s_second = Some(f);
            }
            if let Some((_, dy, _, prog, sz, _)) = p.heixiu[0] {
                if (0.25..=0.55).contains(&prog) {
                    s_mid_dy = s_mid_dy.min(dy);
                }
                if prog >= 0.999 && s_end_dy.is_none() {
                    s_end_dy = Some(dy);
                }
                if p.heixiu[1].is_none() && prog >= 0.9 {
                    solo_size = solo_size.max(sz);
                    solo_tail = solo_tail.min(cs.xiaohei_tail_scale());
                }
                if let Some((_, _, _, p1, sz1, _)) = p.heixiu[1]
                    && p1 >= 0.999
                {
                    pair_size = pair_size.min(sz.min(sz1));
                }
            }
        }
        assert!(
            s_first.is_some() && s_second.is_some() && s_second.unwrap() > s_first.unwrap() + 4,
            "second heixiu should stagger cleanly behind first: s_first={s_first:?} s_second={s_second:?}"
        );
        assert!(
            pair_size < 0.98 && (0.72..0.82).contains(&cs.xiaohei_tail_scale()),
            "volume conservation should shrink tail & blobs when 2 split: pair_size={pair_size:.2} tail={:.2}",
            cs.xiaohei_tail_scale()
        );
        if solo_size > 0. {
            assert!(solo_size > 1.12 && (1.00..1.14).contains(&solo_tail));
        }
        if let Some(end_dy) = s_end_dy {
            assert!(
                s_mid_dy < end_dy - 6.0,
                "heixiu spawn should jump in a visible arc: mid_dy={s_mid_dy:.1} end_dy={end_dy:.1}"
            );
        }

        // 3. 入睡后两只嘿咻干脆收回并恢复 1.38× 长尾巴。
        cs.clip = Sleep;
        for _ in 0..30 {
            t += dt;
            let _ = cs.advance(dt, t, 1200., 800., 0.55, false);
        }
        t += dt;
        let sleep_pose = cs.advance(dt, t, 1200., 800., 0.55, false);
        assert!(
            sleep_pose.heixiu[0].is_none()
                && sleep_pose.heixiu[1].is_none()
                && (cs.xiaohei_tail_scale() - 1.38).abs() < 0.01,
            "sleeping should retract both heixiu and regrow full tail"
        );
    }

    #[test]
    fn xiaohei_canon_tail_expressions_and_idle_modes_work() {
        let dt = 1. / 60.;
        let mut c = Cat::new(400., 400., 0.55);
        c.behaviors.hunt = false;
        c.behaviors.easter = false;
        c.behaviors.rest = false;
        c.set_xiaohei(true);
        c.clip = Sit;
        let mut t = 0.0_f64;
        for _ in 0..20 {
            t += dt;
            c.clip = Sit;
            let _ = c.advance(dt, t, 1200., 800., 0.55, false);
        }
        let rest_tip = c.advance(dt, t + dt, 1200., 800., 0.55, false).joints[42];

        // 1. 问号尾：curious 期间尾尖平滑抬高。
        c.curious = 1.0;
        let mut q_min_y = f32::MAX;
        let mut prev_tip = rest_tip;
        let mut max_step = 0.0_f32;
        for _ in 0..30 {
            t += dt;
            c.clip = Sit;
            c.curious = 1.0;
            let tip = c.advance(dt, t, 1200., 800., 0.55, false).joints[42];
            q_min_y = q_min_y.min(tip.1);
            max_step = max_step.max((tip.0 - prev_tip.0).hypot(tip.1 - prev_tip.1));
            prev_tip = tip;
        }
        assert!(
            q_min_y < rest_tip.1 - 10.0,
            "question-mark tail should lift tip smoothly: q_min_y={q_min_y:.1} rest_y={:.1}",
            rest_tip.1
        );
        assert!(
            max_step < 18.0,
            "question-mark tail should blend without snapping: max_step={max_step:.1}"
        );
        c.curious = 0.;

        // 2. 感叹号天线尾：notify_alert 期间平滑竖立。
        c.notify_alert = 1.0;
        let mut alert_min_y = f32::MAX;
        for _ in 0..25 {
            t += dt;
            c.clip = Sit;
            c.notify_alert = 1.0;
            alert_min_y = alert_min_y.min(c.advance(dt, t, 1200., 800., 0.55, false).joints[42].1);
        }
        assert!(
            alert_min_y < rest_tip.1 - 15.0,
            "exclamation tail should rise vertically: alert_y={alert_min_y:.1} rest_y={:.1}",
            rest_tip.1
        );
        c.notify_alert = 0.;

        // 3. 迎宾节拍摇尾：reunion 期间尾尖柔和左右摆动（采样完整 1.4s 周期）。
        c.reunion = 1.0;
        let (mut min_x, mut max_x) = (f32::MAX, f32::MIN);
        for _ in 0..84 {
            t += dt;
            c.clip = Sit;
            c.reunion = 1.0;
            let tx = c.advance(dt, t, 1200., 800., 0.55, false).joints[42].0;
            min_x = min_x.min(tx);
            max_x = max_x.max(tx);
        }
        assert!(
            max_x - min_x > 10.0,
            "greeting wave tail should swing tip smoothly: span={:.1}",
            max_x - min_x
        );
        c.reunion = 0.;

        // 4. 待机三态循环（侧盘 / 空中 S 弯 / 柔和轻敲地面）应平滑呈现不同尾尖高度。
        let mut mode_seen = [false; 3];
        let mut mode_y = [0.0_f32; 3];
        for _ in 0..1200 {
            t += dt;
            c.clip = Sit;
            c.idle = 1.0;
            c.loaf_weight = 0.;
            let tip = c.advance(dt, t, 1200., 800., 0.55, false).joints[42];
            let m = c.xiaohei_tail_mode as usize;
            if !mode_seen[m] && c.xiaohei_tail_mix[m] > 0.85 {
                mode_seen[m] = true;
                mode_y[m] = tip.1;
            }
        }
        assert!(
            mode_seen == [true; 3] && mode_y[1] < mode_y[0] - 6.0,
            "xiaohei idle tail should cycle all 3 distinct modes: seen={mode_seen:?} mode_y={mode_y:?}"
        );

        // 5. 普通点击（heixiu_cheer）不应把尾巴猛然拉起。
        let before_click = c.xiaohei_tail_weight;
        c.heixiu_cheer = 0.42;
        c.idle = 0.1;
        t += dt;
        c.clip = Sit;
        let _ = c.advance(dt, t, 1200., 800., 0.55, false);
        assert!(
            c.xiaohei_tail_weight <= before_click + 0.01,
            "ordinary click cheer must not yank tail upward"
        );
    }

    #[test]
    fn xiaohei_music_vibe_bounces_heixiu_and_retracts_on_sleep() {
        let mut c = Cat::new(600., 400., 0.55);
        c.set_xiaohei(true);
        c.behaviors.rest = false;
        c.behaviors.easter = false;
        c.set_audio_playing(true);
        let dt = 1. / 60.;
        let mut t = 0.;
        let mut min_dy = 0.0_f32;
        let mut max_dy = -100.0_f32;
        let mut saw_pair = false;
        for _ in 0..160 {
            t += dt;
            c.clip = Sit;
            c.idle = 0.6;
            let pose = c.advance(dt, t, 1200., 800., 0.55, false);
            if let Some((_, dy, _, w, _, _)) = pose.heixiu[0]
                && w >= 0.99
            {
                min_dy = min_dy.min(dy);
                max_dy = max_dy.max(dy);
            }
            saw_pair |= pose.heixiu[1].is_some();
        }
        assert!(
            saw_pair && max_dy - min_dy > 6.0,
            "music vibe should dance both heixiu on beat: pair={saw_pair} dy_span={:.1}",
            max_dy - min_dy
        );

        c.clip = Sleep;
        for _ in 0..30 {
            t += dt;
            c.clip = Sleep;
            let _ = c.advance(dt, t, 1200., 800., 0.55, false);
        }
        let sleep_pose = c.advance(dt, t + dt, 1200., 800., 0.55, false);
        assert!(
            sleep_pose.heixiu[0].is_none() && sleep_pose.heixiu[1].is_none(),
            "music vibe heixiu must still retract during Sleep"
        );
    }

    #[test]
    fn edge_perch_cheek_rub_and_bottom_peek_animate_smoothly() {
        let mut side = EdgePerch {
            kind: EdgeKind::Right,
            weight: 1.0,
            ..Default::default()
        };
        let mut min_hx = 100.0_f32;
        let mut max_hx = -100.0_f32;
        for _ in 0..300 {
            side.update(1. / 60., EdgeKind::Right);
            let mut f = Frame::default();
            side.apply(&mut f);
            min_hx = min_hx.min(f.head.0);
            max_hx = max_hx.max(f.head.0);
        }
        assert!(
            max_hx - min_hx > 3.5,
            "side edge perch should periodically rub cheek against border: span={:.2}",
            max_hx - min_hx
        );

        let mut bottom = EdgePerch {
            kind: EdgeKind::Bottom,
            weight: 1.0,
            ..Default::default()
        };
        let mut min_pitch = 10.0_f32;
        let mut max_pitch = -10.0_f32;
        for _ in 0..300 {
            bottom.update(1. / 60., EdgeKind::Bottom);
            let mut f = Frame::default();
            f.face[0] = 1.0;
            bottom.apply(&mut f);
            min_pitch = min_pitch.min(f.angles.1);
            max_pitch = max_pitch.max(f.angles.1);
        }
        assert!(
            max_pitch - min_pitch > 0.2,
            "bottom edge perch should lift chin periodically: span={:.2}",
            max_pitch - min_pitch
        );
    }

    #[test]
    fn pre_sleep_rituals_and_delay_randomize_per_move_session() {
        let mut c = Cat::new(400., 400., 0.55);
        let (mut n_on, mut n_off) = (0usize, 0usize);
        let (mut y_on, mut y_off) = (0usize, 0usize);
        let (mut p_on, mut p_off) = (0usize, 0usize);
        let mut min_j = f64::INFINITY;
        let mut max_j = f64::NEG_INFINITY;
        for i in 0..80 {
            let x = if i % 2 == 0 { 400. } else { 620. };
            c.moved(x, 400., false, i as f64 * 0.5);
            if c.nestle_armed { n_on += 1; } else { n_off += 1; }
            if c.yawn_armed { y_on += 1; } else { y_off += 1; }
            if c.heixiu_poke_armed { p_on += 1; } else { p_off += 1; }
            min_j = min_j.min(c.sleep_jitter);
            max_j = max_j.max(c.sleep_jitter);
        }
        assert!(n_on > 0 && n_off > 0, "nestle_armed should vary: {n_on}/{n_off}");
        assert!(y_on > 0 && y_off > 0, "yawn_armed should vary: {y_on}/{y_off}");
        assert!(p_on > 0 && p_off > 0, "heixiu_poke_armed should vary: {p_on}/{p_off}");
        assert!(
            min_j >= -0.5 && max_j <= 1.5 && max_j - min_j > 0.5,
            "sleep_jitter should span organically within [-0.5, 1.5]: [{min_j:.2}, {max_j:.2}]"
        );
    }

    #[test]
    fn spatial_blink_push_help_desk_typing_and_device_alert_work() {
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 青耳小黑超远甩鼠触发空间系闪现并恢复不透明度。
        let mut cb = Cat::new(100., 400., 0.55);
        cb.set_xiaohei(true);
        cb.spatial_blink_force = true;
        cb.clip = Idle;
        cb.moved(1200., 400., false, 0.1);
        assert!(cb.spatial_blink.is_some());
        let mut min_op = 1.0_f32;
        let mut saw_enter_portal = false;
        let mut saw_exit_portal = false;
        let mut last_portal = None;
        for _ in 0..72 {
            t += dt;
            let pose = cb.advance(dt, t, 1400., 900., 0.55, false);
            min_op = min_op.min(cb.opacity);
            if let Some(p) = pose.portal {
                if p.entering {
                    saw_enter_portal = true;
                } else {
                    saw_exit_portal = true;
                }
            }
            last_portal = pose.portal;
        }
        assert!(
            saw_enter_portal && saw_exit_portal && last_portal.is_none(),
            "spatial blink should emit enter/exit portals and clear: enter={saw_enter_portal} exit={saw_exit_portal} last={last_portal:?}"
        );
        assert!(
            min_op < 0.25 && (cb.opacity - 1.0).abs() < 0.01 && cb.spatial_blink.is_none(),
            "spatial blink should fade out and restore opacity: min_op={min_op:.2} end_op={:.2}",
            cb.opacity
        );
        assert!(
            (cb.chase.x - 1200.).abs() < 120.,
            "spatial blink should teleport near target: x={:.1}",
            cb.chase.x
        );

        // 2. Move + 左键拖动触发帮忙推窗口，松手触发甩尾庆祝。
        let mut cp = Cat::new(300., 400., 0.55);
        cp.behaviors.rest = false;
        cp.behaviors.hunt = false;
        cp.set_cursor_shape(CursorShape::Move);
        cp.set_left_down(true);
        for i in 1..=25 {
            t += dt;
            cp.moved(300. + i as f32 * 14., 400., true, t);
            cp.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert!(
            cp.push_help_weight > 0.3,
            "dragging in Move cursor should engage push-help: {}",
            cp.push_help_weight
        );
        cp.set_left_down(false);
        cp.advance(dt, t + dt, 1400., 900., 0.55, false);
        assert!(cp.push_release_flick > 0., "releasing drag should flick tail");

        // 3. 连续打字超过 6s 进入趴桌监工态，停手虚拍两下。
        let mut ct = Cat::new(400., 400., 0.55);
        ct.behaviors.rest = false;
        ct.typing_pat_force = true;
        ct.clip = Sit;
        ct.typing_streak = 6.5;
        for _ in 0..25 {
            t += dt;
            ct.key_tap();
            ct.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert!(ct.typing_desk_weight > 0.4, "sustained typing should crouch onto desk");
        let mut saw_pat = false;
        for _ in 0..140 {
            t += dt;
            ct.advance(dt, t, 1400., 900., 0.55, false);
            saw_pat |= ct.typing_pat > 0.;
        }
        assert!(saw_pat, "stopping sustained typing should trigger approving air-pats");

        // 4. 切换音频设备触发警觉探新声并冒问号。
        let mut ca = Cat::new(400., 400., 0.55);
        ca.behaviors.rest = false;
        ca.clip = Sit;
        ca.audio_device_changed();
        let pose = ca.advance(dt, t + dt, 1400., 900., 0.55, false);
        assert!(ca.device_alert > 0. && pose.question.is_some());
    }

    #[test]
    fn power_courier_sulk_and_fullscreen_retreat_work() {
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 插电触发充能闪电与振奋姿态；低电量未充电时坐姿耳垂微困。
        let mut cp = Cat::new(400., 400., 0.55);
        cp.behaviors.rest = false;
        cp.behaviors.hunt = false;
        cp.clip = Sit;
        cp.power_changed(Some(true), false);
        let p_on = cp.advance(dt, t, 1400., 900., 0.55, false);
        assert!(cp.power_perk > 0. && p_on.power_spark.is_some());
        cp.power_perk = 0.;
        cp.power_changed(None, true);
        assert!(cp.low_battery);
        let p_low = cp.advance(dt, t + dt, 1400., 900., 0.55, false);
        let mut cp_ok = Cat::new(400., 400., 0.55);
        cp_ok.behaviors.rest = false;
        cp_ok.behaviors.hunt = false;
        cp_ok.clip = Sit;
        let p_ok = cp_ok.advance(dt, t + dt, 1400., 900., 0.55, false);
        assert!(p_low.shape[4] < p_ok.shape[4], "low battery should droop ears slightly in Sit");

        // 2. 跑动搬运期间减缓纸条过期，点击默认光标触发俯身递送。
        let mut cc = Cat::new(400., 400., 0.55);
        cc.behaviors.rest = false;
        cc.behaviors.hunt = false;
        cc.clip = Run;
        cc.clipboard_changed();
        let before = cc.carry_note;
        for i in 1..=60 {
            t += dt;
            cc.moved(400. + i as f32 * 14., 400., false, t);
            cc.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert!(
            before - cc.carry_note < 0.65,
            "walking/running should preserve carry_note longer: drop={:.2}",
            before - cc.carry_note
        );
        cc.clip = Idle;
        cc.set_cursor_shape(CursorShape::Default);
        cc.press(Left);
        let tossed = cc.advance(dt, t + dt, 1400., 900., 0.55, false).carry_note;
        assert!(
            matches!(tossed, Some((_, _, true))),
            "default click should deliver carry_note: {tossed:?}"
        );

        // 3. 深睡被猛醒触发背影生闷气，轻晃两下哄好后舔嘴原谅。
        let mut cs = Cat::new(400., 400., 0.55);
        cs.behaviors.rest = false;
        cs.behaviors.hunt = false;
        cs.behaviors.easter = false;
        cs.sulk_force = true;
        cs.clip = Sleep;
        cs.sleep_elapsed = 6.0;
        cs.moved(440., 400., false, t);
        assert!(cs.pending_sulk);
        for _ in 0..100 {
            t += dt;
            cs.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert!(
            cs.sulk_back > 0. && cs.yaw.abs() > 2.2,
            "startled wake should turn cat back-to-camera to sulk: sulk={:.2} yaw={:.2}",
            cs.sulk_back,
            cs.yaw
        );
        let (cx, cy) = (cs.chase.x, cs.chase.y);
        cs.anchor = (cx, cy);
        t += dt;
        cs.moved(cx + 12., cy, false, t);
        t += dt;
        cs.moved(cx + 24., cy, false, t);
        assert!(
            cs.sulk_back == 0. && cs.afterglow_lick > 0.,
            "gentle coaxing should forgive sulk early: sulk={:.2} lick={:.2}",
            cs.sulk_back,
            cs.afterglow_lick
        );

        // 4. 全屏窗口静止 2.5s 后懂事退守最近底角，动鼠标立即取消退角。
        let mut cf = Cat::new(300., 400., 0.55);
        cf.behaviors.rest = false;
        cf.behaviors.hunt = false;
        cf.behaviors.easter = false;
        cf.clip = Idle;
        cf.set_fullscreen(true);
        for _ in 0..320 {
            t += dt;
            cf.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert!(
            cf.fullscreen_retreat.is_some() && cf.chase.y > 820.,
            "fullscreen idle should retreat to bottom corner: retreat={:?} pos=({:.1},{:.1})",
            cf.fullscreen_retreat,
            cf.chase.x,
            cf.chase.y
        );
        cf.moved(700., 400., false, t + dt);
        assert!(cf.fullscreen_retreat.is_none());

        // 5. 240Hz 降帧优化：小黑嘿咻稳定出场后静止坐姿降回 30 FPS，背影生闷气封顶 60 FPS。
        let mut ci = Cat::new(400., 400., 0.55);
        ci.behaviors.rest = false;
        ci.behaviors.hunt = false;
        ci.behaviors.easter = false;
        ci.set_xiaohei(true);
        ci.clip = Sit;
        ci.idle = 2.0;
        ci.heixiu_weight = [1.0, 1.0];
        ci.heixiu_idle_mode = 0;
        assert_eq!(ci.fps(240, false), 30, "settled xiaohei idle should drop to 30 FPS");
        ci.sulk_back = 1.5;
        assert_eq!(ci.fps(240, false), 60, "sulk_back should cap at 60 FPS");

        // 6. 全屏且尚未退角时延后原地入睡，确保先走到屏角。
        let mut cfr = Cat::new(300., 400., 0.55);
        cfr.behaviors.hunt = false;
        cfr.behaviors.easter = false;
        cfr.clip = Sit;
        cfr.sleep_jitter = -0.5;
        cfr.set_fullscreen(true);
        for _ in 0..145 {
            t += dt;
            cfr.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert_ne!(
            cfr.clip, LieDown,
            "fullscreen cat should not lie down mid-screen before retreating to corner"
        );
        for _ in 0..180 {
            t += dt;
            cfr.advance(dt, t, 1400., 900., 0.55, false);
        }
        assert!(
            cfr.fullscreen_retreat.is_some() && cfr.chase.y > 820.,
            "fullscreen cat should retreat to bottom corner after 2.5s idle: {:?}",
            cfr.fullscreen_retreat
        );
    }

    #[test]
    fn paw_poke_wall_kick_and_drop_leap_work() {
        let dt = 1. / 60.;
        let mut t = 0.;

        // 1. 普通毛色发呆偷戳黑点：触发 Q 弹反馈并衔接假装舔爪。
        let mut cp = Cat::new(400., 400., 0.55);
        cp.behaviors.rest = false;
        cp.behaviors.hunt = false;
        cp.behaviors.easter = false;
        cp.clip = Sit;
        cp.idle = 1.9;
        cp.target = (430., 400.);
        cp.paw_poke_force = true;
        let mut saw_boop = false;
        let mut saw_lick = false;
        for _ in 0..120 {
            t += dt;
            let pose = cp.advance(dt, t, 1400., 900., 0.55, false);
            saw_boop |= cp.take_droplet_boop();
            saw_lick |= pose.face[10] > 0.3;
        }
        assert!(
            saw_boop && saw_lick && cp.paw_poke.is_none(),
            "paw poke should boop droplet, lick paw, and finish cleanly: boop={saw_boop} lick={saw_lick}"
        );

        // 2. 左右屏边蹬墙折返跑酷：冲向左边缘后反向甩回触发起跳、扬尘与小黑翅膀。
        let mut cw = Cat::new(340., 450., 0.55);
        cw.behaviors.rest = false;
        cw.behaviors.hunt = false;
        cw.behaviors.easter = false;
        cw.set_xiaohei(true);
        for i in 1..=28 {
            t += dt;
            cw.moved((340. - i as f32 * 11.).max(20.), 450., false, t);
            cw.advance(dt, t, 1400., 900., 0.55, false);
        }
        cw.moved(700., 450., false, t + dt);
        let mut saw_kick = false;
        let mut saw_dust = false;
        let mut saw_wings = false;
        for _ in 0..40 {
            t += dt;
            let pose = cw.advance(dt, t, 1400., 900., 0.55, false);
            saw_kick |= cw.wall_kick > 0.;
            saw_dust |= pose.run_dust.is_some();
            saw_wings |= pose.xiaohei_wings.is_some();
        }
        assert!(
            saw_kick && saw_dust && saw_wings,
            "wall kick should trigger leap, dust, and xiaohei wings: kick={saw_kick} dust={saw_dust} wings={saw_wings} x={:.1} td={:?}",
            cw.chase.x,
            cw.travel_dir
        );

        // 3. 高处向下急追纵跃扑落：空中明显离地，收尾回落。
        let mut cd = Cat::new(600., 220., 0.55);
        cd.behaviors.rest = false;
        cd.behaviors.hunt = false;
        cd.behaviors.easter = false;
        cd.drop_leap_force = true;
        cd.clip = Run;
        cd.moved(650., 760., false, t);
        let mut saw_leap = false;
        let mut max_root = 0.0_f32;
        for _ in 0..45 {
            t += dt;
            let pose = cd.advance(dt, t, 1400., 900., 0.55, false);
            saw_leap |= cd.drop_leap > 0.;
            max_root = max_root.max(pose.shape[2]);
        }
        assert!(
            saw_leap && max_root > 22.0 && cd.drop_leap == 0.,
            "drop leap should elevate cat mid-air and finish cleanly: leap={saw_leap} max_root={max_root:.1}"
        );
    }
}
