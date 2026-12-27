use crate::{Event, Sender};
use evdev::{
    AbsoluteAxisCode as Abs, Device, EventSummary, InputEvent, KeyCode as Key,
    RelativeAxisCode as Rel,
};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify;
use rustix::io::Errno;
use std::fs::{self, File};
use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

struct InputDevice {
    path: PathBuf,
    device: Device,
    is_mouse: bool,
    is_keyboard: bool,
    left: bool,
}

/// 只读打开鼠标/触控板或键盘设备；键盘仅用于感知敲击节奏，不读取或保存任何键码。
fn open_device(path: &Path) -> Option<(Device, bool, bool)> {
    let device = Device::from_fd(File::open(path).ok()?.into()).ok()?;
    let keys = device.supported_keys()?;
    let buttons = [Key::BTN_LEFT, Key::BTN_RIGHT, Key::BTN_MIDDLE]
        .iter()
        .any(|&k| keys.contains(k));
    let motion = device
        .supported_relative_axes()
        .is_some_and(|axes| axes.contains(Rel::REL_X))
        || device
            .supported_absolute_axes()
            .is_some_and(|axes| axes.contains(Abs::ABS_X) || axes.contains(Abs::ABS_MT_POSITION_X));
    let is_mouse = buttons && motion;
    let is_keyboard =
        keys.contains(Key::KEY_A) && keys.contains(Key::KEY_SPACE) && keys.contains(Key::KEY_ENTER);
    if !is_mouse && !is_keyboard {
        return None;
    }
    device.set_nonblocking(true).ok()?;
    Some((device, is_mouse, is_keyboard))
}

/// 保留仍在线的设备，新增节点或 udev 授权后重新探测。
fn scan(devices: &mut Vec<InputDevice>) -> io::Result<()> {
    for file in fs::read_dir("/dev/input")?.flatten() {
        if !file.file_name().as_encoded_bytes().starts_with(b"event") {
            continue;
        }
        let path = file.path();
        if !devices.iter().any(|d| d.path == path)
            && let Some((device, is_mouse, is_keyboard)) = open_device(&path)
        {
            devices.push(InputDevice {
                path,
                device,
                is_mouse,
                is_keyboard,
                left: false,
            });
        }
    }
    Ok(())
}

/// 仅转发三个鼠标键和普通滚轮刻度，避免高精度滚轮重复计数。
fn translate(event: InputEvent) -> Option<Event> {
    match event.destructure() {
        EventSummary::Key(_, Key::BTN_LEFT, value @ (0 | 1)) => Some(Event::Left(value == 1)),
        EventSummary::Key(_, Key::BTN_RIGHT, 1) => Some(Event::Right),
        EventSummary::Key(_, Key::BTN_MIDDLE, 1) => Some(Event::Middle),
        EventSummary::RelativeAxis(_, Rel::REL_HWHEEL, value) => Some(Event::Wheel(value, 0)),
        EventSummary::RelativeAxis(_, Rel::REL_WHEEL, value) => Some(Event::Wheel(0, value)),
        _ => None,
    }
}

/// 仅在常规键盘按键按下瞬间发出无键码节奏脉冲，跳过抬起、长按重复与鼠标按键。
fn translate_key(event: InputEvent) -> Option<Event> {
    match event.destructure() {
        EventSummary::Key(_, code, 1) if (1..249).contains(&code.code()) => Some(Event::KeyTap),
        _ => None,
    }
}

/// 合并同一会话内多个设备的左键状态，避免重复按下或提前松手。
fn read_events(dev: &mut InputDevice, pressed: &mut usize, sender: &Sender) -> io::Result<()> {
    for raw in dev.device.fetch_events()? {
        if dev.is_mouse
            && let Some(event) = translate(raw)
        {
            if let Event::Left(down) = event {
                if dev.left == down {
                    continue;
                }
                dev.left = down;
                let was_pressed = *pressed > 0;
                if down {
                    *pressed += 1;
                } else {
                    *pressed -= 1;
                }
                if was_pressed == (*pressed > 0) {
                    continue;
                }
            }
            sender.send(event);
        } else if dev.is_keyboard
            && let Some(event) = translate_key(raw)
        {
            sender.send(event);
        }
    }
    Ok(())
}

