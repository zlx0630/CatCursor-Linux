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
mod pet;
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
    /// 默认音频输出是否处于静音状态。
    Mute(bool),
    /// 键盘按键按下节奏脉冲（不包含任何键码或文本）。
    KeyTap,
    /// 剪贴板发生变更通知（不读取剪贴板内容）。
    Clipboard,
    /// 桌面通知到达事件（不读取通知标题或正文）。
    Notify,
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

/// 松手后主动追球的状态，保留真实指针用于判断取消和回拍方向。
struct Fetch {
    /// 松手后的基准指针位置，单位为本屏逻辑像素。
    /// 宽限期内随甩动惯性更新，之后超出阈值则取消追球。
    origin: (f64, f64),
    /// 本次追球开始的单调时刻。
    started: Instant,
    /// 待生效的拍球动作：触发时刻、地面速度冲量、拍球后球寿命（秒）。
    pending_bat: Option<(Instant, [f64; 2], f64)>,
    /// 本次追球已经完成的拍球次数。
    bats: u8,
    /// 下一次允许起爪拍球的最早时刻。
    cooldown_until: Instant,
    /// 结束追球并交回真实指针追踪的时刻。
    finish_at: Option<Instant>,
    /// 上一次鼠标主动迎球回传的时刻（用于人猫连拍接力防抖）。
    last_nudge: Option<Instant>,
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
    yarn: Option<Yarn>,
    /// 追逐松手后毛线球的状态，独立于拖拽。
    fetch: Option<Fetch>,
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
            yarn: None,
            fetch: None,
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

    /// 推进追球、靠近拍球及自动收尾，不影响真实黑点指针的位置。
    /// @param scale 当前猫咪缩放比例
    /// @param now 当前单调时刻
    fn step_fetch(&mut self, scale: f64, now: Instant) {
        if self.fetch.is_none() {
            return;
        }
        // 1. 开关关闭、转晕或毛线球已消失时立即退出追球。
        if !self.cat.behaviors.fetch || self.cat.clip == Clip::Spin || self.yarn.is_none() {
            self.cancel_fetch(now, true);
            return;
        }
        let elapsed = now
            .saturating_duration_since(self.fetch.as_ref().unwrap().started)
            .as_secs_f64();
        if self
            .fetch
            .as_ref()
            .unwrap()
            .finish_at
            .is_some_and(|t| now >= t)
            || elapsed >= 4.2
        {
            self.cancel_fetch(now, false);
            return;
        }

        // 2. 先兑现到点的挥爪拍击，再更新猫对毛线球当前位置的追赶。
        let (bx, by) = self.yarn.as_ref().unwrap().center();
        if let Some((hit_at, vel, life)) = self.fetch.as_ref().unwrap().pending_bat
            && now >= hit_at
        {
            let ball = self.yarn.as_mut().unwrap();
            ball.bat(vel[0], vel[1], now, life);
            let fetch = self.fetch.as_mut().unwrap();
            fetch.pending_bat = None;
            fetch.bats += 1;
            fetch.cooldown_until = now + Duration::from_millis(450);
            let max_bats = if fetch.last_nudge.is_some() { 4 } else { 2 };
            if fetch.bats >= max_bats {
                fetch.finish_at = Some(now + Duration::from_millis(380));
            }
        }
        self.cat.chase_ball(
            bx as f32,
            by as f32,
            now.saturating_duration_since(self.start).as_secs_f64(),
        );

        // 3. 追到毛线球附近时挥爪回拍，略带角度变化以增加玩耍感。
        let fetch = self.fetch.as_ref().unwrap();
        if fetch.pending_bat.is_some() || fetch.finish_at.is_some() || now < fetch.cooldown_until {
            return;
        }
        let body = self.cat.chase.body();
        let bg = (
            bx as f32 / scale as f32,
            by as f32 / (scale as f32 * rig::SIN),
        );
        let dist = (bg.0 - body.0).hypot(bg.1 - body.1);
        if dist <= 52.0 && !self.cat.chase.dashing() {
            let bats = fetch.bats;
            self.cat.press(if bats.is_multiple_of(2) {
                Clip::Left
            } else {
                Clip::Right
            });
            let px = self.pointer.0 as f32 / scale as f32;
            let py = self.pointer.1 as f32 / (scale as f32 * rig::SIN);
            let (dx, dz) = (px - bg.0, py - bg.1);
            let ptr_dist = dx.hypot(dz);
            let (vel, life) = if ptr_dist <= 45.0 {
                let (sin, cos) = self.cat.chase.yaw.sin_cos();
                ([sin as f64 * 320.0, cos as f64 * 320.0], 0.9)
            } else {
                let base_angle = dz.atan2(dx) as f64;
                let offset = if bats == 0 {
                    if dx >= 0.0 { 0.3 } else { -0.3 }
                } else {
                    0.0
                };
                let (min_s, max_s) = if bats == 0 {
                    (460.0, 760.0)
                } else {
                    (340.0, 580.0)
                };
                let speed = (ptr_dist as f64 * 2.2).clamp(min_s, max_s);
                let angle = base_angle + offset;
                let life = if bats == 0 { 2.1 } else { 1.4 };
                ([angle.cos() * speed, angle.sin() * speed], life)
            };
            let fetch = self.fetch.as_mut().unwrap();
            fetch.pending_bat = Some((now + Duration::from_millis(140), vel, life));
        }
    }

