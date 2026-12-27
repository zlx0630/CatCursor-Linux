use crate::cursor::CursorShape;
use crate::{Event, Sender};
use anyhow::{Result, ensure};
use async_io::{Async, Timer};
use futures_lite::{StreamExt, future};
use std::fs;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use zbus::{Connection, Message, MessageStream, Proxy, connection::Builder};

const KWIN: &str = "org.kde.KWin";
const EFFECT: &str = "kwin_effect_catcursor";
const SCRIPT: &str = "catcursor-pointer";
const FULLSCREEN_SCRIPT: &str = "catcursor-fullscreen";
/// 插件每 500 毫秒发送心跳，三次未收到则退回脚本。
const STALE: Duration = Duration::from_millis(1500);
/// 休眠唤醒时 KWin D-Bus 响应偏慢，给方法调用留足超时窗口。
const METHOD_TIMEOUT: Duration = Duration::from_secs(5);
/// 监听断开后重连退避范围。
const RECONNECT_INITIAL: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(10);
/// 脚本回退失败后的重试退避范围。
const SCRIPT_RETRY_INITIAL: Duration = Duration::from_secs(2);
const SCRIPT_RETRY_MAX: Duration = Duration::from_secs(10);
/// 退出时卸载遗留脚本的超时上限，防止注销/退出阶段卡住 Input::drop。
const UNLOAD_TIMEOUT: Duration = Duration::from_millis(500);
/// 单轮连接存活超过该时长后重置重连退避。
const STABLE_SESSION: Duration = Duration::from_secs(30);

