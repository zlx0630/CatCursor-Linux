//! 指针坐标来自合成器，按键和滚轮单独监听，缺少设备权限时仍可跟随。

mod kwin;
mod mouse;
mod power;
mod volume;

use crate::Sender;
use anyhow::Result;
use std::fs;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub struct Input {
    stop: UnixStream,
    workers: Vec<JoinHandle<()>>,
    effect: Arc<AtomicBool>,
    heartbeat: PathBuf,
    refreshed: Option<Instant>,
}

impl Input {
    /// 分别启动指针、音量和设备监听，避免 KWin 或音频服务超时阻塞绘制与按键。
    pub fn new(sender: Sender, wayland: bool, runtime: &Path) -> Result<Self> {
        let (stop, listener) = UnixStream::pair()?;
        let mut input = Self {
            stop,
            workers: Vec::new(),
            effect: Arc::default(),
            heartbeat: runtime.join("catcursor-hide-cursor"),
            refreshed: None,
        };

        if wayland {
            let runtime = runtime.to_owned();
            let effect = input.effect.clone();
            let stop = listener.try_clone()?;
            let sender = sender.clone();
            input
                .workers
                .push(thread::Builder::new().name("kwin".into()).spawn(move || {
                    if let Err(err) =
                        async_io::block_on(kwin::listen(stop, sender, &runtime, &effect))
                    {
                        effect.store(false, Ordering::Relaxed);
                        eprintln!("catcursor: KWin 指针监听停止: {err:#}");
                    }
                })?);
        }

        let volume_stop = listener.try_clone()?;
        let volume_sender = sender.clone();
        input.workers.push(
            thread::Builder::new()
                .name("volume".into())
                .spawn(move || {
                    if let Err(err) = async_io::block_on(volume::listen(volume_stop, volume_sender))
                    {
                        eprintln!("catcursor: 音量监听停止: {err}");
                    }
                })?,
        );

        let power_stop = listener.try_clone()?;
        let power_sender = sender.clone();
        input.workers.push(
            thread::Builder::new()
                .name("power".into())
                .spawn(move || {
                    if let Err(err) = async_io::block_on(power::listen(power_stop, power_sender)) {
                        eprintln!("catcursor: 电源监听停止: {err}");
                    }
                })?,
        );

        input
            .workers
            .push(thread::Builder::new().name("mouse".into()).spawn(move || {
                if let Err(err) = mouse::listen(listener, sender) {
                    eprintln!("catcursor: 鼠标按键监听停止: {err:#}");
                }
            })?);
        Ok(input)
    }

    /// 主循环定期续期，绘制卡死时心跳也会超时，KWin 自动还原箭头。
    pub fn set_hidden(&mut self, hidden: bool) {
        if hidden && self.effect.load(Ordering::Relaxed) {
            if self
                .refreshed
                .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
            {
                return;
            }
            if let Err(err) = fs::write(&self.heartbeat, []) {
                eprintln!("catcursor: 无法更新光标心跳: {err}");
            }
            self.refreshed = Some(Instant::now());
        } else if self.refreshed.take().is_some()
            && let Err(err) = fs::remove_file(&self.heartbeat)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("catcursor: 无法清除光标心跳: {err}");
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.set_hidden(false);
        let _ = self.stop.shutdown(Shutdown::Both);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
