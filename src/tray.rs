//! 使用原版 QSettings 的 [General] 配置，允许两个版本共用偏好。

use std::env;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use std::pin::Pin;
use std::task::{Context, Waker};
use std::time::{Duration, Instant};

use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Handle, TrayMethods};

use crate::{Event, Sender, motion::Behaviors};

/// 原版托盘的小、中、大三档缩放比例。
const SCALES: [f64; 3] = [0.55, 0.78, 1.16];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub orange: bool,
    /// 青耳小黑（罗小黑猫形态风）皮肤开关，与橘猫互斥。
    pub xiaohei: bool,
    pub scale: f64,
    pub low_power: bool,
    pub hide_cursor: bool,
    /// 各项动画独立保存，旧配置缺少开关时启用。
    pub behaviors: Behaviors,
    /// 暂停只影响本次运行。
    pub paused: bool,
}

/// 与 Qt 的 Linux 用户配置路径一致，缺少主目录时不向当前目录写入。
fn config_path() -> io::Result<PathBuf> {
    let root = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .ok_or_else(|| io::Error::other("无法定位用户配置目录"))?;
    Ok(root.join("catcursor/catcursor.conf"))
}

/// 配置不存在时允许首次创建，其余错误不能当作空文件覆盖。
fn read_config(path: &std::path::Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

impl Settings {
    /// 启动时读取自定义选项，无效值回退到原版默认值。
    pub fn load() -> Self {
        let text = config_path()
            .and_then(|path| read_config(&path))
            .unwrap_or_else(|e| {
                eprintln!("catcursor: 读取配置失败，使用默认值 ({e})");
                String::new()
            });
        Self::parse(&text)
    }

    /// 只读取普通设置段，避免其他分组中的同名选项改变偏好。
    fn parse(text: &str) -> Self {
        let get = |key| {
            text.lines()
                .skip_while(|line| line.trim() != "[General]")
                .skip(1)
                .take_while(|line| !line.trim_start().starts_with('['))
                .filter_map(|l| l.split_once('='))
                .find(|(name, _)| name.trim() == key)
                .map(|(_, value)| value.trim())
                .unwrap_or("")
        };
        let enabled = |key| !matches!(get(key), "false" | "0");
        Self {
            orange: get("coat") == "orange",
            xiaohei: get("coat") == "xiaohei",
            scale: get("scale")
                .parse()
                .ok()
                .filter(|s| SCALES.contains(s))
                .unwrap_or(SCALES[1]),
            low_power: matches!(get("lowPower"), "true" | "1"),
            hide_cursor: enabled("hideCursor"),
            behaviors: Behaviors {
                details: enabled("details"),
                hunt: enabled("hunt"),
                rest: enabled("rest"),
                fetch: enabled("fetch"),
                pet: enabled("pet"),
                easter: enabled("easter"),
            },
            paused: false,
        }
    }
}

/// 只替换本次选择的键，保留注释、未知选项和其他分组。
fn update_key(text: &str, key: &str, value: &str) -> String {
    let mut result = String::new();
    let mut in_general = false;
    let mut inserted = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with('[') {
            in_general = line.trim() == "[General]";
            if in_general && !inserted {
                result.push_str(&format!("[General]\n{key}={value}\n"));
                inserted = true;
                continue;
            }
        }
        if !in_general || !line.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            result.push_str(line);
        }
    }
    if !inserted {
        result.insert_str(0, &format!("[General]\n{key}={value}\n"));
    }
    result
}