enum Wake {
    Pos(Option<Message>),
    Shape(Option<Message>),
    Timeout,
    RetryScript,
}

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

    /// 仅接收当前活动窗口是否全屏的布尔状态，不读取窗口标题或内容。
    fn fullscreen(&self, active: bool) {
        self.0.send(Event::Fullscreen(active));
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

/// 替换崩溃实例遗留的脚本，只将回调绑定到本次连接。
/// @param bus 当前用户会话总线
/// @param scripting KWin 脚本代理
/// @param path 脚本的运行时文件路径
/// @param name 当前进程的总线名称
/// @param id 脚本名称，用于区分指针回退和最小化监听
/// @param source 内置脚本内容
/// @return 脚本已启动时成功，文件或总线错误交由各自监听器处理
async fn start_script(
    bus: &Connection,
    scripting: &Proxy<'_>,
    path: &Path,
    name: &str,
    id: &str,
    source: &str,
) -> Result<()> {
    // 1. 更新运行时脚本，移除上一次连接的同名监听器。
    let source = source.replace("__BUS__", &format!("\"{name}\""));
    fs::write(path, source)?;
    scripting.call_method("unloadScript", &(id,)).await?;

    // 2. 使用 KWin 返回的脚本编号启动本次监听。
    let handle: i32 = scripting
        .call("loadScript", &(path.to_string_lossy().as_ref(), id))
        .await?;
    ensure!(handle >= 0, "KWin 拒绝加载脚本 {id}");
    let script = Proxy::new(
        bus,
        KWIN,
        format!("/Scripting/Script{handle}"),
        "org.kde.kwin.Script",
    )
    .await?;
    script.call_method("run", &()).await?;
    Ok(())
}

/// 持续监听 KWin 指针；休眠唤醒超时或信号流断开时按指数退避自动重连，收到停止信号立即退出。
pub(super) async fn listen(
    stop: UnixStream,
    sender: Sender,
    runtime: &Path,
    active: &AtomicBool,
) -> Result<()> {
    let stop = Async::new(stop)?;
    run_with_reconnect(&stop, active, RECONNECT_INITIAL, RECONNECT_MAX, || {
        listen_once(&stop, &sender, runtime, active)
    })
    .await
}

/// 包装单轮监听逻辑：返回 Ok(true) 表示正常结束，返回 Err 时清理 active 并退避重连。
async fn run_with_reconnect<F, Fut>(
    stop: &Async<UnixStream>,
    active: &AtomicBool,
    initial_backoff: Duration,
    max_backoff: Duration,
    mut run_once: F,
) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<bool>>,
{
    let mut backoff = initial_backoff;
    loop {
        let started = Instant::now();
        match run_once().await {
            Ok(true) => return Ok(()),
            Ok(false) => {
                active.store(false, Ordering::Relaxed);
                backoff = initial_backoff;
            }
            Err(err) => {
                active.store(false, Ordering::Relaxed);
                if started.elapsed() > STABLE_SESSION {
                    backoff = initial_backoff;
                }
                eprintln!(
                    "catcursor: KWin 指针监听断开，{} 秒后重连: {err:#}",
                    backoff.as_secs().max(1)
                );
            }
        }
        let stopped = future::or(
            async {
                let _ = stop.readable().await;
                true
            },
            async {
                Timer::after(backoff).await;
                false
            },
        )
        .await;
        if stopped {
            return Ok(());
        }
        backoff = (backoff * 2).min(max_backoff);
    }
}

/// 订阅 KDE 锁屏状态，使锁屏页能使用系统箭头。订阅断开时由外层重连。
/// @param bus 与 KWin 指针监听共用的会话总线
/// @param sender 唤醒主循环，锁屏时立即撤销隐藏请求
/// @return 主循环退出时返回 true，信号流异常时返回错误
async fn watch_screen_lock(bus: &Connection, sender: &Sender) -> Result<bool> {
    // 1. 先订阅再读取，覆盖锁屏期间启动和重连。状态未知时保留系统箭头。
    let saver = "org.freedesktop.ScreenSaver";
    let proxy = Proxy::new(bus, saver, "/ScreenSaver", saver).await?;
    let mut changes = proxy.receive_signal("ActiveChanged").await?;
    let mut locked = match proxy.call::<_, _, bool>("GetActive", &()).await {
        Ok(value) => Some(value),
        Err(err) => {
            eprintln!("catcursor: 无法确认锁屏状态，保留系统箭头: {err}");
            None
        }
    };

    // 2. 只在状态变化时通知主循环，不跟随鼠标事件查询锁屏状态。
    while sender.send(Event::ScreenLock(locked)) {
        let Some(signal) = changes.next().await else {
            anyhow::bail!("锁屏状态信号流已断开");
        };
        locked = Some(signal.body().deserialize::<bool>()?);
    }
    Ok(true)
}

/// 仅订阅 Klipper 剪贴板更新通知信号（不读取剪贴板内容），服务不可用时静默重试而不拖垮主监听。
async fn watch_clipboard(bus: &Connection, sender: &Sender) -> Result<bool> {
    loop {
        let subscribed = async {
            let klipper = Proxy::new(
                bus,
                "org.kde.klipper",
                "/klipper",
                "org.kde.klipper.klipper",
            )
            .await?;
            let mut updates = klipper.receive_signal("clipboardHistoryUpdated").await?;
            while updates.next().await.is_some() {
                if !sender.send(Event::Clipboard) {
                    return Ok(true);
                }
            }
            Ok::<bool, zbus::Error>(false)
        }
        .await;
        if matches!(subscribed, Ok(true)) {
            return Ok(true);
        }
        Timer::after(Duration::from_secs(5)).await;
    }
}

/// 仅监听桌面通知到达事件（只读消息头 interface/member，绝不读取通知正文），不可用时静默重试。
async fn watch_notifications(sender: &Sender) -> Result<bool> {
    let mut last_sent: Option<Instant> = None;
    loop {
        let subscribed = async {
            let mon_bus = Connection::session().await?;
            mon_bus
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus.Monitoring"),
                    "BecomeMonitor",
                    &(
                        &["type='method_call',interface='org.freedesktop.Notifications',member='Notify'"][..],
                        0u32,
                    ),
                )
                .await?;
            let mut stream = MessageStream::from(&mon_bus);
            while let Some(item) = stream.next().await {
                let Ok(msg) = item else { continue };
                let header = msg.header();
                let is_notify = header
                    .interface()
                    .is_some_and(|i| i.as_str() == "org.freedesktop.Notifications")
                    && header.member().is_some_and(|m| m.as_str() == "Notify");
                if !is_notify {
                    continue;
                }
                if last_sent.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                    last_sent = Some(Instant::now());
                    if !sender.send(Event::Notify) {
                        return Ok(true);
                    }
                }
            }
            Ok::<bool, zbus::Error>(false)
        }
        .await;
        if matches!(subscribed, Ok(true)) {
            return Ok(true);
        }
        Timer::after(Duration::from_secs(5)).await;
    }
}

