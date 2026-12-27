//! CatCursor 桌面主循环：输入按序处理，动画按屏幕刷新率调度。
mod chase;
mod cursor;
mod details;
mod display;
mod easter;
mod gait;
mod gesture;
mod hunt;
mod input;
mod interact;
mod layers;
mod motion;
mod paint;
mod rest;
mod rig;
mod tray;
mod yarn;

use anyhow::{Context, Result};
use cursor::{Cursor, CursorShape};
use display::{Display, Layer, Screen};
use motion::Cat;
use rig::Clip;
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::io::{self, Errno};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tray::Settings;
use yarn::Yarn;

#[derive(Debug, Clone, Copy)]
enum Event {
    Move(f64, f64),
    Left(bool),
    Right,
    Middle,
    Wheel(i32, i32),
    Volume,
    /// 默认音频输出是否正在播放未静音声音。
    Audio(bool),
    /// 默认音频输出设备或端口切换（插拔耳机/切外放）。
    AudioDevice,
    /// 默认音频输出是否处于静音状态。
    Mute(bool),
    /// 键盘按键按下节奏脉冲（不包含任何键码或文本）。
    KeyTap,
    /// 剪贴板发生变更通知（不读取剪贴板内容）。
    Clipboard,
    /// 桌面通知到达事件（不读取通知标题或正文）。
    Notify,
    /// 从托盘菜单快捷扔出毛线球。
    TossYarn,
    /// 主电源插拔与低电量变化（仅读 sysfs 主机电源，忽略外设电池）。
    Power {
        plugged: Option<bool>,
        low_battery: bool,
    },
    /// 当前活动窗口是否处于全屏状态（仅布尔值）。
    Fullscreen(bool),
    Shape(CursorShape),
    /// 锁屏状态。尚未确认时为 None，此时不接管系统箭头。
    ScreenLock(Option<bool>),
    Configure(Settings),
    Quit,
}

/// 只有从空队列变为非空时才唤醒主线程。保留折返点及采样时间，绘制仍只消费一批输入的最终状态。
struct Events {
    wake: OwnedFd,
    queue: Mutex<Vec<(Event, Instant)>>,
}
#[derive(Clone)]
struct Sender(Arc<Events>);
impl Sender {
    fn new() -> Result<Self> {
        Ok(Self(Arc::new(Events {
            wake: eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)?,
            queue: Mutex::new(Vec::new()),
        })))
    }

    fn send(&self, event: Event) -> bool {
        let mut queue = self.0.queue.lock().unwrap();
        let sampled = Instant::now();
        // 仅在主线程严重积压时覆盖连续的末个坐标，不能跨按键边界合并。
        if queue.len() >= 512
            && matches!(event, Event::Move(..))
            && let Some(last @ (Event::Move(..), _)) = queue.last_mut()
        {
            *last = (event, sampled);
            return true;
        }
        queue.push((event, sampled));
        queue.len() > 1 || io::write(&self.0.wake, &1_u64.to_ne_bytes()).is_ok()
    }

    fn take(&self, out: &mut Vec<(Event, Instant)>) {
        let mut queue = self.0.queue.lock().unwrap();
        if !queue.is_empty() {
            let _ = io::read(&self.0.wake, &mut [0u8; 8]);
            std::mem::swap(&mut *queue, out);
        }
    }
}

/// 使用独立随机种子生成无符号随机数（避免引入额外随机数依赖）。
fn rand_u64(salt: u64) -> u64 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(salt)
}

/// 根据招式槽位与方向符号返回 `(触发距离, 动作, 出拍延迟毫秒)`。
fn fetch_trick_spec(
    is_xiaohei: bool,
    slot: u8,
    sign: f32,
) -> (f32, Option<motion::FetchTrick>, u64) {
    if is_xiaohei {
        match slot % 11 {
            0 => (60.0, Some(motion::FetchTrick::Pounce), 185),
            1 => (66.0, Some(motion::FetchTrick::TailWhip { side: sign }), 215),
            2 => (64.0, Some(motion::FetchTrick::HeixiuAssist), 350),
            3 => (56.0, Some(motion::FetchTrick::HeadBoop), 165),
            4 => (60.0, Some(motion::FetchTrick::CrabFeint { side: sign }), 395),
            5 => (60.0, Some(motion::FetchTrick::SpinKick { dir: sign }), 220),
            6 => (58.0, Some(motion::FetchTrick::JuggleTap), 400),
            7 => (66.0, Some(motion::FetchTrick::HeixiuDoubleTeam), 390),
            8 => (58.0, Some(motion::FetchTrick::BackHeel { side: sign }), 230),
            9 => (60.0, Some(motion::FetchTrick::BackflipKick), 235),
            _ => (58.0, Some(motion::FetchTrick::BunnyKick { side: sign }), 360),
        }
    } else {
        match slot % 9 {
            0 => (60.0, Some(motion::FetchTrick::Pounce), 185),
            1 => (56.0, Some(motion::FetchTrick::HeadBoop), 165),
            2 => (60.0, Some(motion::FetchTrick::CrabFeint { side: sign }), 395),
            3 => (60.0, Some(motion::FetchTrick::SpinKick { dir: sign }), 220),
            4 => (58.0, Some(motion::FetchTrick::JuggleTap), 400),
            5 => (58.0, Some(motion::FetchTrick::BackHeel { side: sign }), 230),
            6 => (54.0, None, 130),
            7 => (60.0, Some(motion::FetchTrick::BackflipKick), 235),
            _ => (58.0, Some(motion::FetchTrick::BunnyKick { side: sign }), 360),
        }
    }
}

/// 松手后主动追球的状态，无时间/次数上限，直到把球踢回鼠标身边才结束。
struct Fetch {
    /// 最近一次发起（或迎球回踢）的单调时刻，用于松手后 220ms 宽限期判定。
    started: Instant,
    /// 最近一次小猫拍球生效的时刻，留出极短缓冲后再判定送达鼠标。
    last_bat: Option<Instant>,
    /// 待生效的拍球动作：触发时刻、地面速度冲量、拍球后球寿命（秒）。
    pending_bat: Option<(Instant, [f64; 2], f64)>,
    /// 垫球或嘿咻轻推期间待触发的中间微震颤。
    pending_taps: [Option<(Instant, f32, [f64; 2])>; 2],
    /// 洗牌袋：确保每轮不重样地随机抽完所有招式，跨轮边界不连出同一招。
    trick_bag: Vec<u8>,
    bag_xiaohei: bool,
    last_trick_slot: Option<u8>,
    #[cfg(test)]
    forced_sign: Option<f32>,
    /// 本次追球已经完成的拍球次数（不设上限）。
    bats: u32,
    /// 下一次允许起爪拍球的最早时刻。
    cooldown_until: Instant,
    /// 结束追球并交回真实指针追踪的时刻。
    finish_at: Option<Instant>,
    /// 上一次鼠标主动迎球回传的时刻（用于人猫连拍接力防抖）。
    last_nudge: Option<Instant>,
    /// 下一次允许嘿咻把死角慢球顶回场中的最早时刻。
    rescue_until: Instant,
    #[cfg(test)]
    rescue_force: bool,
}

impl Fetch {
    /// 按需重洗招式袋（皮肤切换或袋空时执行），并避免新袋首招与上一招撞车。
    fn ensure_bag(&mut self, is_xiaohei: bool) {
        if !self.trick_bag.is_empty() && self.bag_xiaohei == is_xiaohei {
            return;
        }
        let period: u8 = if is_xiaohei { 11 } else { 9 };
        let mut bag: Vec<u8> = (0..period).collect();
        for i in (1..bag.len()).rev() {
            let j = (rand_u64(i as u64 + 101) as usize) % (i + 1);
            bag.swap(i, j);
        }
        if let Some(last) = self.last_trick_slot
            && bag.len() > 1
            && bag.last().copied() == Some(last)
        {
            let swap_idx = (rand_u64(211) as usize) % (bag.len() - 1);
            let tail = bag.len() - 1;
            bag.swap(tail, swap_idx);
        }
        self.bag_xiaohei = is_xiaohei;
        self.trick_bag = bag;
    }

    /// 偷看下一招槽位，保证判定距离与实际出招一致。
    fn peek_slot(&mut self, is_xiaohei: bool) -> u8 {
        self.ensure_bag(is_xiaohei);
        *self.trick_bag.last().unwrap()
    }

    /// 弹出本招槽位并生成随机方向符号（±1）。
    fn pop_slot(&mut self, is_xiaohei: bool) -> (u8, f32) {
        self.ensure_bag(is_xiaohei);
        let slot = self.trick_bag.pop().unwrap();
        self.last_trick_slot = Some(slot);
        #[cfg(test)]
        let sign = self.forced_sign.unwrap_or_else(|| {
            if rand_u64(slot as u64 + 307).is_multiple_of(2) {
                1.0
            } else {
                -1.0
            }
        });
        #[cfg(not(test))]
        let sign = if rand_u64(slot as u64 + 307).is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        (slot, sign)
    }
}

struct Scene {
    screen: Screen,
    cat: Cat,
    renderer: paint::Renderer,
    cursor: Cursor,
    cursor_dirty: bool,
    pointer: (f64, f64),
    laser_pos: Option<(i32, i32)>,
    origin: Option<(f64, f64)>,
    held: bool,
    selecting: bool,
    drag_yarn_allowed: bool,
    drag_anchor: (f64, f64),
    drag_extreme: (f64, f64),
    drag_flips: u8,
    drag_dir: f64,
    drag_stroke_start: Instant,
    drag_first_flip: Option<Instant>,
    yarn_last_carry: Instant,
    yarn: Option<Yarn>,
    /// 追逐松手后毛线球的状态，独立于拖拽。
    fetch: Option<Fetch>,
    /// 上一次中键点击时刻，用于双击中键快捷抛球。
    last_middle: Option<Instant>,
    /// 手势采样与追赶积分共用的单调时钟起点。
    start: Instant,
    last: Instant,
    next: Instant,
}

impl Scene {
    /// 首次显示、恢复或屏幕重排时重新创建场景。
    /// @param s 当前屏幕几何与缩放信息
    /// @param p 当前屏幕内逻辑坐标
    /// @param scale 猫的缩放比例
    /// @param behaviors 初始启用的五项行为开关
    /// @param now 创建场景的单调时刻
    /// @return 初始化后的场景状态
    fn new(
        s: Screen,
        p: (f64, f64),
        scale: f64,
        behaviors: motion::Behaviors,
        now: Instant,
    ) -> Self {
        let mut cat = Cat::new(p.0 as f32, p.1 as f32, scale as f32);
        cat.behaviors = behaviors;
        Self {
            screen: s,
            cat,
            renderer: paint::Renderer::new(s.scale),
            cursor: Cursor::new(s.scale),
            cursor_dirty: true,
            pointer: p,
            laser_pos: None,
            origin: None,
            held: false,
            selecting: false,
            drag_yarn_allowed: false,
            drag_anchor: p,
            drag_extreme: p,
            drag_flips: 0,
            drag_dir: 0.,
            drag_stroke_start: now,
            drag_first_flip: None,
            yarn_last_carry: now,
            yarn: None,
            fetch: None,
            last_middle: None,
            start: now,
            last: now,
            next: now,
        }
    }

