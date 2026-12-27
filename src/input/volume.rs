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
    /// 默认输出正在播放音频且未静音时为真。
    #[cfg_attr(not(test), allow(dead_code))]
    playing: bool,
}

/// 设备重连、默认输出切换或耳机插拔时重建基线，记录播放状态供听歌踩点互动使用。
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
            let mute = field("Mute:")?.to_owned();
            let playing = field("State:") == Some("RUNNING") && mute == "no";
            return Some(Output {
                id: format!("{index} {default} {port}"),
                volume: field("Volume:")?.to_owned(),
                mute,
                playing,
            });
        }
    }
    None
}

/// 只比较连续两次采样都可用且身份一致的输出。
#[cfg_attr(not(test), allow(dead_code))]
fn changed(previous: &Option<Output>, current: &Option<Output>) -> bool {
    matches!((previous, current), (Some(old), Some(new))
        if old.id == new.id && (old.volume != new.volume || old.mute != new.mute))
}

/// 默认输出切换或端口插拔（耳机/音箱切换）时返回 true。
fn device_changed(previous: &Option<Output>, current: &Option<Output>) -> bool {
    matches!((previous, current), (Some(old), Some(new)) if old.id != new.id)
}

/// 静音状态切换时返回新静音布尔值，供飞机耳/竖耳使用。
fn mute_changed(previous: &Option<Output>, current: &Option<Output>) -> Option<bool> {
    match (previous, current) {
        (Some(old), Some(new)) if old.id == new.id && old.mute != new.mute => {
            Some(new.mute == "yes")
        }
        _ => None,
    }
}

/// 仅音量数值发生变化（排除静音切换，避免静音时弹出喵叫气泡）。
fn volume_changed(previous: &Option<Output>, current: &Option<Output>) -> bool {
    matches!((previous, current), (Some(old), Some(new))
        if old.id == new.id && old.volume != new.volume)
}

async fn snapshot() -> io::Result<Option<Output>> {
    let (name, list) =
        future::try_zip(query(&["get-default-sink"]), query(&["list", "sinks"])).await?;
    Ok(output(name.trim(), &list))
}

/// 判断 `pactl list sink-inputs` 中是否存在未暂停且未静音的活跃音频流。
fn has_active_stream(inputs: &str) -> bool {
    inputs.split("Sink Input #").skip(1).any(|block| {
        let field = |key| {
            block
                .lines()
                .find_map(|s| s.trim().strip_prefix(key))
                .map(str::trim)
        };
        field("Corked:") == Some("no") && field("Mute:") == Some("no")
    })
}

async fn query_playing(sink_unmuted: bool) -> bool {
    if !sink_unmuted {
        return false;
    }
    query(&["list", "sink-inputs"])
        .await
        .is_ok_and(|text| has_active_stream(&text))
}

/// 订阅中包含播放器、麦克风和 pactl 查询自身产生的客户端事件，均须过滤。
fn relevant(line: &str) -> bool {
    line.contains(" on sink #") || line.contains(" on server #")
}

/// 活跃播放流（sink-input）事件仅刷新听歌状态，不误触音量喵叫。
fn is_sink_input_event(line: &str) -> bool {
    line.contains(" on sink-input #")
}

async fn subscribe(sender: &Sender) -> io::Result<()> {
    // 1. 先订阅再采样，启动与重连只建立基线。
    let (_process, stdout) = spawn(&["subscribe"])?;
    let mut lines = BufReader::new(stdout).lines();
    let mut previous = snapshot().await?;
    sender.send(Event::Mute(previous.as_ref().is_some_and(|o| o.mute == "yes")));
    let mut last_playing = query_playing(previous.as_ref().is_some_and(|o| o.mute == "no")).await;
    sender.send(Event::Audio(last_playing));
    while let Some(line) = lines.next().await {
        let line = line?;
        let mut saw_sink = relevant(&line);
        if !saw_sink && !is_sink_input_event(&line) {
            continue;
        }

        // 2. 一个固定时间窗内只查询一次，不因长按音量键而无限推迟动画。
        let mut window = Timer::after(Duration::from_millis(80));
        while let Some(next_line) = future::or(
            async {
                (&mut window).await;
                None
            },
            lines.next(),
        )
        .await
        {
            if relevant(&next_line?) {
                saw_sink = true;
            }
        }
        if saw_sink {
            let current = snapshot().await?;
            if device_changed(&previous, &current) {
                sender.send(Event::AudioDevice);
                if let (Some(old), Some(new)) = (&previous, &current)
                    && old.mute != new.mute
                {
                    sender.send(Event::Mute(new.mute == "yes"));
                }
            }
            if let Some(muted) = mute_changed(&previous, &current) {
                sender.send(Event::Mute(muted));
            }
            if volume_changed(&previous, &current) {
                sender.send(Event::Volume);
            }
            previous = current;
        }
        let cur_playing = query_playing(previous.as_ref().is_some_and(|o| o.mute == "no")).await;
        if cur_playing != last_playing {
            last_playing = cur_playing;
            sender.send(Event::Audio(cur_playing));
        }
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
        assert!(volume_changed(&initial, &change("60%", "30%")));
        assert!(!volume_changed(&initial, &change("Mute: no", "Mute: yes")));
        assert_eq!(mute_changed(&initial, &change("60%", "30%")), None);
        assert_eq!(mute_changed(&initial, &change("Mute: no", "Mute: yes")), Some(true));
        assert_eq!(
            mute_changed(&change("Mute: no", "Mute: yes"), &initial),
            Some(false)
        );
        assert!(!relevant("Event 'change' on sink-input #42"));
        assert!(relevant("Event 'change' on sink #42"));
        assert!(!initial.as_ref().unwrap().playing);
        assert!(change("IDLE", "RUNNING").as_ref().unwrap().playing);
        assert!(
            !output(
                "audio",
                &list
                    .replace("IDLE", "RUNNING")
                    .replace("Mute: no", "Mute: yes")
            )
            .as_ref()
            .unwrap()
            .playing
        );
    }

    #[test]
    fn active_stream_requires_uncorked_and_unmuted_sink_input() {
        let paused = "Sink Input #1\n\tCorked: yes\n\tMute: no\n";
        let muted = "Sink Input #2\n\tCorked: no\n\tMute: yes\n";
        let active = "Sink Input #3\n\tCorked: no\n\tMute: no\n";
        assert!(!has_active_stream(""));
        assert!(!has_active_stream(paused));
        assert!(!has_active_stream(muted));
        assert!(has_active_stream(&format!("{paused}{muted}{active}")));
        assert!(is_sink_input_event("Event 'change' on sink-input #42"));
        assert!(!is_sink_input_event("Event 'change' on sink #42"));
    }

    #[test]
    fn device_changed_detects_sink_or_port_switch_only() {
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
        let headphones = output("audio", &list.replace("speaker", "headphones"));
        let usb = output("usb", list);
        let louder = output("audio", &list.replace("60%", "80%"));
        let muted = output("audio", &list.replace("Mute: no", "Mute: yes"));
        assert!(!device_changed(&None, &initial));
        assert!(!device_changed(&initial, &louder));
        assert!(!device_changed(&initial, &muted));
        assert!(device_changed(&initial, &headphones));
        assert!(device_changed(&initial, &usb));
    }
}