    /// 先按事件发生的位置更新按键和拖拽状态，再由绘制时钟消费最新状态。
    fn input(&mut self, event: Event, scale: f64, now: Instant) {
        let (x, y) = self.pointer;
        let sample = now.saturating_duration_since(self.start).as_secs_f64();
        match event {
            Event::Move(..) => {
                self.cursor.moved(x, y, sample);
                // 宽限期内吸收甩球后的手部惯性；猫已拍过球后把光标迎到球边可主动拨球连拍。
                let mut cancel_fetch = false;
                let mut nudge_meow = false;
                if let Some(fetch) = &mut self.fetch {
                    if now.saturating_duration_since(fetch.started) < Duration::from_millis(220) {
                        fetch.origin = (x, y);
                    } else if fetch.bats >= 1
                        && fetch.bats < 4
                        && fetch
                            .last_nudge
                            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(280))
                        && let Some(ball) = &mut self.yarn
                    {
                        let (bx, by) = ball.center();
                        if (x - bx).hypot(y - by) <= (44.0 * scale).max(28.0) {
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
                            fetch.origin = (x, y);
                            fetch.started = now;
                            fetch.pending_bat = None;
                            fetch.finish_at = None;
                            fetch.last_nudge = Some(now);
                            fetch.cooldown_until = now + Duration::from_millis(240);
                            nudge_meow = fetch.bats >= 2;
                        } else if (x - fetch.origin.0).hypot(y - fetch.origin.1) > 45.0 {
                            cancel_fetch = true;
                        }
                    } else if (x - fetch.origin.0).hypot(y - fetch.origin.1) > 45.0 {
                        cancel_fetch = true;
                    }
                }
                if cancel_fetch {
                    self.cancel_fetch(now, true);
                }
                if nudge_meow {
                    self.cat.meow();
                }
                let sleeping = matches!(self.cat.clip, Clip::Sleep | Clip::LieDown | Clip::Sit);
                self.cat
                    .moved(x as f32, y as f32, self.origin.is_some(), sample);
                if !self.held
                    && self.cat.clip != Clip::Spin
                    && let Some((u, v)) = self.origin
                    && (x - u).hypot(y - v) >= 3.
                {
                    self.held = true;
                    let ball = Yarn::new(
                        x,
                        y,
                        scale,
                        self.screen.width.into(),
                        self.screen.height.into(),
                    );
                    let (height, dy) = ball.grab(scale);
                    self.cat.grab(height, dy);
                    self.yarn = Some(ball);
                    self.next = now;
                }
                if sleeping && !matches!(self.cat.clip, Clip::Sleep | Clip::LieDown | Clip::Sit) {
                    self.next = now
                }
                return;
            }
            Event::Left(true) if self.cat.clip != Clip::Spin => {
                if self.fetch.is_some() {
                    self.cancel_fetch(now, true);
                }
                self.origin = Some((x, y));
                self.cursor.set_pressed(true);
                self.cursor.pulse_click();
                self.cat.press(Clip::Left);
            }
            Event::Left(false) => {
                self.origin = None;
                self.cursor.set_pressed(false);
                let was_held = self.held;
                self.held = false;
                if was_held && let Some(yarn) = &mut self.yarn {
                    yarn.release(now);
                    if self.cat.behaviors.fetch
                        && self.cat.clip != Clip::Spin
                        && yarn.launch_fetch(now, 3.4)
                    {
                        let (bx, by) = yarn.center();
                        self.fetch = Some(Fetch {
                            origin: (x, y),
                            started: now,
                            pending_bat: None,
                            bats: 0,
                            cooldown_until: now + Duration::from_millis(160),
                            finish_at: None,
                            last_nudge: None,
                        });
                        self.cat.chase_ball(bx as f32, by as f32, sample);
                    }
                }
            }
            Event::Right if !self.held => {
                if self.fetch.is_some() {
                    self.cancel_fetch(now, true);
                }
                self.cursor.pulse_click();
                self.cat.press(Clip::Right);
            }
            Event::Middle if !self.held => {
                if self.fetch.is_some() {
                    self.cancel_fetch(now, true);
                }
                self.cursor.pulse_click();
                self.cat.press(Clip::Both);
            }
            Event::Wheel(dx, dy) if !self.held => {
                if self.fetch.is_some() {
                    self.cancel_fetch(now, true);
                }
                self.cat.scroll(dx, dy);
            }
            Event::Volume if !self.held => self.cat.meow(),
            Event::Audio(playing) => self.cat.set_audio_playing(playing),
            Event::Mute(muted) => self.cat.set_muted(muted, false),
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
                if !config.behaviors.fetch && self.fetch.is_some() {
                    self.cancel_fetch(now, true);
                }
            }
            _ => {}
        }
        self.next = now;
    }

    /// 推进一帧追球、猫咪姿态和毛线球物理，方便无头单元测试直接复用。
    /// @param dt 本帧间隔（秒）
    /// @param scale 猫的缩放比例
    /// @param now 当前单调时刻
    /// @return 本帧求解后的猫咪姿态
    fn tick(&mut self, dt: f64, scale: f64, now: Instant) -> rig::Pose {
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
        if let Some(ball) = &mut self.yarn {
            if self.held {
                ball.carry(
                    self.pointer.0,
                    self.pointer.1,
                    self.cat.layers.grip,
                    self.cat.layers.yaw,
                    dt,
                );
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
            let fps = if self.cursor.animating() {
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
        for i in [12., 13.] {
            scene.pointer = (i, 10.);
            scene.input(Event::Move(i, 10.), 0.78, now);
            assert_eq!(scene.held, i == 13.);
        }
        scene.input(Event::Left(false), 0.78, now);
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

    /// 模拟抓取并甩出毛线球，返回松手时刻。
    /// @param scene 测试场景
    /// @param start 起始时刻
    /// @param step_px 每帧向右拖动的逻辑像素
    /// @return 松手时的单调时刻
    fn toss_yarn(scene: &mut Scene, start: Instant, step_px: f64) -> Instant {
        let dt = 1. / 60.;
        scene.pointer = (300., 350.);
        scene.input(Event::Left(true), 0.78, start);
        let mut now = start;
        for i in 1..=18 {
            now = start + Duration::from_secs_f64(i as f64 * dt);
            scene.pointer = (300. + i as f64 * step_px, 350.);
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
        for (behaviors, step_px) in [
            (motion::Behaviors::default(), 2.0),
            (
                motion::Behaviors {
                    fetch: false,
                    ..motion::Behaviors::default()
                },
                12.0,
            ),
        ] {
            let start = Instant::now();
            let mut scene = Scene::new(screen, (300., 350.), 0.78, behaviors, start);
            let release = toss_yarn(&mut scene, start, step_px);
            assert!(scene.fetch.is_none());
            assert!(scene.yarn.is_some());
            scene.tick(dt, 0.78, release + Duration::from_millis(950));
            assert!(scene.yarn.is_none());
        }
    }

    #[test]
    fn move_click_or_toggle_cancels_fetch_and_fades_ball() {
        let screen = Screen {
            x: 0,
            y: 0,
            width: 1400,
            height: 900,
            scale: 1,
            hz: 60,
        };
        let dt = 1. / 60.;
        for action in ["move", "click", "toggle"] {
            let start = Instant::now();
            let mut scene = Scene::new(
                screen,
                (300., 350.),
                0.78,
                motion::Behaviors::default(),
                start,
            );
            let release = toss_yarn(&mut scene, start, 12.0);
            assert!(scene.fetch.is_some());
            let cancel_at = release + Duration::from_millis(260);
            scene.tick(dt, 0.78, cancel_at);
            match action {
                "move" => {
                    scene.pointer = (scene.pointer.0 + 80.0, scene.pointer.1);
                    scene.input(
                        Event::Move(scene.pointer.0, scene.pointer.1),
                        0.78,
                        cancel_at,
                    );
                }
                "click" => {
                    scene.input(Event::Left(true), 0.78, cancel_at);
                }
                _ => {
                    let cfg = Settings {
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
                    };
                    scene.input(Event::Configure(cfg), 0.78, cancel_at);
                }
            }
            assert!(scene.fetch.is_none(), "{action} should cancel fetch");
            assert!(scene.yarn.is_some(), "{action} should fade rather than pop");
            scene.tick(dt, 0.78, cancel_at + Duration::from_millis(550));
            assert!(scene.yarn.is_none(), "{action} ball should finish fading");
        }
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
}
