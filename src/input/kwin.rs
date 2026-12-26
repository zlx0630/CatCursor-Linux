use crate::{Event, Sender};
use anyhow::{Result, ensure};
use async_io::{Async, Timer};
use futures_lite::{StreamExt, future};
use std::fs;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zbus::{Connection, Proxy, connection::Builder};

const KWIN: &str = "org.kde.KWin";
const EFFECT: &str = "kwin_effect_catcursor";
const SCRIPT: &str = "catcursor-pointer";
/// 插件每 500 毫秒发送心跳，三次未收到则退回脚本。
const STALE: Duration = Duration::from_millis(1500);

struct Pointer(Sender);

#[zbus::interface(name = "org.catcursor.Pointer")]
impl Pointer {
    /// 脚本以逻辑整数坐标调用，返回空应答供脚本检查应用是否仍在线。
    fn pos(&self, x: i32, y: i32) {
        self.0.send(Event::Move(x.into(), y.into()));
    }

    /// 保留旧版 D-Bus 辅助工具的鼠标按键接口。
    fn button(&self, name: &str, down: bool) {
        let event = match (name, down) {
            ("left", _) => Event::Left(down),
            ("right", true) => Event::Right,
            ("middle", true) => Event::Middle,
            _ => return,
        };
        self.0.send(event);
    }

    fn wheel(&self, dx: i32, dy: i32) {
        self.0.send(Event::Wheel(dx, dy));
    }
}

/// 优先复用已加载的插件，插件缺失时不改动 KWin 的持久配置。
async fn load_effect(bus: &Connection) -> zbus::Result<bool> {
    let effects = Proxy::new(bus, KWIN, "/Effects", "org.kde.kwin.Effects").await?;
    if effects
        .call::<_, _, bool>("isEffectLoaded", &(EFFECT,))
        .await?
    {
        return Ok(true);
    }
    effects.call("loadEffect", &(EFFECT,)).await
}

/// 替换崩溃实例可能遗留的同名脚本，确认 KWin 已实际启动本次脚本。
async fn start_script(
    bus: &Connection,
    scripting: &Proxy<'_>,
    path: &Path,
    name: &str,
) -> Result<()> {
    let source = include_str!("../../kwin/position.js").replace("__BUS__", &format!("\"{name}\""));
    fs::write(path, source)?;
    scripting.call_method("unloadScript", &(SCRIPT,)).await?;
    let id: i32 = scripting
        .call("loadScript", &(path.to_string_lossy().as_ref(), SCRIPT))
        .await?;
    ensure!(id >= 0, "KWin 拒绝加载指针脚本");
    let script = Proxy::new(
        bus,
        KWIN,
        format!("/Scripting/Script{id}"),
        "org.kde.kwin.Script",
    )
    .await?;
    script.call_method("run", &()).await?;
    Ok(())
}

/// 先订阅再加载，避免错过插件首帧。只有持续收到坐标时才允许隐藏系统光标。
pub(super) async fn listen(
    stop: UnixStream,
    sender: Sender,
    runtime: &Path,
    active: &AtomicBool,
) -> Result<()> {
    let stop = Async::new(stop)?;
    let name = format!("org.catcursor.CatCursor.P{}", std::process::id());
    let path = runtime.join("catcursor-pointer.js");
    let bus = Builder::session()?
        .name(name.as_str())?
        .serve_at("/Pointer", Pointer(sender.clone()))?
        .method_timeout(Duration::from_secs(2))
        .build()
        .await?;
    let scripting = Proxy::new(&bus, KWIN, "/Scripting", "org.kde.kwin.Scripting").await?;
    let mut scripted = false;
    let monitor = async {
        // 1. 仅接收 KWin 的坐标信号，插件空闲时每 500 毫秒仍会发送一次。
        let bridge = Proxy::new(&bus, KWIN, "/catcursor", "org.catcursor.PointerBridge").await?;
        let mut signals = bridge.receive_signal("Pos").await?;
        let mut streaming = load_effect(&bus).await.unwrap_or(false);
        let mut deadline = Instant::now() + STALE;
        let mut timeout = Timer::at(deadline);
        loop {
            if !streaming {
                scripted = true;
                start_script(&bus, &scripting, &path, &name).await?;
                eprintln!("catcursor: 使用 KWin 脚本获取指针，保留系统箭头");
            }

            // 2. 连续缺少三次心跳时退回脚本，插件恢复后立即停用脚本。
            let signal = if streaming {
                let Some(signal) = future::or(async { Some(signals.next().await) }, async {
                    (&mut timeout).await;
                    None
                })
                .await
                else {
                    // 仅在计时器到期时续约，避免高回报率鼠标每秒数千次重建计时器。
                    if deadline > Instant::now() {
                        timeout.set_at(deadline);
                        continue;
                    }
                    active.store(false, Ordering::Relaxed);
                    streaming = false;
                    continue;
                };
                signal
            } else {
                signals.next().await
            };
            let Some(signal) = signal else {
                anyhow::bail!("KWin 信号流已断开")
            };
            let (x, y): (f64, f64) = signal.body().deserialize()?;
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            deadline = Instant::now() + STALE;
            if !streaming {
                timeout.set_at(deadline);
                streaming = true;
            }
            active.store(true, Ordering::Relaxed);
            if !sender.send(Event::Move(x, y)) {
                return Ok(());
            }
            if scripted {
                scripting.call_noreply("unloadScript", &(SCRIPT,)).await?;
                scripted = false;
                let _ = fs::remove_file(&path);
            }
        }
    };

    // 3. 退出时打断信号等待，脚本自卸载仅作为异常退出的兜底。
    let result = future::or(
        async {
            stop.readable().await?;
            Ok(())
        },
        monitor,
    )
    .await;
    if scripted {
        let _ = scripting.call_noreply("unloadScript", &(SCRIPT,)).await;
        let _ = fs::remove_file(path);
    }
    result
}