/// 设备、热插拔和退出共用一次阻塞等待，静止时无需定时扫描。
pub(super) fn listen(stop: UnixStream, sender: Sender) -> io::Result<()> {
    let watch = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)?;
    inotify::add_watch(
        &watch,
        "/dev/input",
        inotify::WatchFlags::CREATE | inotify::WatchFlags::ATTRIB | inotify::WatchFlags::MOVED_TO,
    )?;
    let mut devices = Vec::new();
    scan(&mut devices)?;
    if !devices.iter().any(|d| d.is_mouse) {
        eprintln!("catcursor: 暂无可读鼠标，按键和滚轮动画不可用，请检查 70-catcursor-input.rules");
    }

    let mut pressed = 0usize;
    let mut ready = Vec::new();
    loop {
        // 1. 先记录就绪状态，再释放描述符借用以便更新设备列表。
        let mut fds = Vec::with_capacity(devices.len() + 2);
        fds.push(PollFd::new(&stop, PollFlags::IN));
        fds.push(PollFd::new(&watch, PollFlags::IN));
        fds.extend(devices.iter().map(|d| PollFd::new(&d.device, PollFlags::IN)));
        match poll(&mut fds, None) {
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        if !fds[0].revents().is_empty() {
            return Ok(());
        }
        let mut rescan = !fds[1].revents().is_empty();
        if rescan {
            rustix::io::read(&watch, &mut [0u8; 4096])?;
        }
        ready.clear();
        ready.extend(fds[2..].iter().map(PollFd::revents));

        // 2. 多个鼠标同时按住时，仅最后一个设备松手或拔出才结束拖动。
        for (i, flags) in ready.iter().enumerate().rev() {
            if flags.is_empty() {
                continue;
            }
            if *flags == PollFlags::IN {
                match read_events(&mut devices[i], &mut pressed, &sender) {
                    Ok(()) => continue,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
                    Err(_) => {}
                }
            }
            if devices.swap_remove(i).left {
                pressed -= 1;
                if pressed == 0 {
                    sender.send(Event::Left(false));
                }
            }
            rescan = true;
        }
        if rescan {
            scan(&mut devices)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::{KeyEvent, RelativeAxisEvent};

    #[test]
    fn only_mouse_buttons_and_wheel_steps_reach_animation() {
        let key = |code, value| translate(KeyEvent::new(code, value).into());
        let axis = |code, value| translate(RelativeAxisEvent::new(code, value).into());
        assert!(matches!(key(Key::BTN_LEFT, 1), Some(Event::Left(true))));
        assert!(matches!(key(Key::BTN_LEFT, 0), Some(Event::Left(false))));
        assert!(matches!(key(Key::BTN_RIGHT, 1), Some(Event::Right)));
        assert!(matches!(key(Key::BTN_MIDDLE, 1), Some(Event::Middle)));
        assert!(matches!(axis(Rel::REL_HWHEEL, 2), Some(Event::Wheel(2, 0))));
        assert!(matches!(
            axis(Rel::REL_WHEEL, -1),
            Some(Event::Wheel(0, -1))
        ));
        assert!(key(Key::KEY_A, 1).is_none());
        assert!(key(Key::BTN_LEFT, 2).is_none());
        assert!(axis(Rel::REL_X, 1).is_none());
        assert!(axis(Rel::REL_WHEEL_HI_RES, 120).is_none());
    }

    #[test]
    fn translate_key_only_emits_cadence_on_key_down() {
        let key = |code, value| translate_key(KeyEvent::new(code, value).into());
        assert!(matches!(key(Key::KEY_A, 1), Some(Event::KeyTap)));
        assert!(matches!(key(Key::KEY_SPACE, 1), Some(Event::KeyTap)));
        assert!(key(Key::KEY_A, 0).is_none());
        assert!(key(Key::KEY_A, 2).is_none());
        assert!(key(Key::BTN_LEFT, 1).is_none());
    }
}