    /// 把同一只猫和指针换算到相邻屏，下一次坐标事件立即接手黑点。
    /// @param screen 指针到达的逻辑屏幕
    /// @param now 本次移动的采样时刻
    fn cross_to(&mut self, screen: Screen, now: Instant) {
        // 1. 原屏的球仍按原有切屏语义结束，拖拽期间不走这个分支。
        if self.fetch.is_some() {
            self.cancel_fetch(now, false);
        }
        self.yarn = None;
        let dx = self.screen.x - screen.x;
        let dy = self.screen.y - screen.y;
        self.cat.rebase(dx as f32, dy as f32);
        self.pointer.0 += f64::from(dx);
        self.pointer.1 += f64::from(dy);

        // 2. 保留动作时钟与步态。黑点的短拖尾使用本屏坐标，跨屏需重新采样。
        if self.screen.scale != screen.scale {
            self.renderer = paint::Renderer::new(screen.scale);
        }
        let shape = self.cursor.effective_shape();
        let xiaohei = self.cursor.is_xiaohei();
        self.cursor = Cursor::new(screen.scale);
        self.cursor.set_shape(shape);
        self.cursor.set_xiaohei(xiaohei);
        self.cursor_dirty = true;
        self.laser_pos = None;
        self.screen = screen;
        self.next = now;
    }

    /// 结束当前追球并把控制权还给真实指针。
    /// @param now 当前单调时刻
    /// @param fade_ball 为真时将毛线球寿命缩短至最多 0.5 秒平滑淡出
    fn cancel_fetch(&mut self, now: Instant, fade_ball: bool) {
        self.fetch = None;
        self.cat
            .end_fetch(now.saturating_duration_since(self.start).as_secs_f64());
        if fade_ball && let Some(ball) = &mut self.yarn {
            ball.fade(now);
        }
    }

    /// 推进追球、玩耍动作及送达收尾：不设次数/时间上限，直到球回到鼠标身边才结束。
    /// @param scale 当前猫咪缩放比例
    /// @param now 当前单调时刻
    fn step_fetch(&mut self, scale: f64, now: Instant) {
        if self.fetch.is_none() {
            return;
        }
        // 1. 仅在转晕或毛线球意外消失时中断；送达缓冲到期后庆祝收尾并让球平滑淡出。
        if self.cat.clip == Clip::Spin || self.yarn.is_none() {
            self.cancel_fetch(now, true);
            return;
        }
        if self
            .fetch
            .as_ref()
            .unwrap()
            .finish_at
            .is_some_and(|t| now >= t)
        {
            let multi = self.fetch.as_ref().unwrap().bats >= 2;
            self.cancel_fetch(now, true);
            self.cat.celebrate_fetch_delivery(multi);
            return;
        }
        // 未送达鼠标前持续续命毛线球，保持不透明滚动。
        if self.fetch.as_ref().unwrap().finish_at.is_none()
            && let Some(ball) = &mut self.yarn
        {
            ball.extend(now, 3.0);
        }

        // 2. 先兑现到点的垫球微颤与正式拍击（每 3 拍轻喵），并响应高速撞墙反弹急刹甩尾。
        let mut bx_by = self.yarn.as_ref().unwrap().center();
        let mut do_meow = false;
        let wall_bounced = self.yarn.as_mut().unwrap().take_wall_bounce();
        {
            let ball = self.yarn.as_mut().unwrap();
            let fetch = self.fetch.as_mut().unwrap();
            for slot in &mut fetch.pending_taps {
                if let Some((tap_at, angle, vel)) = *slot
                    && now >= tap_at
                {
                    ball.pulse_tap(angle, vel[0], vel[1]);
                    *slot = None;
                }
            }
        }
        if let Some((hit_at, vel, life)) = self.fetch.as_ref().unwrap().pending_bat
            && now >= hit_at
        {
            let ball = self.yarn.as_mut().unwrap();
            ball.bat(vel[0], vel[1], now, life);
            bx_by = ball.center();
            let fetch = self.fetch.as_mut().unwrap();
            fetch.pending_bat = None;
            fetch.pending_taps = [None; 2];
            fetch.bats = fetch.bats.saturating_add(1);
            fetch.started = now;
            fetch.last_bat = Some(now);
            fetch.cooldown_until = now + Duration::from_millis(380);
            do_meow = rand_u64(fetch.bats as u64 + 17) % 100 < 35;
        }
        if do_meow {
            self.cat.meow();
        }
        if wall_bounced && !self.cat.fetch_busy() {
            let side = if bx_by.0 >= self.cat.chase.x as f64 {
                1.0
            } else {
                -1.0
            };
            self.cat
                .play_fetch_trick(motion::FetchTrick::WallReboundDrift { side });
        }
        let (bx, by) = bx_by;
        let deliver_radius = (56.0 * scale).max(38.0);
        let ptr_screen_dist = (self.pointer.0 - bx).hypot(self.pointer.1 - by);
        if let Some(fetch) = &mut self.fetch
            && fetch.finish_at.is_none()
            && fetch.bats >= 1
            && fetch
                .last_bat
                .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(160))
            && ptr_screen_dist <= deliver_radius
        {
            // 给玩家留 240ms 的反应窗，若迎球回踢可继续对拍，否则庆祝收尾并淡出。
            fetch.finish_at = Some(now + Duration::from_millis(240));
        }
        self.cat.chase_ball(
            bx as f32,
            by as f32,
            now.saturating_duration_since(self.start).as_secs_f64(),
        );