/// 在同目录原子替换，写入中断时保留原配置。
fn save(key: &str, value: &str) -> io::Result<()> {
    let path = config_path()?;
    fs::create_dir_all(path.parent().unwrap())?;
    let path = if path.is_symlink() {
        path.canonicalize()?
    } else {
        path
    };
    let text = update_key(&read_config(&path)?, key, value);
    let tmp = path.with_extension(format!("conf.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

struct Tray {
    settings: Settings,
    sender: Sender,
    stats: String,
}

impl Tray {
    /// 先通知主循环，配置不可写时仍允许用户在本次会话中调整。
    fn apply(&self, key: &str, value: &str) {
        if self.sender.send(Event::Configure(self.settings))
            && let Err(e) = save(key, value)
        {
            eprintln!("catcursor: 保存 {key} 失败 ({e})");
        }
    }
}

impl ksni::Tray for Tray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "catcursor".into()
    }
    fn title(&self) -> String {
        "猫猫光标".into()
    }
    fn icon_name(&self) -> String {
        "io.github.catcursor".into()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: if self.stats.is_empty() || self.settings.paused {
                self.title()
            } else {
                format!("猫猫光标 · {}", self.stats)
            },
            ..Default::default()
        }
    }

    /// 每次交互后从当前设置重建互斥选项和暂停状态。
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let radio = |label: &str| RadioItem {
            label: label.into(),
            ..Default::default()
        };
        let toggle = |label: &str, key: &'static str, field: fn(&mut Behaviors) -> &mut bool| {
            let mut current = self.settings.behaviors;
            CheckmarkItem {
                label: label.into(),
                checked: *field(&mut current),
                activate: Box::new(move |t: &mut Self| {
                    let value = field(&mut t.settings.behaviors);
                    *value = !*value;
                    let text = if *value { "true" } else { "false" };
                    t.apply(key, text);
                }),
                ..Default::default()
            }
            .into()
        };
        vec![
            StandardItem {
                label: if self.settings.paused {
                    "恢复猫猫光标"
                } else {
                    "暂停猫猫光标"
                }
                .into(),
                activate: Box::new(|t: &mut Self| {
                    t.settings.paused = !t.settings.paused;
                    t.sender.send(Event::Configure(t.settings));
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "低占用模式（60 帧）".into(),
                checked: self.settings.low_power,
                activate: Box::new(|t: &mut Self| {
                    t.settings.low_power = !t.settings.low_power;
                    t.apply("lowPower", &t.settings.low_power.to_string());
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "只剩黑点（隐藏系统箭头）".into(),
                checked: self.settings.hide_cursor,
                activate: Box::new(|t: &mut Self| {
                    t.settings.hide_cursor = !t.settings.hide_cursor;
                    t.apply("hideCursor", &t.settings.hide_cursor.to_string());
                }),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "动作与交互".into(),
                submenu: vec![
                    toggle("眼耳尾微动作与肉垫", "details", |b| &mut b.details),
                    toggle("捕猎与飞扑", "hunt", |b| &mut b.hunt),
                    toggle("随机待机动作", "rest", |b| &mut b.rest),
                    toggle("松手后追球", "fetch", |b| &mut b.fetch),
                    toggle("抚摸互动", "pet", |b| &mut b.pet),
                    toggle(
                        "趣味彩蛋（生气/追蝶/喷嚏/做梦）",
                        "easter",
                        |b| &mut b.easter,
                    ),
                ],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            RadioGroup {
                selected: if self.settings.xiaohei {
                    2
                } else if self.settings.orange {
                    1
                } else {
                    0
                },
                select: Box::new(|t: &mut Self, i| {
                    t.settings.orange = i == 1;
                    t.settings.xiaohei = i == 2;
                    let value = match i {
                        1 => "orange",
                        2 => "xiaohei",
                        _ => "black",
                    };
                    t.apply("coat", value);
                }),
                options: vec![radio("黑猫"), radio("橘猫"), radio("青耳小黑")],
            }
            .into(),
            MenuItem::Separator,
            RadioGroup {
                selected: SCALES
                    .iter()
                    .position(|s| *s == self.settings.scale)
                    .unwrap_or(1),
                select: Box::new(|t: &mut Self, i| {
                    t.settings.scale = SCALES[i];
                    t.apply("scale", &t.settings.scale.to_string());
                }),
                options: vec![radio("小"), radio("中"), radio("大")],
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "退出猫猫光标".into(),
                activate: Box::new(|t: &mut Self| {
                    t.sender.send(Event::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[derive(Default)]
struct Frames {
    start: Option<Instant>,
    last: Option<Instant>,
    count: u32,
    worst: Duration,
    draw: Duration,
}

impl Frames {
    /// 每个周期先预热半秒，再对同一批绘制帧计算帧率、最慢帧间隔与平均绘制耗时。
    fn sample(&mut self, now: Instant, elapsed: Duration) -> Option<String> {
        let last = self.last.replace(now)?;
        let start = *self.start.get_or_insert(last);
        let seconds = now.duration_since(start).as_secs_f64() - 0.5;
        if seconds <= 0. {
            return None;
        }
        self.count += 1;
        self.worst = self.worst.max(now.duration_since(last));
        self.draw += elapsed;
        if seconds <= 3. {
            return None;
        }
        let fps = self.count as f64 / seconds;
        let worst = self.worst.as_secs_f64() * 1000.;
        let draw = self.draw.as_secs_f64() * 1000. / self.count as f64;
        *self = Self::default();
        Some(format!(
            "{fps:.1} FPS · 最慢帧 {worst:.1} ms · 平均绘制 {draw:.2} ms"
        ))
    }
}

pub struct Status {
    handle: Handle<Tray>,
    frames: Frames,
    pending: Option<Pin<Box<dyn Future<Output = Option<()>>>>>,
}

impl Status {
    pub fn reset(&mut self) {
        self.frames = Frames::default();
    }

    /// 由已有绘制时钟轮询一次异步更新，D-Bus 发送交给 ksni 自己的执行器。
    /// 最多保留一个未完成的请求，托盘繁忙时跳过本周期，不拖慢下一帧。
    pub fn frame(&mut self, now: Instant, elapsed: Duration) {
        if let Some(stats) = self.frames.sample(now, elapsed)
            && self.pending.is_none()
        {
            let handle = self.handle.clone();
            self.pending = Some(Box::pin(async move {
                handle.update(|tray| tray.stats = stats).await
            }));
        }
        if let Some(update) = &mut self.pending
            && update
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_ready()
        {
            self.pending = None;
        }
    }
}

/// 开机自启可能早于 Plasma 托盘服务，允许服务上线后补注册。
pub fn spawn(settings: Settings, sender: Sender) -> anyhow::Result<Status> {
    let tray = Tray {
        settings,
        sender,
        stats: String::new(),
    };
    let handle = async_io::block_on(tray.assume_sni_available(true).spawn())?;
    Ok(Status {
        handle,
        frames: Frames::default(),
        pending: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_stats_exclude_warmup_and_restart_each_window() {
        let mut frames = Frames::default();
        let start = Instant::now();
        for n in 0..=350 {
            let cost = if n <= 50 { 20 } else { 2 };
            assert!(
                frames
                    .sample(
                        start + Duration::from_millis(n * 10),
                        Duration::from_millis(cost)
                    )
                    .is_none()
            );
        }
        let report = frames.sample(
            start + Duration::from_millis(3520),
            Duration::from_millis(2),
        );
        assert_eq!(
            report.as_deref(),
            Some("99.7 FPS · 最慢帧 20.0 ms · 平均绘制 2.00 ms")
        );
        assert!(
            frames
                .sample(start + Duration::from_secs(9), Duration::ZERO)
                .is_none()
        );
    }

    #[test]
    fn qt_preferences_preserve_unknown_options_and_groups() {
        let text = "[General]\ncoat=orange\nhideCursor=false\nlowPower=true\nscale=0.55\nother=中文\n\n[extra]\nscale=0.78\n";
        let updated = update_key(text, "scale", "1.16");
        assert!(updated.ends_with("other=中文\n\n[extra]\nscale=0.78\n"));
        assert!(!updated.contains("scale=0.55"));
        assert_eq!(
            Settings::parse(&updated),
            Settings {
                orange: true,
                xiaohei: false,
                scale: 1.16,
                low_power: true,
                hide_cursor: false,
                behaviors: Behaviors::default(),
                paused: false
            }
        );
        let xh = Settings::parse(&update_key(&updated, "coat", "xiaohei"));
        assert!(xh.xiaohei && !xh.orange);
        assert_eq!(update_key("", "coat", "orange"), "[General]\ncoat=orange\n");
        let options = Settings::parse(&update_key(&updated, "hunt", "false")).behaviors;
        assert!(
            !options.hunt
                && options.fetch
                && options.rest
                && options.details
                && options.pet
                && options.easter
        );
        let extra = Settings::parse(&update_key(
            &update_key(&updated, "pet", "false"),
            "easter",
            "0",
        ))
        .behaviors;
        assert!(!extra.pet && !extra.easter && extra.hunt);
    }
}
