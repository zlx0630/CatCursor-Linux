//! CatCursor 桌面主循环：输入按序处理，动画按屏幕刷新率调度。
mod chase;
mod display;
mod gait;
mod gesture;
mod input;
mod layers;
mod motion;
mod paint;
mod rig;
mod tray;
mod yarn;

use anyhow::{Context, Result};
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

struct Scene {
    screen: Screen,
    cat: Cat,
    renderer: paint::Renderer,
    dot: tiny_skia::Pixmap,
    pointer: (f64, f64),
    laser_pos: Option<(i32, i32)>,
    origin: Option<(f64, f64)>,
    held: bool,
    yarn: Option<Yarn>,
    /// 手势采样与追赶积分共用的单调时钟起点。
    start: Instant,
    last: Instant,
    next: Instant,
}

impl Scene {
    /// 每次只持有当前屏幕的画布。切屏时释放旧图层，避免黑点留在旧屏。
    fn new(s: Screen, p: (f64, f64), scale: f64, now: Instant) -> Self {
        Self {
            screen: s,
            cat: Cat::new(p.0 as f32, p.1 as f32, scale as f32),
            renderer: paint::Renderer::new(s.scale),
            dot: paint::laser(s.scale),
            pointer: p,
            laser_pos: None,
            origin: None,
            held: false,
            yarn: None,
            start: now,
            last: now,
            next: now,
        }
    }

    /// 先按事件发生的位置更新按键和拖拽状态，再由绘制时钟消费最新状态。
    fn input(&mut self, event: Event, scale: f64, now: Instant) {
        let (x, y) = self.pointer;
        match event {
            Event::Move(..) => {
                let sleeping = matches!(self.cat.clip, Clip::Sleep | Clip::LieDown | Clip::Sit);
                self.cat.moved(
                    x as f32,
                    y as f32,
                    self.origin.is_some(),
                    now.saturating_duration_since(self.start).as_secs_f64(),
                );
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
                self.origin = Some((x, y));
                self.cat.press(Clip::Left);
            }
            Event::Left(false) => {
                self.origin = None;
                if self.held
                    && let Some(yarn) = &mut self.yarn
                {
                    yarn.release(now)
                }
                self.held = false;
            }
            Event::Right if !self.held => self.cat.press(Clip::Right),
            Event::Middle if !self.held => self.cat.press(Clip::Both),
            Event::Wheel(dx, dy) if !self.held => self.cat.scroll(dx, dy),
            Event::Volume if !self.held => self.cat.meow(),
            _ => {}
        }
        self.next = now;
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
            let pose = self.cat.advance(
                dt,
                now.duration_since(self.start).as_secs_f64(),
                s.width as f32,
                s.height as f32,
                settings.scale as f32,
                self.held,
            );
            let (cat_x, cat_y) = self.cat.position(settings.scale as f32);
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
                if self.held {
                    ball.carry(x, y, self.cat.layers.grip, self.cat.layers.yaw, dt)
                }
                if ball.step(dt, now) {
                    let (bx, by, image) = ball.draw(s.scale);
                    d.show(Layer::Yarn, s, bx, by, &image)?;
                } else {
                    d.hide(Layer::Yarn)?;
                    self.yarn = None;
                }
            }
            let fps = self.cat.fps(s.hz, settings.low_power);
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
        } else if self.laser_pos != Some(pos) || !d.visible(Layer::Laser) {
            d.show(Layer::Laser, s, pos.0, pos.1, &self.dot)?;
            self.laser_pos = Some(pos);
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
                Some(Event::Move(x, y)) => global = Some((x, y)),
                Some(Event::Left(down)) => left_down = down,
                _ => {}
            }
            let screen = global
                .filter(|_| !settings.paused)
                .and_then(|(x, y)| display.screen(x, y));
            if scene.as_ref().map(|s| s.screen) != screen {
                if let Ok(t) = &mut tray {
                    t.reset();
                }
                for layer in [Layer::Laser, Layer::Yarn, Layer::Cat] {
                    display.hide(layer)?
                }
                scene = screen.map(|s| {
                    let (x, y) = global.unwrap();
                    let pointer = (x - s.x as f64, y - s.y as f64);
                    let mut state = Scene::new(s, pointer, settings.scale, sample);
                    if left_down {
                        state.origin = Some(pointer)
                    }
                    state
                });
            }
            if let (Some(state), Some(event), Some((x, y))) = (&mut scene, event, global) {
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
        input.set_hidden(settings.hide_cursor && replacement);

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

#[cfg(test)]
mod tests {
    use super::*;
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
        let mut scene = Scene::new(screen, (10., 10.), 0.78, now);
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
        let mut scene = Scene::new(screen, (1320., 700.), 0.78, start);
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
        // 3. 星星和螺旋眼随动画出现，起身前保持原位，恢复后再追到新位置。
        let mut dizzy = false;
        for i in 1..=270 {
            let pose = scene
                .cat
                .advance(1. / 60., 1. + i as f64 / 60., 2560., 1600., 0.78, false);
            if scene.cat.clip == Clip::Spin {
                assert_eq!(pos, scene.cat.position(0.78));
                dizzy |= pose.face[2] > 0.9 && pose.face[7] > 0.9 && pose.face[13] > 1.;
            }
            if i == 180 {
                assert_eq!(scene.cat.clip, Clip::Spin);
            }
        }
        assert!(dizzy);
        assert_ne!(scene.cat.clip, Clip::Spin);
        assert!((scene.cat.chase.x - 2000.).hypot(scene.cat.chase.y - 600.) < 35.);
    }
}