        // 3. 中距见球滚慢时偶发压身小伏击；青耳小黑遇死角慢球派嘿咻顶回场中；追到球边花式回踢。
        let ball_speed = self.yarn.as_ref().unwrap().speed();
        let fetch = self.fetch.as_ref().unwrap();
        if fetch.pending_bat.is_some()
            || fetch.finish_at.is_some()
            || now < fetch.cooldown_until
            || self.cat.fetch_busy()
        {
            return;
        }
        let body = self.cat.chase.body();
        let bg = (
            bx as f32 / scale as f32,
            by as f32 / (scale as f32 * rig::SIN),
        );
        let dist = (bg.0 - body.0).hypot(bg.1 - body.1);
        let w = self.screen.width as f64;
        let h = self.screen.height as f64;
        let bats = fetch.bats;
        let near_x = bx < 75.0 || bx > w - 75.0;
        let near_y = by < 75.0 || by > h - 75.0;
        let in_corner = (near_x && near_y) || ((near_x || near_y) && ball_speed < 35.0);
        if self.cat.is_xiaohei()
            && in_corner
            && ball_speed < 60.0
            && dist > 95.0
            && now >= fetch.rescue_until
        {
            let roll = rand_u64(bats as u64 + 89) % 100 < 45;
            #[cfg(test)]
            let trigger = fetch.rescue_force || roll;
            #[cfg(not(test))]
            let trigger = roll;
            if trigger {
                self.cat.play_fetch_trick(motion::FetchTrick::HeixiuAssist);
                let (tx, ty) = (w * 0.5 - bx, h * 0.5 - by);
                let len = tx.hypot(ty).max(1.0);
                let (vx, vy) = (tx / len * 600.0, ty / len * 600.0);
                let fetch = self.fetch.as_mut().unwrap();
                fetch.pending_taps = [
                    Some((now + Duration::from_millis(120), 0.0, [vx * 0.12, vy * 0.12])),
                    None,
                ];
                fetch.pending_bat = Some((
                    now + Duration::from_millis(210),
                    [vx, vy / rig::SIN as f64],
                    3.2,
                ));
                fetch.rescue_until = now + Duration::from_millis(6000);
                return;
            }
            self.fetch.as_mut().unwrap().rescue_until = now + Duration::from_millis(2800);
        }
        if (95.0..175.0).contains(&dist) && ball_speed < 95.0 {
            self.cat.play_fetch_trick(motion::FetchTrick::Stalk);
        }
        let is_xiaohei = self.cat.is_xiaohei();
        let next_slot = self.fetch.as_mut().unwrap().peek_slot(is_xiaohei);
        let (trigger_dist, _, _) = fetch_trick_spec(is_xiaohei, next_slot, 1.0);
        if dist <= trigger_dist && !self.cat.chase.dashing() {
            if bats >= 1 && ptr_screen_dist <= deliver_radius {
                let fetch = self.fetch.as_mut().unwrap();
                fetch.finish_at = Some(now + Duration::from_millis(180));
                return;
            }
            let (_, sign) = self.fetch.as_mut().unwrap().pop_slot(is_xiaohei);
            let (_, trick, delay_ms) = fetch_trick_spec(is_xiaohei, next_slot, sign);
            if let Some(t) = trick {
                self.cat.play_fetch_trick(t);
            } else {
                self.cat.press(if sign >= 0.0 {
                    Clip::Left
                } else {
                    Clip::Right
                });
            }
            let px = self.pointer.0 as f32 / scale as f32;
            let py = self.pointer.1 as f32 / (scale as f32 * rig::SIN);
            let (dx, dz) = (px - bg.0, py - bg.1);
            let ptr_dist = dx.hypot(dz);
            let (vel, life) = if ptr_dist <= 38.0 {
                let (sin, cos) = self.cat.chase.yaw.sin_cos();
                ([sin as f64 * 340.0, cos as f64 * 340.0], 2.2)
            } else {
                let angle = dz.atan2(dx) as f64;
                let speed = (ptr_dist as f64 * 2.4).clamp(480.0, 960.0);
                ([angle.cos() * speed, angle.sin() * speed], 3.2)
            };
            let fetch = self.fetch.as_mut().unwrap();
            fetch.pending_taps = match trick {
                Some(motion::FetchTrick::JuggleTap) => [
                    Some((now + Duration::from_millis(120), 0.25 * sign, [60.0 * sign as f64, -20.0])),
                    Some((now + Duration::from_millis(260), -0.25 * sign, [-60.0 * sign as f64, 20.0])),
                ],
                Some(motion::FetchTrick::HeixiuAssist) => [
                    Some((now + Duration::from_millis(210), 0.0, [40.0 * sign as f64, -15.0])),
                    None,
                ],
                Some(motion::FetchTrick::HeixiuDoubleTeam) => [
                    Some((now + Duration::from_millis(180), 0.35 * sign, [45.0 * sign as f64, -18.0])),
                    Some((now + Duration::from_millis(290), -0.35 * sign, [-45.0 * sign as f64, 18.0])),
                ],
                _ => [None; 2],
            };
            fetch.pending_bat = Some((now + Duration::from_millis(delay_ms), vel, life));
        }
    }

    /// 先按事件发生的位置更新按键和拖拽状态，再由绘制时钟消费最新状态。
    fn input(&mut self, event: Event, scale: f64, now: Instant) {
        let (x, y) = self.pointer;
        let sample = now.saturating_duration_since(self.start).as_secs_f64();
        match event {
            Event::Move(..) => {
                self.cursor.moved(x, y, sample);
                // 追球期间移动鼠标不打断追逐；超过抛球宽限期后把光标迎到球边可直接把球踢回给小猫连拍。
                let mut nudge_trick = None;
                let mut nudge_meow = false;
                if let Some(fetch) = &mut self.fetch
                    && (fetch.bats >= 1
                        || now.saturating_duration_since(fetch.started)
                            >= Duration::from_millis(220))
                    && fetch
                        .last_nudge
                        .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(260))
                    && let Some(ball) = &mut self.yarn
                {
                    let (bx, by) = ball.center();
                    if (x - bx).hypot(y - by) <= (46.0 * scale).max(30.0) {
                        let (tx, ty) = (
                            self.screen.width as f64 * 0.5 - bx,
                            self.screen.height as f64 * 0.5 - by,
                        );
                        let (dx, dy) = if (bx - x).hypot(by - y) > 4.0 {
                            (bx - x, by - y)
                        } else {
                            (tx, ty)
                        };
                        let len = dx.hypot(dy).max(1.0);
                        ball.bat(
                            dx / len * 560.0,
                            (dy / len * 560.0) / rig::SIN as f64,
                            now,
                            3.0,
                        );
                        fetch.started = now;
                        fetch.pending_bat = None;
                        fetch.pending_taps = [None; 2];
                        fetch.finish_at = None;
                        fetch.last_bat = None;
                        fetch.last_nudge = Some(now);
                        fetch.cooldown_until = now + Duration::from_millis(240);
                        nudge_trick = Some(if rand_u64(19).is_multiple_of(2) {
                            let side = if rand_u64(23).is_multiple_of(2) {
                                1.0
                            } else {
                                -1.0
                            };
                            motion::FetchTrick::WatchZip { side }
                        } else {
                            motion::FetchTrick::RallyPerk
                        });
                        nudge_meow = fetch.bats >= 1 && rand_u64(29) % 100 < 50;
                    }
                }
                if let Some(trick) = nudge_trick {
                    self.cat.play_fetch_trick(trick);
                }
                if nudge_meow {
                    self.cat.meow();
                }
                let sleeping = matches!(self.cat.clip, Clip::Sleep | Clip::LieDown | Clip::Sit);
                // 左键拖动先分类为“划词/框选伴读”或“非 Text 起手快晃唤出毛线球”，再通知猫咪移动。
                if !self.held
                    && self.fetch.is_none()
                    && self.cat.clip != Clip::Spin
                    && let Some((u, v)) = self.origin
                {
                    if self.drag_yarn_allowed {
                        if self.drag_flips > 0
                            && self.drag_first_flip.is_some_and(|t0| {
                                now.saturating_duration_since(t0) > Duration::from_millis(550)
                            })
                        {
                            self.drag_flips = 0;
                            self.drag_dir = 0.;
                            self.drag_first_flip = None;
                            self.drag_anchor = (x, y);
                            self.drag_extreme = (x, y);
                            self.drag_stroke_start = now;
                        }
                        let ex_dx = self.drag_extreme.0 - self.drag_anchor.0;
                        let ex_dy = self.drag_extreme.1 - self.drag_anchor.1;
                        let ext_len = ex_dx.hypot(ex_dy);
                        let st_dx = x - self.drag_extreme.0;
                        let st_dy = y - self.drag_extreme.1;
                        let dot = st_dx * ex_dx + st_dy * ex_dy;
                        let cur_len = (x - self.drag_anchor.0).hypot(y - self.drag_anchor.1);
                        if ext_len < 4. || dot >= 0. || cur_len > ext_len {
                            if ext_len < 1. {
                                self.drag_stroke_start = now;
                            }
                            self.drag_extreme = (x, y);
                        } else if st_dx.hypot(st_dy) >= 8.0 {
                            let stroke_dur = now.saturating_duration_since(self.drag_stroke_start);
                            if ext_len >= 24.0 && stroke_dur <= Duration::from_millis(320) {
                                let axis = if ex_dx.abs() >= ex_dy.abs() {
                                    ex_dx.signum()
                                } else {
                                    ex_dy.signum()
                                };
                                if self.drag_flips == 0 || axis * self.drag_dir < 0. {
                                    if self.drag_flips == 0 {
                                        self.drag_first_flip = Some(now);
                                    }
                                    self.drag_flips = self.drag_flips.saturating_add(1);
                                    self.drag_dir = axis;
                                }
                                self.drag_anchor = self.drag_extreme;
                                self.drag_extreme = (x, y);
                                self.drag_stroke_start = now;
                            } else {
                                self.drag_flips = 0;
                                self.drag_dir = 0.;
                                self.drag_first_flip = None;
                                self.drag_anchor = self.drag_extreme;
                                self.drag_extreme = (x, y);
                                self.drag_stroke_start = now;
                            }
                        }
                    }
                    let dist_from_origin = (x - u).hypot(y - v);
                    let spawn_yarn = self.drag_yarn_allowed
                        && self.drag_flips >= 2
                        && self.drag_first_flip.is_some_and(|t0| {
                            now.saturating_duration_since(t0) <= Duration::from_millis(550)
                        });
                    if spawn_yarn {
                        self.held = true;
                        self.selecting = false;
                        self.cat.set_selection(None);
                        self.cat
                            .moved(x as f32, y as f32, self.origin.is_some(), sample);
                        let ball = Yarn::new(
                            x,
                            y,
                            scale,
                            self.screen.width.into(),
                            self.screen.height.into(),
                        );
                        let (height, dy) = ball.grab(scale);
                        self.cat.grab(height, dy);
                        self.yarn_last_carry = now;
                        self.yarn = Some(ball);
                        self.next = now;
                    } else {
                        if dist_from_origin >= 3.0 {
                            self.selecting = true;
                            self.cat
                                .set_selection(Some((u as f32, v as f32, x as f32, y as f32)));
                        }
                        self.cat
                            .moved(x as f32, y as f32, self.origin.is_some(), sample);
                    }
                } else {
                    if self.held
                        && let Some(ball) = &mut self.yarn
                    {
                        // 抓球期间按输入事件实时采样速度，防止两帧之间快甩松手丢速度。
                        let cdt = now.saturating_duration_since(self.yarn_last_carry).as_secs_f64();
                        if cdt >= 0.002 {
                            ball.carry(x, y, self.cat.layers.grip, self.cat.layers.yaw, cdt);
                            self.yarn_last_carry = now;
                        }
                    }
                    self.cat
                        .moved(x as f32, y as f32, self.origin.is_some(), sample);
                }
                if sleeping && !matches!(self.cat.clip, Clip::Sleep | Clip::LieDown | Clip::Sit) {
                    self.next = now
                }
                return;
            }
            Event::Left(true) if self.cat.clip != Clip::Spin => {
                if self.fetch.is_some() {
                    self.cursor.set_pressed(true);
                    self.cursor.pulse_click();
                    return;
                }
                self.origin = Some((x, y));
                self.selecting = false;
                self.drag_yarn_allowed = self.cursor.effective_shape() != cursor::CursorShape::Text;
                self.drag_anchor = (x, y);
                self.drag_extreme = (x, y);
                self.drag_flips = 0;
                self.drag_dir = 0.;
                self.drag_stroke_start = now;
                self.drag_first_flip = None;
                self.cat.set_selection(None);
                self.cursor.set_pressed(true);
                self.cursor.pulse_click();
                self.cat.set_left_down(true);
                self.cat.press(Clip::Left);
            }
            Event::Left(false) => {
                self.origin = None;
                self.drag_yarn_allowed = false;
                self.drag_flips = 0;
                self.drag_dir = 0.;
                self.drag_first_flip = None;
                let was_selecting = std::mem::take(&mut self.selecting);
                self.cat.set_selection(None);
                self.cursor.set_pressed(false);
                self.cat.set_left_down(false);
                let was_held = self.held;
                self.held = false;
                if was_selecting {
                    self.cat.moved(x as f32, y as f32, false, sample);
                }
                if was_held && let Some(yarn) = &mut self.yarn {
                    yarn.release(now);
                    if self.cat.behaviors.fetch
                        && self.cat.clip != Clip::Spin
                        && yarn.launch_fetch(now, 3.4)
                    {
                        let (bx, by) = yarn.center();
                        self.fetch = Some(Fetch {
                            started: now,
                            last_bat: None,
                            pending_bat: None,
                            pending_taps: [None; 2],
                            trick_bag: Vec::new(),
                            bag_xiaohei: self.cat.is_xiaohei(),
                            last_trick_slot: None,
                            #[cfg(test)]
                            forced_sign: None,
                            bats: 0,
                            cooldown_until: now + Duration::from_millis(160),
                            finish_at: None,
                            last_nudge: None,
                            rescue_until: now + Duration::from_millis(600),
                            #[cfg(test)]
                            rescue_force: false,
                        });
                        self.cat.chase_ball(bx as f32, by as f32, sample);
                    }
                }
            }
            Event::Right if !self.held => {
                self.cursor.pulse_click();
                if self.fetch.is_none() {
                    self.cat.press(Clip::Right);
                }
            }
            Event::Middle if !self.held => {
                self.cursor.pulse_click();
                if self.fetch.is_none()
                    && self.cat.behaviors.fetch
                    && self
                        .last_middle
                        .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_millis(380))
                {
                    self.last_middle = None;
                    self.toss_yarn(scale, now);
                } else {
                    self.last_middle = Some(now);
                    if self.fetch.is_none() {
                        self.cat.press(Clip::Both);
                    }
                }
            }
            Event::TossYarn => self.toss_yarn(scale, now),
            Event::Wheel(dx, dy) if !self.held => {
                if self.fetch.is_none() {
                    self.cat.scroll(dx, dy);
                }
            }
            Event::Volume if !self.held => self.cat.meow(),
            Event::Audio(playing) => self.cat.set_audio_playing(playing),
            Event::AudioDevice if !self.held => self.cat.audio_device_changed(),
            Event::Mute(muted) => self.cat.set_muted(muted, false),
            Event::Power {
                plugged,
                low_battery,
            } => self.cat.power_changed(plugged, low_battery),
            Event::Fullscreen(active) => self.cat.set_fullscreen(active),
            Event::KeyTap if !self.held => self.cat.key_tap(),
            Event::Clipboard if !self.held => self.cat.clipboard_changed(),
            Event::Notify if !self.held => self.cat.desktop_notify(),
            Event::Shape(shape) => {
                self.cursor.set_shape(shape);
                self.cat.set_cursor_shape(shape);
            }
            Event::Configure(config) => {
                self.cat.behaviors = config.behaviors;
                self.cat.set_xiaohei(config.xiaohei);
                self.renderer.set_xiaohei(config.xiaohei);
                self.cursor.set_xiaohei(config.xiaohei);
            }
            _ => {}
        }
        self.next = now;
    }

    /// 快捷扔出一颗毛线球朝屏中滚动并启动无限追球（供托盘与双击中键复用）。
    fn toss_yarn(&mut self, scale: f64, now: Instant) {
        if self.held || !self.cat.behaviors.fetch || self.cat.clip == Clip::Spin {
            return;
        }
        let w = self.screen.width as f64;
        let h = self.screen.height as f64;
        let bx = self.pointer.0.clamp(48.0, (w - 48.0).max(48.0));
        let by = self.pointer.1.clamp(48.0, (h - 48.0).max(48.0));
        let mut ball = Yarn::new(bx, by, scale, w, h);
        ball.release(now);
        let base_ang = (h * 0.5 - by).atan2(w * 0.5 - bx);
        let jitter = ((rand_u64(41) % 901) as f64 / 1000.0 - 0.45) * 2.0;
        let speed = 560.0 + (rand_u64(43) % 201) as f64;
        let ang = base_ang + jitter * 0.5;
        ball.bat(ang.cos() * speed, ang.sin() * speed / rig::SIN as f64, now, 3.4);
        let (cx, cy) = ball.center();
        self.yarn = Some(ball);
        self.fetch = Some(Fetch {
            started: now,
            last_bat: None,
            pending_bat: None,
            pending_taps: [None; 2],
            trick_bag: Vec::new(),
            bag_xiaohei: self.cat.is_xiaohei(),
            last_trick_slot: None,
            #[cfg(test)]
            forced_sign: None,
            bats: 0,
            cooldown_until: now + Duration::from_millis(160),
            finish_at: None,
            last_nudge: None,
            rescue_until: now + Duration::from_millis(600),
            #[cfg(test)]
            rescue_force: false,
        });
        let sample = now.saturating_duration_since(self.start).as_secs_f64();
        self.cat.chase_ball(cx as f32, cy as f32, sample);
    }

    /// 推进一帧追球、猫咪姿态和毛线球物理，方便无头单元测试直接复用。
    /// @param dt 本帧间隔（秒）
    /// @param scale 猫的缩放比例
    /// @param now 当前单调时刻
    /// @return 本帧求解后的猫咪姿态
    fn tick(&mut self, dt: f64, scale: f64, now: Instant) -> rig::Pose {
        // 松手后的毛线球先推进本帧物理，确保追球与拍击使用同一帧坐标。
        if !self.held
            && let Some(ball) = &mut self.yarn
            && !ball.step(dt, now)
        {
            self.yarn = None;
            self.cancel_fetch(now, false);
        }
        self.step_fetch(scale, now);
        let pose = self.cat.advance(
            dt,
            now.saturating_duration_since(self.start).as_secs_f64(),
            self.screen.width as f32,
            self.screen.height as f32,
            scale as f32,
            self.held,
        );
        if self.cat.hunt_landed() {
            self.cursor.pulse_click();
        }
        if self.held
            && let Some(ball) = &mut self.yarn
        {
            if now.saturating_duration_since(self.yarn_last_carry) >= Duration::from_millis(8) {
                ball.carry(
                    self.pointer.0,
                    self.pointer.1,
                    self.cat.layers.grip,
                    self.cat.layers.yaw,
                    dt,
                );
                self.yarn_last_carry = now;
            }
            if !ball.step(dt, now) {
                self.yarn = None;
                self.cancel_fetch(now, false);
            }
        }
        pose
    }

    /// 黑点随坐标立即移动，猫与球按各自状态绘制，避免高回报率鼠标导致重复绘制整只猫。
    fn draw(&mut self, d: &mut Display, settings: Settings, now: Instant) -> Result<bool> {
        let s = self.screen;
        let (x, y) = self.pointer;
        let due = now >= self.next;
        if due {
            let dt = now
                .duration_since(self.last)
                .as_secs_f64()
                .clamp(0.001, 0.1);
            self.last = now;
            self.cat.behaviors = settings.behaviors;
            self.cat.set_xiaohei(settings.xiaohei);
            self.renderer.set_xiaohei(settings.xiaohei);
            self.cursor.set_xiaohei(settings.xiaohei);
            let pose = self.tick(dt, settings.scale, now);
            if self.cat.take_droplet_boop() {
                self.cursor.pulse_click();
                self.cursor_dirty = true;
            }
            let (cat_x, cat_y) = self.cat.position(settings.scale as f32);
            self.renderer.opacity = self.cat.opacity;
            let image = self.renderer.draw(
                &pose,
                settings.scale,
                settings.orange,
                self.cat.layers.voice_time(),
                (cat_x, cat_y, s.width as f32),
            );
            d.show(
                Layer::Cat,
                s,
                cat_x.round() as i32 - paint::ORIGIN.0,
                cat_y.round() as i32 - paint::ORIGIN.1,
                image,
            )?;
            if let Some(ball) = &mut self.yarn {
                ball.set_xiaohei(settings.xiaohei);
                let (bx, by, image) = ball.draw(s.scale);
                d.show(Layer::Yarn, s, bx, by, image)?;
            } else if d.visible(Layer::Yarn) {
                d.hide(Layer::Yarn)?;
            }
            if self.cursor.update(
                dt as f32,
                settings.orange,
                self.cat.stalking(),
                self.cat.affectionate(),
            ) {
                self.cursor_dirty = true;
            }
            let base_fps = self.cat.fps(s.hz, settings.low_power);
            let fps = if self.yarn.is_some() {
                if settings.low_power {
                    s.hz.min(60)
                } else {
                    s.hz
                }
            } else if self.cursor.animating() {
                base_fps.max(s.hz.min(60))
            } else {
                base_fps
            };
            let interval = Duration::from_secs_f64(1. / fps as f64);
            self.next += interval;
            if self.next <= now {
                self.next = now + interval
            }
        }
        let pos = (x.round() as i32 - 24, y.round() as i32 - 24);
        if self.held {
            if d.visible(Layer::Yarn) && self.laser_pos.take().is_some() {
                d.hide(Layer::Laser)?
            }
        } else if self.laser_pos != Some(pos) || self.cursor_dirty || !d.visible(Layer::Laser) {
            d.show(Layer::Laser, s, pos.0, pos.1, self.cursor.pixmap())?;
            self.laser_pos = Some(pos);
            self.cursor_dirty = false;
        }
        Ok(due)
    }
}