/// 先订阅再加载，避免错过插件首帧。只有持续收到坐标时才允许隐藏系统光标。
async fn listen_once(
    stop: &Async<UnixStream>,
    sender: &Sender,
    runtime: &Path,
    active: &AtomicBool,
) -> Result<bool> {
    let name = format!("org.catcursor.CatCursor.P{}", std::process::id());
    let path = runtime.join("catcursor-pointer.js");
    // 1. 建立 D-Bus 连接与代理时也监听停止信号，确保关闭期间不被超时阻塞。
    let Some(bus) = future::or(
        async {
            let _ = stop.readable().await;
            anyhow::Ok(None)
        },
        async {
            let bus = Builder::session()?
                .name(name.as_str())?
                .serve_at("/Pointer", Pointer(sender.clone()))?
                .method_timeout(METHOD_TIMEOUT)
                .build()
                .await?;
            anyhow::Ok(Some(bus))
        },
    )
    .await?
    else {
        return Ok(true);
    };
    let Some(scripting) = future::or(
        async {
            let _ = stop.readable().await;
            anyhow::Ok(None)
        },
        async {
            let scripting = Proxy::new(&bus, KWIN, "/Scripting", "org.kde.kwin.Scripting").await?;
            anyhow::Ok(Some(scripting))
        },
    )
    .await?
    else {
        return Ok(true);
    };
    // 新连接尚未确认锁屏状态，不能沿用上一次连接的解锁结果。
    if !sender.send(Event::ScreenLock(None)) {
        return Ok(true);
    }
    let mut scripted = false;
    let fs_path = runtime.join("catcursor-fullscreen.js");
    let fs_scripted = match start_script(
        &bus,
        &scripting,
        &fs_path,
        &name,
        FULLSCREEN_SCRIPT,
        include_str!("../../kwin/fullscreen.js"),
    )
    .await
    {
        Ok(()) => true,
        Err(err) => {
            eprintln!("catcursor: 全屏监听脚本暂不可用: {err:#}");
            false
        }
    };
    let monitor = async {
        // 2. 仅订阅 KWin 的真实指针坐标与光标形状信号，不拿键盘输入框焦点污染鼠标形态。
        let bridge = Proxy::new(&bus, KWIN, "/catcursor", "org.catcursor.PointerBridge").await?;
        let mut signals = bridge.receive_signal("Pos").await?;
        let mut shape_signals = bridge.receive_signal("Shape").await.ok();
        let mut last_shape: Option<CursorShape> = None;
        let mut streaming = load_effect(&bus).await.unwrap_or(false);
        let mut deadline = Instant::now() + STALE;
        let mut timeout = Timer::at(deadline);
        let mut script_retry: Option<Instant> = None;
        let mut script_backoff = SCRIPT_RETRY_INITIAL;
        loop {
            if !streaming && !scripted && script_retry.is_none_or(|at| Instant::now() >= at) {
                match start_script(
                    &bus,
                    &scripting,
                    &path,
                    &name,
                    SCRIPT,
                    include_str!("../../kwin/position.js"),
                )
                .await
                {
                    Ok(()) => {
                        scripted = true;
                        script_retry = None;
                        script_backoff = SCRIPT_RETRY_INITIAL;
                        eprintln!("catcursor: 使用 KWin 脚本获取指针，保留系统箭头");
                    }
                    Err(err) => {
                        // 唤醒瞬间 KWin D-Bus 可能短暂超时，改为退避重试并继续等插件恢复，不退出监听线程。
                        eprintln!(
                            "catcursor: KWin 指针脚本暂不可用，{} 秒后重试: {err:#}",
                            script_backoff.as_secs()
                        );
                        script_retry = Some(Instant::now() + script_backoff);
                        script_backoff = (script_backoff * 2).min(SCRIPT_RETRY_MAX);
                    }
                }
            }

            // 3. 连续缺少三次心跳时退回脚本；用 race 防止高回报率 Pos 饿死 Shape 信号。
            let wake = future::or(
                future::race(async { Wake::Pos(signals.next().await) }, async {
                    if let Some(stream) = &mut shape_signals {
                        Wake::Shape(stream.next().await)
                    } else {
                        future::pending().await
                    }
                }),
                async {
                    if streaming {
                        (&mut timeout).await;
                        Wake::Timeout
                    } else if !scripted && let Some(at) = script_retry {
                        Timer::at(at).await;
                        Wake::RetryScript
                    } else {
                        future::pending().await
                    }
                },
            )
            .await;

            let signal = match wake {
                Wake::Timeout => {
                    // 仅在计时器到期时续约，避免高回报率鼠标每秒数千次重建计时器。
                    if deadline > Instant::now() {
                        timeout.set_at(deadline);
                        continue;
                    }
                    active.store(false, Ordering::Relaxed);
                    streaming = false;
                    continue;
                }
                Wake::RetryScript => continue,
                Wake::Shape(Some(msg)) => {
                    if let Ok(name) = msg.body().deserialize::<String>() {
                        let shape = CursorShape::parse(&name);
                        if last_shape != Some(shape) {
                            last_shape = Some(shape);
                            if !sender.send(Event::Shape(shape)) {
                                return Ok(true);
                            }
                        }
                    }
                    continue;
                }
                Wake::Shape(None) => {
                    shape_signals = None;
                    continue;
                }
                Wake::Pos(sig) => sig,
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
                script_retry = None;
                script_backoff = SCRIPT_RETRY_INITIAL;
            }
            active.store(true, Ordering::Relaxed);
            if !sender.send(Event::Move(x, y)) {
                return Ok(true);
            }
            if scripted {
                let _ = scripting.call_noreply("unloadScript", &(SCRIPT,)).await;
                scripted = false;
                let _ = fs::remove_file(&path);
            }
        }
    };

    // 4. 退出时打断信号等待，卸载脚本加超时保护以免卡住主进程退出。
    let result = future::or(
        async {
            stop.readable().await?;
            Ok(true)
        },
        // 锁屏通知优先处理，同时并行订阅剪贴板变更与桌面通知到达事件（均不读取内容）。
        future::or(
            watch_screen_lock(&bus, sender),
            future::or(
                watch_clipboard(&bus, sender),
                future::or(watch_notifications(sender), monitor),
            ),
        ),
    )
    .await;
    // 5. 退出时加超时保护，防止注销/退出阶段卡住 Input::drop。
    if scripted {
        let _ = future::or(
            async {
                Timer::after(UNLOAD_TIMEOUT).await;
            },
            async {
                let _ = scripting.call_noreply("unloadScript", &(SCRIPT,)).await;
            },
        )
        .await;
        let _ = fs::remove_file(&path);
    }
    if fs_scripted {
        let _ = future::or(
            async {
                Timer::after(UNLOAD_TIMEOUT).await;
            },
            async {
                let _ = scripting
                    .call_noreply("unloadScript", &(FULLSCREEN_SCRIPT,))
                    .await;
            },
        )
        .await;
        let _ = fs::remove_file(&fs_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Shutdown;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn reconnects_after_transient_error_and_stops_cleanly() {
        let (_peer, stop) = UnixStream::pair().unwrap();
        let stop = Async::new(stop).unwrap();
        let active = AtomicBool::new(false);
        let attempts = AtomicUsize::new(0);

        let res = async_io::block_on(run_with_reconnect(
            &stop,
            &active,
            Duration::from_millis(10),
            Duration::from_millis(30),
            || {
                let n = attempts.fetch_add(1, Ordering::Relaxed) + 1;
                let active = &active;
                async move {
                    if n == 1 {
                        active.store(true, Ordering::Relaxed);
                    } else if n == 2 {
                        assert!(!active.load(Ordering::Relaxed));
                    }
                    if n < 3 {
                        anyhow::bail!("timed out");
                    }
                    Ok(true)
                }
            },
        ));

        assert!(res.is_ok(), "expected clean stop after retries: {res:?}");
        assert_eq!(attempts.load(Ordering::Relaxed), 3);
        assert!(!active.load(Ordering::Relaxed));
    }

    #[test]
    fn stop_cancels_reconnect_backoff_immediately() {
        let (peer, stop) = UnixStream::pair().unwrap();
        let stop = Async::new(stop).unwrap();
        let active = AtomicBool::new(false);
        let started = Instant::now();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            let _ = peer.shutdown(Shutdown::Both);
        });

        let res = async_io::block_on(run_with_reconnect(
            &stop,
            &active,
            Duration::from_secs(10),
            Duration::from_secs(10),
            || async { anyhow::bail!("timed out") },
        ));
        stopper.join().unwrap();

        assert!(res.is_ok(), "expected immediate stop: {res:?}");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "stop took too long: {:?}",
            started.elapsed()
        );
    }
}
