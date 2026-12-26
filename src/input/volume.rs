//! 只监听默认输出的音量和静音变化，不读取键盘或音频内容。

use crate::{Event, Sender};
use async_io::{Async, Timer};
use futures_lite::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use futures_lite::{StreamExt, future};
use std::io;
use std::os::unix::net::UnixStream;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

/// 订阅和查询都由工作线程持有，退出、超时或断线时回收仍在运行的子进程。
struct Pactl(Child);

impl Drop for Pactl {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(args: &[&str]) -> io::Result<(Pactl, Async<ChildStdout>)> {
    let mut child = Pactl(
        Command::new("pactl")
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let stdout = Async::new(child.0.stdout.take().unwrap())?;
    Ok((child, stdout))
}

/// 服务离线时限制查询时间，避免音量监听和退出流程等待 pactl 的连接超时。
async fn query(args: &[&str]) -> io::Result<String> {
    let (mut child, mut stdout) = spawn(args)?;
    let mut text = String::new();
    future::or(
        async {
            stdout.read_to_string(&mut text).await?;
            loop {
                if let Some(status) = child.0.try_wait()? {
                    return if status.success() {
                        Ok(text)
                    } else {
                        Err(io::Error::other(format!("pactl {}: {status}", args[0])))
                    };
                }
                Timer::after(Duration::from_millis(2)).await;
            }
        },
        async {
            Timer::after(Duration::from_secs(2)).await;
            Err(io::ErrorKind::TimedOut.into())
        },
    )
    .await
}

struct Output {
    id: String,
    volume: String,
    mute: String,
}

/// 设备重连、默认输出切换或耳机插拔时重建基线，忽略播放状态与描述信息。
fn output(default: &str, sinks: &str) -> Option<Output> {
    for block in sinks.split("Sink #").skip(1) {
        let field = |key| {
            block
                .lines()
                .find_map(|s| s.trim().strip_prefix(key))
                .map(str::trim)
        };
        if field("Name:") == Some(default) {
            let index = block.lines().next()?;
            let port = field("Active Port:").unwrap_or_default();
            return Some(Output {
                id: format!("{index} {default} {port}"),
                volume: field("Volume:")?.to_owned(),
                mute: field("Mute:")?.to_owned(),
            });
        }
    }
    None
}

/// 只比较连续两次采样都可用且身份一致的输出。
fn changed(previous: &Option<Output>, current: &Option<Output>) -> bool {
    matches!((previous, current), (Some(old), Some(new))
        if old.id == new.id && (old.volume != new.volume || old.mute != new.mute))
}

async fn snapshot() -> io::Result<Option<Output>> {
    let (name, list) =
        future::try_zip(query(&["get-default-sink"]), query(&["list", "sinks"])).await?;
    Ok(output(name.trim(), &list))
}

/// 订阅中包含播放器、麦克风和 pactl 查询自身产生的客户端事件，均须过滤。
fn relevant(line: &str) -> bool {
    line.contains(" on sink #") || line.contains(" on server #")
}

async fn subscribe(sender: &Sender) -> io::Result<()> {
    // 1. 先订阅再采样，启动与重连只建立基线。
    let (_process, stdout) = spawn(&["subscribe"])?;
    let mut lines = BufReader::new(stdout).lines();
    let mut previous = snapshot().await?;
    while let Some(line) = lines.next().await {
        if !relevant(&line?) {
            continue;
        }

        // 2. 一个固定时间窗内只查询一次，不因长按音量键而无限推迟动画。
        let mut window = Timer::after(Duration::from_millis(80));
        while let Some(line) = future::or(
            async {
                (&mut window).await;
                None
            },
            lines.next(),
        )
        .await
        {
            line?;
        }
        let current = snapshot().await?;
        if changed(&previous, &current) {
            sender.send(Event::Volume);
        }
        previous = current;
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

/// 无 pactl 时只停用音量动画，服务短暂离线则延迟重连，退出信号可打断所有等待。
pub(super) async fn listen(stop: UnixStream, sender: Sender) -> io::Result<()> {
    let stop = Async::new(stop)?;
    future::or(stop.readable(), async {
        let mut warned = false;
        while let Err(err) = subscribe(&sender).await {
            if err.kind() == io::ErrorKind::NotFound {
                eprintln!("catcursor: 未找到 pactl，音量动画不可用");
                break;
            }
            if !warned {
                eprintln!("catcursor: 音量订阅中断，稍后重试: {err}");
                warned = true;
            }
            Timer::after(Duration::from_secs(5)).await;
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_only_same_default_output_and_port() {
        let list = "Sink #1
 Name: usb
 Mute: yes
 Volume: 10%
Sink #2
 Name: audio
 State: IDLE
 Mute: no
 Volume: 60%
 Active Port: speaker";
        let initial = output("audio", list);
        let change = |from: &str, to: &str| output("audio", &list.replace(from, to));
        assert!(!changed(&None, &initial));
        assert!(!changed(&initial, &output("usb", list)));
        assert!(!changed(&initial, &change("IDLE", "RUNNING")));
        assert!(!changed(&initial, &change("10%", "30%")));
        assert!(!changed(
            &initial,
            &change(
                "60%\n Active Port: speaker",
                "50%\n Active Port: headphones"
            )
        ));
        assert!(changed(&initial, &change("60%", "30%")));
        assert!(changed(&initial, &change("Mute: no", "Mute: yes")));
        assert!(!relevant("Event 'change' on sink-input #42"));
        assert!(relevant("Event 'change' on sink #42"));
    }
}