/// 兼容原 Qt 版锁文件的前两行，避免两代程序同时管理同一个 KWin 心跳。
fn lock_instance(runtime: &Path) -> Result<Option<File>> {
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(runtime.join("catcursor.lock"))?;
    match file.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(()) => {}
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    if let Some(pid) = text.lines().next().and_then(|s| s.parse::<u32>().ok())
        && pid != std::process::id()
        && fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|s| s.trim() == "catcursor")
    {
        return Ok(None);
    }
    file.set_len(0)?;
    std::io::Seek::rewind(&mut file)?;
    writeln!(
        file,
        "{}\ncatcursor\n{}",
        std::process::id(),
        fs::read_to_string("/proc/sys/kernel/hostname")?.trim()
    )?;
    Ok(Some(file))
}

fn main() -> Result<()> {
    let runtime =
        PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("需要桌面会话 XDG_RUNTIME_DIR")?);
    let Some(_lock) = lock_instance(&runtime)? else {
        eprintln!("catcursor: 已有实例运行");
        return Ok(());
    };
    let quit = Arc::new(AtomicBool::new(false));
    for signal in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
    ] {
        signal_hook::flag::register(signal, quit.clone())?;
    }
    let mut display = Display::new()?;
    let wayland = matches!(display, Display::Wayland(_));
    let mut settings = Settings::load();
    settings.low_power |= env::args().any(|a| a == "--low-power");
    let sender = Sender::new()?;
    let mut tray = tray::spawn(settings, sender.clone())
        .map_err(|e| eprintln!("catcursor: 托盘不可用 ({e:#})"));
    let mut input = input::Input::new(sender.clone(), wayland, &runtime)?;
    let mut scene: Option<Scene> = None;
    let mut global = None;
    let mut left_down = false;
    // Wayland 要等锁屏服务明确解锁后，才能用桌面图层替代系统箭头。
    let mut screen_locked = if wayland { None } else { Some(false) };
    let mut cursor_shape: Option<CursorShape> = None;
    let mut audio_playing = false;
    let mut muted = false;
    let mut mute_seen = false;
    let init_clock = current_local_clock();
    let mut last_hour = init_clock.map(|(h, _)| h);
    let mut time_period = last_hour.map_or(motion::TimePeriod::Normal, time_period_for_hour);
    let mut time_checked_at = Instant::now();
    let mut events = Vec::new();
    let mut pointer_at = Instant::now();
    let debug = env::var_os("CATCURSOR_DEBUG").is_some();
    let mut since = Instant::now();
    let mut frames = 0;
    let mut last_clip = None;
    eprintln!(
        "catcursor: Rust / {}",
        if wayland { "Wayland" } else { "X11" }
    );
    while !quit.load(Ordering::Relaxed) {
        // 1. 先处理输出变化和最新输入。配置变更后即使指针不动也要重画。
        display.pump()?;
        sender.take(&mut events);
        let now = Instant::now();
        if now.saturating_duration_since(time_checked_at) >= Duration::from_secs(60) {
            time_checked_at = now;
            if let Some((h, m)) = current_local_clock() {
                time_period = time_period_for_hour(h);
                if let Some(state) = &mut scene {
                    state.cat.set_time_period(time_period);
                    if last_hour.is_some_and(|prev| prev != h) && m <= 2 {
                        state.cat.trigger_hour_chime(h);
                    }
                }
                last_hour = Some(h);
            }
        }
        if !wayland && now >= pointer_at {
            if let Some((x, y)) = display.pointer()?
                && global != Some((x, y))
            {
                events.push((Event::Move(x, y), now))
            }
            pointer_at = now + Duration::from_millis(8);
        }
        // 没有输入时也检查热插拔。逐个处理按键边界，避免跨屏同一批次的按下事件丢失。
        for (event, sample) in events
            .drain(..)
            .map(|(e, t)| (Some(e), t))
            .chain([(None, now)])
        {
            match event {
                Some(Event::Quit) => return Ok(()),
                Some(Event::Configure(config)) => {
                    if config.low_power != settings.low_power
                        && let Ok(t) = &mut tray
                    {
                        t.reset();
                    }
                    settings = config;
                }
                Some(Event::ScreenLock(locked)) => {
                    screen_locked = locked;
                    // 锁屏时撤下所有桌面图层，解锁后等新坐标重建，避免延续上次拖拽。
                    if locked == Some(true) {
                        global = None;
                        left_down = false;
                    }
                }
                Some(Event::Shape(shape)) => cursor_shape = Some(shape),
                Some(Event::Audio(playing)) => audio_playing = playing,
                Some(Event::Mute(m)) => {
                    let silent = !mute_seen;
                    mute_seen = true;
                    muted = m;
                    if silent {
                        if let Some(state) = &mut scene {
                            state.cat.set_muted(m, true);
                        }
                        continue;
                    }
                }
                _ if screen_locked == Some(true) => continue,
                Some(Event::Move(x, y)) => global = Some((x, y)),
                Some(Event::Left(down)) => left_down = down,
                _ => {}
            }
            let screen = global
                .filter(|_| !settings.paused)
                .and_then(|(x, y)| display.screen(x, y));
            // 两屏仍在线且有公共边时才延续追逐。锁屏、暂停、拖球和热插拔保持原重置路径。
            if let (Some(state), Some(next)) = (&mut scene, screen)
                && state.screen != next
                && !left_down
                && state.origin.is_none()
                && !state.held
                && state.screen.adjacent(next)
                && display.screen(state.screen.x as f64, state.screen.y as f64)
                    == Some(state.screen)
            {
                state.cross_to(next, sample);
                display.hide(Layer::Yarn)?;
            } else if scene.as_ref().map(|s| s.screen) != screen {
                if let Ok(t) = &mut tray {
                    t.reset();
                }
                for layer in [Layer::Laser, Layer::Yarn, Layer::Cat] {
                    display.hide(layer)?
                }
                scene = screen.map(|s| {
                    let (x, y) = global.unwrap();
                    let pointer = (x - s.x as f64, y - s.y as f64);
                    let mut state =
                        Scene::new(s, pointer, settings.scale, settings.behaviors, sample);
                    if let Some(shape) = cursor_shape {
                        state.cursor.set_shape(shape);
                        state.cat.set_cursor_shape(shape);
                    }
                    state.cat.set_audio_playing(audio_playing);
                    state.cat.set_muted(muted, true);
                    state.cat.set_time_period(time_period);
                    state.cat.set_xiaohei(settings.xiaohei);
                    state.renderer.set_xiaohei(settings.xiaohei);
                    state.cursor.set_xiaohei(settings.xiaohei);
                    if left_down {
                        state.origin = Some(pointer)
                    }
                    state
                });
            }
            if let (Some(state), Some(event), Some((x, y))) = (&mut scene, event, global) {
                state.cat.behaviors = settings.behaviors;
                state.pointer = (x - state.screen.x as f64, y - state.screen.y as f64);
                state.input(event, settings.scale, sample);
            }
        }

        // 2. 确认替代指针已提交才续期。暂停、切屏或坐标流中断时还原系统箭头。
        let mut deadline = now + Duration::from_millis(500);
        if let Some(state) = &mut scene {
            let started = Instant::now();
            let drawn = state.draw(&mut display, settings, now)?;
            if drawn && let Ok(t) = &mut tray {
                t.frame(now, started.elapsed());
            }
            if drawn && debug {
                let action = state.cat.layers.state(state.cat.clip, state.held);
                if last_clip != Some(action) {
                    eprintln!("catcursor: 动作 {:?}", action);
                    last_clip = Some(action);
                }
                frames += 1;
                if since.elapsed().as_secs_f64() >= 3. {
                    eprintln!(
                        "catcursor: {:?} {:.1} fps",
                        action,
                        frames as f64 / since.elapsed().as_secs_f64()
                    );
                    frames = 0;
                    since = now;
                }
            }
            deadline = deadline.min(state.next);
        }
        display.pump()?;
        let replacement = display.visible(Layer::Laser)
            || (scene.as_ref().is_some_and(|s| s.held) && display.visible(Layer::Yarn));
        input.set_hidden(screen_locked == Some(false) && settings.hide_cursor && replacement);

        // 3. 显示连接、指针和托盘事件均可提前唤醒，无需在睡眠帧之间轮询。
        if !wayland {
            deadline = deadline.min(pointer_at)
        }
        let timeout = Timespec::try_from(deadline.saturating_duration_since(Instant::now()))?;
        // SAFETY: display 在本次 poll 完成前始终持有连接，不会替换描述符。
        let connection = unsafe { BorrowedFd::borrow_raw(display.fd()) };
        let mut fds = [
            PollFd::new(&connection, PollFlags::IN),
            PollFd::new(&sender.0.wake, PollFlags::IN),
        ];
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) | Err(Errno::INTR) => (),
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

/// 读取本机当前时分 `(hour, minute)`，用于时段轻仪式与整点轻报时。
fn current_local_clock() -> Option<(u32, u32)> {
    let out = std::process::Command::new("date")
        .arg("+%H %M")
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut parts = text.split_whitespace();
    let h = parts.next()?.parse::<u32>().ok()?;
    let m = parts.next()?.parse::<u32>().ok()?;
    Some((h, m))
}

/// 根据当前小时判定时段轻仪式（清晨 05–10、午后 13–15、深夜 23–05）。
fn time_period_for_hour(h: u32) -> motion::TimePeriod {
    match h {
        5..10 => motion::TimePeriod::Morning,
        13..15 => motion::TimePeriod::Afternoon,
        23..=24 | 0..5 => motion::TimePeriod::Night,
        _ => motion::TimePeriod::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossing_keeps_chasing_across_mixed_scale_screens() {
        let left = Screen {
            x: -1280,
            y: -60,
            width: 1280,
            height: 720,
            scale: 1,
            hz: 60,
        };
        let right = Screen {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 2,
            hz: 144,
        };
        assert!(left.adjacent(right) && right.adjacent(left));
        assert!(!left.adjacent(Screen { y: 660, ..right }));
        assert!(!left.adjacent(left));
        assert!(!left.adjacent(Screen { x: 20, ..right }));

        // 1. 左屏助跑后立即折返，任何一次换屏都不能重播入场、移动脚底或重置朝向。
        let start = Instant::now();
        let mut scene = Scene::new(
            left,
            (900., 360.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        let dt = 1. / 120.;
        let mut head_first = false;
        let mut tail_last = false;
        for i in 0..176 {
            let now = start + Duration::from_secs_f64(dt * i as f64);
            let gx = -380. + (i as f64 * 5.).min(740.);
            if i == 76 {
                let feet = scene.cat.chase.foot_origin();
                let velocity = scene.cat.chase.velocity();
                let (cx, cy) = scene.cat.position(0.78);
                for target in [right, left, right] {
                    scene.cross_to(target, now);
                    let (x, y) = scene.cat.position(0.78);
                    assert!((x + target.x as f32 - cx + 1280.).abs() < 0.001);
                    assert!((y + target.y as f32 - cy + 60.).abs() < 0.001);
                    assert_eq!(scene.cat.chase.foot_origin(), feet);
                    assert_eq!(scene.cat.chase.velocity(), velocity);
                    assert_ne!(scene.cat.clip, Clip::Loading);
                }
            }
            scene.pointer = (gx - scene.screen.x as f64, 300. - scene.screen.y as f64);
            scene.input(Event::Move(gx, 300.), 0.78, now);
            let pose = scene.tick(dt, 0.78, now);

            // 2. 在同一条接缝上依次经过头、骨盆、尾梢，不能把整只猫瞬移到黑点上。
            let x = scene.cat.position(0.78).0 + scene.screen.x as f32;
            let joint = |index: usize| x + pose.joints[index].0 * 0.78;
            head_first |= joint(4) > 0. && joint(0) < 0.;
            tail_last |= joint(0) > 0. && joint(42) < 0.;
        }
        assert!(head_first && tail_last);
        assert!(scene.cat.position(0.78).0 > 200.);
    }

    #[test]
    fn moves_preserve_click_boundaries_and_drag_threshold() {
        let sender = Sender::new().unwrap();
        for e in [
            Event::Move(3., 3.),
            Event::Move(10., 10.),
            Event::Left(true),
            Event::Move(12., 10.),
            Event::Left(false),
        ] {
            assert!(sender.send(e));
        }
        let mut events = vec![];
        sender.take(&mut events);
        assert!(matches!(
            events
                .iter()
                .map(|&(e, _)| e)
                .collect::<Vec<_>>()
                .as_slice(),
            [
                Event::Move(3., 3.),
                Event::Move(10., 10.),
                Event::Left(true),
                Event::Move(12., 10.),
                Event::Left(false)
            ]
        ));
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1000,
            height: 600,
            scale: 1,
            hz: 60,
        };
        let now = Instant::now();
        let mut scene = Scene::new(screen, (10., 10.), 0.78, motion::Behaviors::default(), now);
        scene.input(Event::Left(true), 0.78, now);
        // 1. 慢速拖动 2px 仍为单击；3px 进入不挡字选区伴读而不出毛线球。
        for (i, dt_ms) in [(12., 40), (13., 80)] {
            let t = now + Duration::from_millis(dt_ms);
            scene.pointer = (i, 10.);
            scene.input(Event::Move(i, 10.), 0.78, t);
            assert!(!scene.held && scene.yarn.is_none());
            assert_eq!(scene.selecting, i == 13.);
        }
        // 2. 单向猛甩 200px 绝不误出毛线球。
        let t_swipe = now + Duration::from_millis(120);
        scene.pointer = (213., 10.);
        scene.input(Event::Move(213., 10.), 0.78, t_swipe);
        assert!(scene.selecting && !scene.held && scene.yarn.is_none());
        scene.input(Event::Left(false), 0.78, t_swipe);

        // 3. Text 光标起手即使快速来回晃也不出毛线球。
        scene.cursor.set_shape(cursor::CursorShape::Text);
        let t_text = t_swipe + Duration::from_millis(20);
        let _ = wiggle_yarn(&mut scene, t_text, (300., 200.), 0.78);
        assert!(scene.selecting && !scene.held && scene.yarn.is_none());
        scene.input(Event::Left(false), 0.78, t_text + Duration::from_millis(400));

        // 4. Default 光标按住快速折返 2 次（>= 24px，<= 550ms）唤出毛线球。
        scene.cursor.set_shape(cursor::CursorShape::Default);
        let t_wiggle = t_text + Duration::from_millis(500);
        let _ = wiggle_yarn(&mut scene, t_wiggle, (300., 200.), 0.78);
        assert!(scene.held && !scene.selecting && scene.yarn.is_some());
        scene.input(Event::Left(false), 0.78, t_wiggle + Duration::from_millis(400));
        assert!(!scene.held);
        assert!(scene.yarn.is_some());
    }

    #[test]
    fn circle_freezes_body_without_stopping_pointer_or_spawning_yarn() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 2560,
            height: 1600,
            scale: 1,
            hz: 240,
        };
        let start = Instant::now();
        let mut scene = Scene::new(
            screen,
            (1320., 700.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        // 1. 模拟 240 Hz 输入、60 Hz 绘制，确保低占用模式仍保留圈内采样。
        for i in 1..=240 {
            let t = i as f64 / 240.;
            let (sin, cos) = (t * 3. * std::f64::consts::TAU).sin_cos();
            let (x, y) = (1200. + 120. * cos, 700. + 120. * sin);
            scene.pointer = (x, y);
            scene.input(Event::Move(x, y), 0.78, start + Duration::from_secs_f64(t));
            if i % 4 == 0 {
                scene.cat.advance(1. / 60., t, 2560., 1600., 0.78, false);
            }
        }
        assert_eq!(scene.cat.clip, Clip::Spin);
        let pos = scene.cat.position(0.78);
        // 2. 转晕期间按键、滚动和音量变化均不能打断，指针仍可移动。
        let now = start + Duration::from_secs(1);
        for e in [
            Event::Left(true),
            Event::Right,
            Event::Wheel(0, 1),
            Event::Volume,
        ] {
            scene.input(e, 0.78, now);
        }
        scene.pointer = (2000., 600.);
        scene.input(Event::Move(2000., 600.), 0.78, now);
        assert!(scene.yarn.is_none() && !scene.held);
        scene.input(Event::Left(false), 0.78, now);
        assert_eq!(scene.cat.clip, Clip::Spin);
        // 3. 星星和螺旋眼随动画出现，起身前保持原位，恢复后自然奔跑到新位置且不瞬移。
        let mut dizzy = false;
        let mut prev_pos = pos;
        let mut saw_run = false;
        let mut max_step = 0.0_f32;
        for i in 1..=330 {
            let pose = scene
                .cat
                .advance(1. / 60., 1. + i as f64 / 60., 2560., 1600., 0.78, false);
            let cur = scene.cat.position(0.78);
            if scene.cat.clip == Clip::Spin {
                assert_eq!(pos, cur);
                dizzy |= pose.face[2] > 0.9 && pose.face[7] > 0.9 && pose.face[13] > 1.;
            } else {
                saw_run |= scene.cat.clip == Clip::Run;
                max_step = max_step.max((cur.0 - prev_pos.0).hypot(cur.1 - prev_pos.1));
            }
            prev_pos = cur;
            if i == 180 {
                assert_eq!(scene.cat.clip, Clip::Spin);
            }
        }
        assert!(dizzy);
        assert!(saw_run, "cat should run smoothly after dizzy spin");
        assert!(
            max_step < 32.0,
            "cat teleported after dizzy spin: max_step={max_step:.2}"
        );
        assert_ne!(scene.cat.clip, Clip::Spin);
        assert!((scene.cat.chase.x - 2000.).hypot(scene.cat.chase.y - 600.) < 35.);
    }

    /// 按住左键在空白处快速折返挥动两下（每段 32px / 120ms），用于测试毛线球唤出流程。
    fn wiggle_yarn(scene: &mut Scene, start: Instant, origin: (f64, f64), scale: f64) -> Instant {
        scene.pointer = origin;
        scene.input(Event::Left(true), scale, start);
        let mut now = start;
        let pts = [
            (origin.0 + 32., origin.1),
            origin,
            (origin.0 + 32., origin.1),
            origin,
        ];
        for (seg, &(tx, ty)) in pts.iter().enumerate() {
            let sx = scene.pointer.0;
            for k in 1..=6 {
                now = start + Duration::from_millis(((seg * 6 + k) * 20) as u64);
                let u = k as f64 / 6.;
                let px = sx + (tx - sx) * u;
                scene.pointer = (px, ty);
                scene.input(Event::Move(px, ty), scale, now);
                if scene.held {
                    return now;
                }
            }
        }
        now
    }

    /// 模拟快晃唤出并甩出毛线球，返回松手时刻。
    /// @param scene 测试场景
    /// @param start 起始时刻
    /// @param step_px 每帧向右拖动的逻辑像素
    /// @return 松手时的单调时刻
    fn toss_yarn(scene: &mut Scene, start: Instant, step_px: f64) -> Instant {
        let dt = 1. / 60.;
        let grabbed_at = wiggle_yarn(scene, start, (300., 350.), 0.78);
        assert!(scene.held && scene.yarn.is_some());
        let base_x = scene.pointer.0;
        let mut now = grabbed_at;
        for i in 1..=18 {
            now = grabbed_at + Duration::from_secs_f64(i as f64 * dt);
            scene.pointer = (base_x + i as f64 * step_px, 350.);
            scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, now);
            scene.tick(dt, 0.78, now);
        }
        scene.input(Event::Left(false), 0.78, now);
        now
    }

    #[test]
    fn fast_toss_triggers_fetch_bat_and_returns_to_pointer() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let start = Instant::now();
        let dt = 1. / 60.;
        let mut scene = Scene::new(
            screen,
            (300., 350.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        let release = toss_yarn(&mut scene, start, 12.0);
        if let Some(fetch) = &mut scene.fetch {
            // 该用例验证原始 Pounce -> HeadBoop 连拍间距不重叠，避免随机袋洗出其他花式干扰断言。
            fetch.bag_xiaohei = false;
            fetch.trick_bag = vec![1, 0];
            fetch.forced_sign = Some(1.0);
        }
        assert!(scene.fetch.is_some());
        assert!(!scene.held);

        let real_ptr = scene.pointer;
        let mut batted = false;
        let mut alive_past_default = false;
        let mut min_ball_gap = f32::MAX;
        let mut prev_dist = scene.yarn.as_ref().unwrap().center().0 - real_ptr.0;
        for i in 1..=290 {
            let now = release + Duration::from_secs_f64(i as f64 * dt);
            // 宽限期内轻微惯性移动不应打断追球。
            if i == 5 {
                scene.pointer = (real_ptr.0 + 18.0, real_ptr.1);
                scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, now);
                assert!(scene.fetch.is_some());
            }
            scene.tick(dt, 0.78, now);
            if i > 60 && scene.yarn.is_some() {
                alive_past_default = true;
            }
            if let Some(fetch) = &scene.fetch
                && fetch.bats > 0
            {
                batted = true;
            }
            if scene.fetch.is_some()
                && i >= 20
                && scene.cat.layers.strike_progress().is_none()
                && !scene.cat.fetch_pouncing()
                && let Some(ball) = &scene.yarn
            {
                let (bx, by) = ball.center();
                let cat_pos = scene.cat.position(0.78);
                let gap = ((cat_pos.0 - bx as f32) / 0.78).hypot((cat_pos.1 - by as f32) / 0.78);
                min_ball_gap = min_ball_gap.min(gap);
            }
            if let Some(ball) = &scene.yarn {
                prev_dist = prev_dist.min(ball.center().0 - scene.pointer.0);
            }
        }
        assert!(
            min_ball_gap >= 52.0,
            "thrown yarn ball overlapped cat during fetch: min_ball_gap={min_ball_gap:.1}"
        );
        assert!(
            alive_past_default,
            "ball should live past 0.9s while fetching"
        );
        assert!(batted, "cat should bat the tossed ball at least once");
        assert!(scene.fetch.is_none(), "fetch should finish within 4.2s");
        assert!(
            (scene.cat.chase.x - scene.pointer.0 as f32)
                .hypot(scene.cat.chase.y - scene.pointer.1 as f32)
                < 90.,
            "cat should return toward real pointer"
        );
    }

    #[test]
    fn slow_release_or_disabled_fetch_uses_default_fade() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let dt = 1. / 60.;
        for (behaviors, slow_release) in [
            (motion::Behaviors::default(), true),
            (
                motion::Behaviors {
                    fetch: false,
                    ..motion::Behaviors::default()
                },
                false,
            ),
        ] {
            let start = Instant::now();
            let mut scene = Scene::new(screen, (300., 350.), 0.78, behaviors, start);
            let release = if slow_release {
                // 先快晃唤出毛线球，再慢移停稳后松手，验证默认 0.9s 淡出逻辑。
                let grabbed_at = wiggle_yarn(&mut scene, start, (300., 350.), 0.78);
                assert!(scene.held && scene.yarn.is_some());
                let mut now = grabbed_at;
                for i in 1..=18 {
                    now = grabbed_at + Duration::from_secs_f64(i as f64 * dt);
                    scene.pointer = (scene.pointer.0 + 1.0, 350.);
                    scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, now);
                    scene.tick(dt, 0.78, now);
                }
                scene.input(Event::Left(false), 0.78, now);
                now
            } else {
                toss_yarn(&mut scene, start, 12.0)
            };
            assert!(scene.fetch.is_none());
            assert!(scene.yarn.is_some());
            scene.tick(dt, 0.78, release + Duration::from_millis(950));
            assert!(scene.yarn.is_none());
        }
    }

    #[test]
    fn fetch_ignores_interruptions_has_no_cap_and_finishes_on_delivery() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let dt = 1. / 60.;
        let start = Instant::now();
        let mut scene = Scene::new(
            screen,
            (300., 350.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        let release = toss_yarn(&mut scene, start, 12.0);
        let t1 = release + Duration::from_millis(260);
        scene.tick(dt, 0.78, t1);
        // 1. 移鼠、左/右/中键、滚轮及关闭开关均不会中途取消正在进行的追球。
        scene.pointer = (scene.pointer.0 + 220.0, scene.pointer.1);
        scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, t1);
        for ev in [
            Event::Left(true),
            Event::Left(false),
            Event::Right,
            Event::Middle,
            Event::Wheel(0, 1),
            Event::Configure(Settings {
                orange: false,
                xiaohei: false,
                scale: 0.78,
                low_power: false,
                hide_cursor: true,
                behaviors: motion::Behaviors {
                    fetch: false,
                    ..motion::Behaviors::default()
                },
                paused: false,
            }),
        ] {
            scene.input(ev, 0.78, t1);
            assert!(
                scene.fetch.is_some(),
                "event {ev:?} must not cancel active fetch before ball returns to mouse"
            );
        }

        // 2. 无拍球次数上限：bats 超过 8 次依然继续追球。
        if let Some(fetch) = &mut scene.fetch {
            fetch.bats = 10;
        }
        let t_kick = t1 + Duration::from_millis(300);
        let (bx, by) = scene.yarn.as_ref().unwrap().center();
        scene.pointer = (bx + 10.0, by);
        scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, t_kick);
        assert!(
            scene.fetch.as_ref().is_some_and(|f| f.last_nudge.is_some()),
            "fetch must allow unlimited rally kicks beyond old cap"
        );

        // 3. 一旦让球滚回鼠标附近并经过反应窗，正常庆祝收尾并让球淡出。
        let (bx, by) = scene.yarn.as_ref().unwrap().center();
        scene.pointer = (bx, by);
        if let Some(fetch) = &mut scene.fetch {
            fetch.last_bat = Some(t_kick);
        }
        let delivered_at = t_kick + Duration::from_millis(200);
        scene.tick(dt, 0.78, delivered_at);
        scene.tick(dt, 0.78, delivered_at + Duration::from_millis(260));
        assert!(scene.fetch.is_none(), "fetch should finish once ball reaches mouse");
        assert!(scene.yarn.is_some(), "delivered ball should fade smoothly");
        scene.tick(dt, 0.78, delivered_at + Duration::from_millis(820));
        assert!(scene.yarn.is_none(), "delivered ball should finish fading");
    }

    #[test]
    fn pointer_nudge_extends_yarn_fetch_rally() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let start = Instant::now();
        let dt = 1. / 60.;
        let mut scene = Scene::new(
            screen,
            (300., 350.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        let release = toss_yarn(&mut scene, start, 12.0);
        let mut now = release;
        for i in 1..=220 {
            now = release + Duration::from_secs_f64(i as f64 * dt);
            scene.tick(dt, 0.78, now);
            if scene.fetch.as_ref().is_some_and(|f| f.bats >= 1) {
                break;
            }
        }
        assert!(scene.fetch.as_ref().is_some_and(|f| f.bats >= 1));
        let (bx, by) = scene.yarn.as_ref().unwrap().center();
        // 先大幅移动鼠标靠近球，途中不得取消追球。
        scene.pointer = (bx + 120.0, by);
        scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, now);
        assert!(scene.fetch.is_some(), "approaching ball must keep fetch active");
        scene.pointer = (bx + 12.0, by);
        scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, now);
        assert!(
            scene
                .fetch
                .as_ref()
                .is_some_and(|f| f.last_nudge.is_some() && f.pending_bat.is_none()),
            "moving cursor onto rolling ball after first bat should nudge, clear stale pending_bat, and extend rally"
        );
    }

    #[test]
    fn selection_drag_avoids_rect_without_yarn_and_wiggle_spawns_yarn() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let dt = 1. / 60.;
        let scale = 0.55;

        // 1. Default 与 Text 下慢速多行划词均不出毛线球，且猫脚底与耳尖都避开选区矩形。
        for shape in [cursor::CursorShape::Default, cursor::CursorShape::Text] {
            let start = Instant::now();
            let mut scene = Scene::new(
                screen,
                (400., 300.),
                scale,
                motion::Behaviors::default(),
                start,
            );
            scene.cat.set_cursor_shape(shape);
            scene.input(Event::Left(true), scale, start);
            let mut now = start;
            for i in 1..=70 {
                now = start + Duration::from_secs_f64(i as f64 * dt);
                let u = i as f64 / 70.;
                let (px, py) = (400. + 220. * u, 300. + 140. * u);
                scene.pointer = (px, py);
                scene.input(Event::Move(px, py), scale, now);
                scene.tick(dt, scale, now);
            }
            assert!(scene.selecting && !scene.held && scene.yarn.is_none());
            // 多等几帧让小猫走稳到选区外侧安全点。
            for _ in 1..=60 {
                now += Duration::from_secs_f64(dt);
                scene.tick(dt, scale, now);
            }
            let (cx, cy) = scene.cat.position(scale as f32);
            let (min_x, max_x, min_y, max_y) = (400.0_f32, 620.0_f32, 300.0_f32, 440.0_f32);
            let ear_top = cy - 52.0 * scale as f32;
            let outside = cy < min_y || ear_top > max_y || cx + 18.0 < min_x || cx - 18.0 > max_x;
            assert!(
                outside,
                "cat should stay outside selection rect for {shape:?}: cat=({cx:.1}, {cy:.1}), ear_top={ear_top:.1}"
            );
            // 松手后解除选区伴读并允许回到光标附近。
            scene.input(Event::Left(false), scale, now);
            assert!(!scene.selecting && !scene.cat.selecting());
        }

        // 2. 慢速划词回拉微调（单程 450ms）不会误出毛线球。
        let start = Instant::now();
        let mut scene = Scene::new(
            screen,
            (500., 400.),
            scale,
            motion::Behaviors::default(),
            start,
        );
        scene.input(Event::Left(true), scale, start);
        let pts = [
            (528., 400.),
            (500., 400.),
            (528., 400.),
            (500., 400.),
        ];
        for (seg, &(tx, ty)) in pts.iter().enumerate() {
            let sx = scene.pointer.0;
            for k in 1..=9 {
                let now = start + Duration::from_millis(((seg * 9 + k) * 50) as u64);
                let u = k as f64 / 9.;
                let px = sx + (tx - sx) * u;
                scene.pointer = (px, ty);
                scene.input(Event::Move(px, ty), scale, now);
            }
        }
        assert!(scene.selecting && !scene.held && scene.yarn.is_none());
        scene.input(Event::Left(false), scale, start + Duration::from_millis(2000));

        // 3. Default 光标按住快速来回晃两下（>= 24px，<= 550ms）即可唤出毛线球。
        let _ = wiggle_yarn(
            &mut scene,
            start + Duration::from_millis(2100),
            (500., 400.),
            scale,
        );
        assert!(scene.held && !scene.selecting && scene.yarn.is_some());
    }

    #[test]
    fn fast_flick_between_ticks_still_launches_fetch() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let start = Instant::now();
        let mut scene = Scene::new(
            screen,
            (400., 350.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        let grabbed_at = wiggle_yarn(&mut scene, start, (400., 350.), 0.78);
        assert!(scene.held && scene.yarn.is_some());
        let base_x = scene.pointer.0;
        // 模拟两帧渲染之间完成快甩并立刻松手（不调用 tick）。
        let mut now = grabbed_at;
        for i in 1..=4 {
            now = grabbed_at + Duration::from_millis(i * 8);
            scene.pointer = (base_x + i as f64 * 12.0, 350.);
            scene.input(Event::Move(scene.pointer.0, scene.pointer.1), 0.78, now);
        }
        scene.input(Event::Left(false), 0.78, now);
        assert!(
            scene.fetch.is_some(),
            "flicking yarn between render ticks must still launch fetch"
        );
    }

    #[test]
    fn fetch_keeps_kicking_until_ball_reaches_mouse() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let start = Instant::now();
        let dt = 1. / 60.;
        let mut scene = Scene::new(
            screen,
            (300., 350.),
            0.78,
            motion::Behaviors::default(),
            start,
        );
        let release = toss_yarn(&mut scene, start, 12.0);
        // 甩出球后把鼠标移到屏幕另一侧很远处，小猫应持续把球踢回鼠标身边才结束。
        let goal = (120.0, 350.0);
        let mut min_ball_to_ptr = f64::MAX;
        let mut finished_cleanly = false;
        let mut max_bats = 0_u32;
        for i in 1..=540 {
            let now = release + Duration::from_secs_f64(i as f64 * dt);
            if i == 10 {
                scene.pointer = goal;
                scene.input(Event::Move(goal.0, goal.1), 0.78, now);
            }
            scene.tick(dt, 0.78, now);
            if let Some(fetch) = &scene.fetch {
                max_bats = max_bats.max(fetch.bats);
            }
            if let Some(ball) = &scene.yarn {
                let (bx, by) = ball.center();
                min_ball_to_ptr = min_ball_to_ptr.min((bx - goal.0).hypot(by - goal.1));
            }
            if scene.fetch.is_none() {
                finished_cleanly = true;
                break;
            }
        }
        assert!(
            max_bats >= 1 && min_ball_to_ptr <= 65.0 && finished_cleanly,
            "cat should kick yarn back to mouse before finishing: bats={max_bats} min_dist={min_ball_to_ptr:.1} finished={finished_cleanly}"
        );
    }

    #[test]
    fn fetch_animation_stays_full_fps_and_smooth_at_high_hz() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 2560,
            height: 1600,
            scale: 1,
            hz: 240,
        };
        let scale = 0.55;
        let start = Instant::now();
        let dt = 1. / 240.;
        let mut scene = Scene::new(
            screen,
            (500., 600.),
            scale,
            motion::Behaviors::default(),
            start,
        );
        let grabbed_at = wiggle_yarn(&mut scene, start, (500., 600.), scale);
        assert!(scene.held && scene.yarn.is_some());
        let base_x = scene.pointer.0;
        let mut now = grabbed_at;
        for i in 1..=24 {
            now = grabbed_at + Duration::from_secs_f64(i as f64 * dt);
            scene.pointer = (base_x + i as f64 * 6.0, 600.);
            scene.input(Event::Move(scene.pointer.0, scene.pointer.1), scale, now);
            scene.tick(dt, scale, now);
        }
        scene.input(Event::Left(false), scale, now);
        assert!(scene.fetch.is_some(), "toss should trigger fetch at 240Hz");

        let mut prev_pos = scene.cat.position(scale as f32);
        let mut max_step = 0.0_f32;
        let mut batted = false;
        let mut finished = false;
        for i in 1..=1440 {
            now += Duration::from_secs_f64(dt);
            scene.tick(dt, scale, now);
            let pos = scene.cat.position(scale as f32);
            let step = (pos.0 - prev_pos.0).hypot(pos.1 - prev_pos.1);
            max_step = max_step.max(step);
            prev_pos = pos;
            if let Some(fetch) = &scene.fetch {
                assert_eq!(
                    scene.cat.fps(240, false),
                    240,
                    "fetch must stay locked at full 240Hz (frame {i})"
                );
                if fetch.bats > 0 {
                    batted = true;
                }
                if scene.cat.layers.strike_progress().is_some() {
                    assert!(
                        !scene.cat.fetch_pouncing(),
                        "strike and ball_pounce must never overlap (frame {i})"
                    );
                }
            } else {
                finished = true;
                break;
            }
        }
        assert!(
            max_step < 14.0,
            "240Hz fetch displaced cat too sharply in one frame: max_step={max_step:.2}"
        );
        assert!(batted, "cat should bat the ball during 240Hz fetch");
        assert!(finished, "240Hz fetch should deliver and finish cleanly");
    }

    #[test]
    fn fetch_cycles_varied_tricks_and_triggers_rally_perk() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let scale = 0.78;
        let dt = 1. / 60.;
        let start = Instant::now();
        let mut scene = Scene::new(
            screen,
            (300., 350.),
            scale,
            motion::Behaviors::default(),
            start,
        );
        let release = toss_yarn(&mut scene, start, 12.0);
        let mut now = release + Duration::from_millis(240);
        scene.tick(dt, scale, now);

        // 1. 普通皮肤按 9 式轮换（扑拍 / 头顶 / 螃蟹步 / 回旋踢 / 三连垫球 / 驴踢 / 挥爪 / 后空翻 / 兔蹬）。
        let expected = [
            Some(motion::FetchTrick::Pounce),
            Some(motion::FetchTrick::HeadBoop),
            Some(motion::FetchTrick::CrabFeint { side: 1.0 }),
            Some(motion::FetchTrick::SpinKick { dir: 1.0 }),
            Some(motion::FetchTrick::JuggleTap),
            Some(motion::FetchTrick::BackHeel { side: 1.0 }),
            None,
            Some(motion::FetchTrick::BackflipKick),
            Some(motion::FetchTrick::BunnyKick { side: 1.0 }),
        ];
        for (slot, want) in expected.iter().enumerate() {
            if let Some(fetch) = &mut scene.fetch {
                fetch.pending_bat = None;
                fetch.pending_taps = [None; 2];
                fetch.finish_at = None;
                fetch.cooldown_until = now + Duration::from_secs(2);
            }
            for _ in 0..50 {
                now += Duration::from_secs_f64(dt);
                scene.tick(dt, scale, now);
                if !scene.cat.fetch_busy() {
                    break;
                }
            }
            let (cx, cy) = scene.cat.position(scale as f32);
            let (bx, by) = (cx as f64 + 12.0, cy as f64);
            scene.pointer = (bx + 420.0, by);
            scene.yarn = Some(Yarn::new(bx, by, scale, 1400., 900.));
            if let Some(ball) = &mut scene.yarn {
                ball.release(now);
                ball.extend(now, 3.0);
            }
            if let Some(fetch) = &mut scene.fetch {
                fetch.bats = slot as u32;
                fetch.bag_xiaohei = false;
                fetch.trick_bag = vec![slot as u8];
                fetch.forced_sign = Some(1.0);
                fetch.pending_bat = None;
                fetch.pending_taps = [None; 2];
                fetch.finish_at = None;
                fetch.cooldown_until = now;
            }
            scene.cat.chase_ball(
                bx as f32,
                by as f32,
                now.saturating_duration_since(start).as_secs_f64(),
            );
            for _ in 0..70 {
                now += Duration::from_secs_f64(dt);
                scene.tick(dt, scale, now);
                if scene.cat.active_fetch_trick().is_some_and(|t| {
                    !matches!(t, motion::FetchTrick::WallReboundDrift { .. })
                }) || scene.cat.layers.strike_progress().is_some()
                {
                    break;
                }
            }
            if let Some(want_trick) = want {
                assert_eq!(
                    scene.cat.active_fetch_trick(),
                    Some(*want_trick),
                    "bat slot {slot} should trigger {want_trick:?}"
                );
                assert!(
                    scene.cat.layers.strike_progress().is_none(),
                    "bat slot {slot} ({want_trick:?}) must not overlap single-paw strike"
                );
                if *want_trick == motion::FetchTrick::JuggleTap {
                    assert!(
                        scene.fetch.as_ref().unwrap().pending_taps[0].is_some()
                            && scene.fetch.as_ref().unwrap().pending_taps[1].is_some(),
                        "JuggleTap should schedule two intermediate ball taps"
                    );
                }
            } else {
                assert!(
                    scene.cat.layers.strike_progress().is_some(),
                    "bat slot {slot} should trigger single-paw swipe"
                );
            }
        }

        // 2. 青耳小黑模式下 slot 1 触发 TailWhip，slot 2 触发 HeixiuAssist，slot 7 触发 HeixiuDoubleTeam。
        scene.cat.set_xiaohei(true);
        for (slot, want_trick, need_tap1, need_tap2) in [
            (1_u32, motion::FetchTrick::TailWhip { side: 1.0 }, false, false),
            (2_u32, motion::FetchTrick::HeixiuAssist, true, false),
            (7_u32, motion::FetchTrick::HeixiuDoubleTeam, true, true),
        ] {
            if let Some(fetch) = &mut scene.fetch {
                fetch.pending_bat = None;
                fetch.pending_taps = [None; 2];
                fetch.finish_at = None;
                fetch.cooldown_until = now + Duration::from_secs(2);
            }
            for _ in 0..50 {
                now += Duration::from_secs_f64(dt);
                scene.tick(dt, scale, now);
                if !scene.cat.fetch_busy() {
                    break;
                }
            }
            let (cx, cy) = scene.cat.position(scale as f32);
            let (bx, by) = (cx as f64 + 12.0, cy as f64);
            scene.pointer = (bx + 420.0, by);
            scene.yarn = Some(Yarn::new(bx, by, scale, 1400., 900.));
            if let Some(ball) = &mut scene.yarn {
                ball.release(now);
                ball.extend(now, 3.0);
            }
            if let Some(fetch) = &mut scene.fetch {
                fetch.bats = slot;
                fetch.bag_xiaohei = true;
                fetch.trick_bag = vec![slot as u8];
                fetch.forced_sign = Some(1.0);
                fetch.pending_bat = None;
                fetch.pending_taps = [None; 2];
                fetch.finish_at = None;
                fetch.cooldown_until = now;
            }
            for _ in 0..45 {
                now += Duration::from_secs_f64(dt);
                scene.tick(dt, scale, now);
                if scene.cat.active_fetch_trick() == Some(want_trick) {
                    break;
                }
            }
            assert_eq!(
                scene.cat.active_fetch_trick(),
                Some(want_trick),
                "xiaohei slot {slot} should trigger {want_trick:?}"
            );
            let taps = scene.fetch.as_ref().unwrap().pending_taps;
            assert!(
                (!need_tap1 || taps[0].is_some()) && (!need_tap2 || taps[1].is_some()),
                "{want_trick:?} should schedule expected intermediate heixiu taps"
            );
        }
        // 追球途中触发原著招牌“小黑 ↔ 嘿咻瞬间换位”，小黑直接闪现到远球身边。
        if let Some(fetch) = &mut scene.fetch {
            fetch.pending_bat = None;
            fetch.pending_taps = [None; 2];
            fetch.finish_at = None;
            fetch.cooldown_until = now + Duration::from_secs(2);
        }
        for _ in 0..50 {
            now += Duration::from_secs_f64(dt);
            scene.tick(dt, scale, now);
            if !scene.cat.fetch_busy() {
                break;
            }
        }
        let (cx, cy) = scene.cat.position(scale as f32);
        let target_bx = cx as f64 + 120.0;
        scene.yarn = Some(Yarn::new(target_bx, cy as f64, scale, 1400., 900.));
        if let Some(ball) = &mut scene.yarn {
            ball.release(now);
            ball.extend(now, 3.0);
        }
        let mut saw_heixiu_swap = false;
        let mut teleported_near_ball = false;
        scene.cat.heixiu_swap_force = true;
        for _ in 0..45 {
            now += Duration::from_secs_f64(dt);
            scene.tick(dt, scale, now);
            if scene.cat.heixiu_swap_active() {
                saw_heixiu_swap = true;
            }
            let (nx, ny) = scene.cat.position(scale as f32);
            if saw_heixiu_swap && (nx as f64 - target_bx).hypot(ny as f64 - cy as f64) < 60.0 {
                teleported_near_ball = true;
                break;
            }
        }
        assert!(
            saw_heixiu_swap && teleported_near_ball,
            "xiaohei chase should trigger spatial swap beside distant ball: saw={saw_heixiu_swap} near={teleported_near_ball}"
        );

        // 3. 高速撞墙反弹触发 WallReboundDrift（急刹甩尾）。
        let (cx, cy) = scene.cat.position(scale as f32);
        scene.yarn = Some(Yarn::new(1370.0, cy as f64, scale, 1400., 900.));
        if let Some(ball) = &mut scene.yarn {
            ball.bat(700.0, 0.0, now, 3.0);
        }
        if let Some(fetch) = &mut scene.fetch {
            fetch.pending_bat = None;
            fetch.pending_taps = [None; 2];
            fetch.finish_at = None;
            fetch.cooldown_until = now + Duration::from_secs(2);
        }
        let mut saw_drift = false;
        for _ in 0..40 {
            now += Duration::from_secs_f64(dt);
            scene.tick(dt, scale, now);
            if matches!(
                scene.cat.active_fetch_trick(),
                Some(motion::FetchTrick::WallReboundDrift { .. })
            ) {
                saw_drift = true;
                break;
            }
        }
        assert!(
            saw_drift,
            "high-speed wall bounce during chase should trigger WallReboundDrift (cx={cx:.1})"
        );
        for _ in 0..35 {
            now += Duration::from_secs_f64(dt);
            scene.tick(dt, scale, now);
        }

        // 4. 玩家迎球回踢随机触发 RallyPerk 与 WatchZip，且不取消无限追球。
        let mut saw_rally = false;
        let mut saw_watch = false;
        for _ in 0..40 {
            let (cx, cy) = scene.cat.position(scale as f32);
            let (bx, by) = (cx as f64 + 180.0, cy as f64);
            scene.yarn = Some(Yarn::new(bx, by, scale, 1400., 900.));
            if let Some(ball) = &mut scene.yarn {
                ball.release(now);
                ball.extend(now, 3.0);
            }
            if let Some(fetch) = &mut scene.fetch {
                fetch.pending_bat = None;
                fetch.pending_taps = [None; 2];
                fetch.finish_at = None;
                fetch.last_nudge = None;
                fetch.cooldown_until = now + Duration::from_secs(2);
            }
            for _ in 0..35 {
                now += Duration::from_secs_f64(dt);
                scene.tick(dt, scale, now);
                if !scene.cat.fetch_busy() {
                    break;
                }
            }
            let (live_bx, live_by) = scene.yarn.as_ref().unwrap().center();
            scene.pointer = (live_bx + 10.0, live_by);
            scene.input(Event::Move(scene.pointer.0, scene.pointer.1), scale, now);
            assert!(scene.fetch.is_some());
            match scene.cat.active_fetch_trick() {
                Some(motion::FetchTrick::RallyPerk) => saw_rally = true,
                Some(motion::FetchTrick::WatchZip { .. }) => saw_watch = true,
                other => panic!("unexpected kickback reaction: {other:?}"),
            }
            if saw_rally && saw_watch {
                break;
            }
        }
        assert!(
            saw_rally && saw_watch,
            "player kickbacks should randomly cover both RallyPerk and WatchZip: rally={saw_rally} watch={saw_watch}"
        );

        // 5. 洗牌袋验证：一轮 11 招全部不重复出现，且跨袋边界不连出同一招。
        let mut bag_fetch = Fetch {
            started: now,
            last_bat: None,
            pending_bat: None,
            pending_taps: [None; 2],
            trick_bag: Vec::new(),
            bag_xiaohei: true,
            last_trick_slot: None,
            forced_sign: None,
            bats: 0,
            cooldown_until: now,
            finish_at: None,
            last_nudge: None,
            rescue_until: now + Duration::from_millis(600),
            rescue_force: false,
        };
        let round1: Vec<u8> = (0..11).map(|_| bag_fetch.pop_slot(true).0).collect();
        let mut sorted = round1.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..11).collect::<Vec<u8>>());
        let first_round2 = bag_fetch.pop_slot(true).0;
        assert_ne!(
            Some(first_round2),
            round1.last().copied(),
            "refilled bag must not repeat the last trick back-to-back"
        );
    }

    #[test]
    fn quick_toss_and_heixiu_corner_rescue_work() {
        let start = Instant::now();
        let mut now = start;
        let dt = 1. / 60.;
        let scale = 0.55;
        let mut scene = Scene::new(
            Screen {
                x: 0,
                y: 0,
                width: 1400,
                height: 900,
                scale: 1,
                hz: 60,
            },
            (1200., 760.),
            scale,
            motion::Behaviors::default(),
            start,
        );
        scene.cat.set_xiaohei(true);

        // 1. 托盘快捷抛球直接创建毛线球并启动追球。
        scene.input(Event::TossYarn, scale, now);
        assert!(scene.yarn.is_some() && scene.fetch.is_some() && scene.cat.is_fetching());
        scene.cancel_fetch(now, false);
        scene.yarn = None;

        // 2. 双击中键同样快捷抛球。
        scene.input(Event::Middle, scale, now);
        assert!(scene.yarn.is_none());
        now += Duration::from_millis(200);
        scene.input(Event::Middle, scale, now);
        assert!(scene.yarn.is_some() && scene.fetch.is_some());

        // 3. 青耳小黑模式下，死角慢球触发嘿咻救球并向场中顶回。
        let corner_ball = Yarn::new(30.0, 30.0, scale, 1400., 900.);
        scene.yarn = Some(corner_ball);
        if let Some(fetch) = &mut scene.fetch {
            fetch.pending_bat = None;
            fetch.pending_taps = [None; 2];
            fetch.finish_at = None;
            fetch.cooldown_until = now;
            fetch.rescue_until = now;
            fetch.rescue_force = true;
        }
        scene.cat.chase.teleport_to(700.0, 450.0, 30.0, 30.0);
        scene.cat.end_fetch(now.saturating_duration_since(start).as_secs_f64());
        scene.cat.chase_ball(30.0, 30.0, now.saturating_duration_since(start).as_secs_f64());
        scene.tick(dt, scale, now);
        assert_eq!(
            scene.cat.active_fetch_trick(),
            Some(motion::FetchTrick::HeixiuAssist),
            "corner stalled ball in xiaohei mode should trigger HeixiuAssist rescue"
        );
        let vel = scene.fetch.as_ref().unwrap().pending_bat.unwrap().1;
        assert!(vel[0] > 100.0 && vel[1] > 100.0, "rescue impulse should aim inward: {vel:?}");
    }
}
