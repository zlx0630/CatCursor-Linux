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
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use crate::{Event, Sender, motion::Behaviors};

/// 原版托盘的四档缩放比例（补充 0.65 折中档）。
const SCALES: [f64; 4] = [0.55, 0.65, 0.78, 1.16];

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
                .unwrap_or(SCALES[2]),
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

/// 按当前皮肤与暂停状态生成 HiDPI 托盘猫咪图标（ARGB32 大端序）。
/// @param size 图标像素边长
/// @param orange 是否为橘猫皮肤
/// @param xiaohei 是否为青耳小黑皮肤
/// @param paused 是否处于暂停态（闭眼且整体柔淡）
/// @return 可直接提交给 StatusNotifierItem 的位图图标
fn render_tray_icon(size: u32, orange: bool, xiaohei: bool, paused: bool) -> ksni::Icon {
    let mut pixmap = Pixmap::new(size, size).unwrap();
    let tf = Transform::from_scale(size as f32 / 32.0, size as f32 / 32.0);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let round_stroke = |w: f32| Stroke {
        width: w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    let (rx, ry) = if xiaohei { (11.2, 9.2) } else { (10.6, 8.8) };
    let head = Rect::from_xywh(16.0 - rx, 18.0 - ry, rx * 2.0, ry * 2.0)
        .and_then(PathBuilder::from_oval);
    let ears: Vec<_> = [
        [(7.5, 13.5), (6.8, 3.8), (13.8, 10.2)],
        [(24.5, 13.5), (25.2, 3.8), (18.2, 10.2)],
    ]
    .into_iter()
    .filter_map(|pts| {
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        pb.line_to(pts[1].0, pts[1].1);
        pb.line_to(pts[2].0, pts[2].1);
        pb.close();
        pb.finish()
    })
    .collect();

    // 1. 先绘制白色贴纸描边轮廓。
    paint.set_color_rgba8(246, 246, 243, 255);
    let halo = round_stroke(3.4);
    for ear in &ears {
        pixmap.stroke_path(ear, &paint, &halo, tf, None);
    }
    if let Some(h) = &head {
        pixmap.stroke_path(h, &paint, &halo, tf, None);
    }

    // 2. 填充当前皮肤毛色。
    if orange {
        paint.set_color_rgba8(238, 142, 53, 255);
    } else {
        paint.set_color_rgba8(16, 18, 20, 255);
    }
    for ear in &ears {
        pixmap.fill_path(ear, &paint, FillRule::Winding, tf, None);
    }
    if let Some(h) = &head {
        pixmap.fill_path(h, &paint, FillRule::Winding, tf, None);
    }

    // 3. 皮肤特征装饰：青耳小黑薄荷绿内耳 / 橘猫额头三道虎斑纹。
    if xiaohei {
        paint.set_color_rgba8(142, 216, 154, 255);
        for pts in [
            [(9.1, 12.2), (8.3, 6.2), (12.4, 10.5)],
            [(22.9, 12.2), (23.7, 6.2), (19.6, 10.5)],
        ] {
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0].0, pts[0].1);
            pb.line_to(pts[1].0, pts[1].1);
            pb.line_to(pts[2].0, pts[2].1);
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &paint, FillRule::Winding, tf, None);
            }
        }
    } else if orange {
        paint.set_color_rgba8(180, 82, 15, 255);
        let stripe_stroke = round_stroke(1.4);
        for (x0, x1, y1) in [(13.5, 14.3, 13.0), (16.0, 16.0, 13.8), (18.5, 17.7, 13.0)] {
            let mut pb = PathBuilder::new();
            pb.move_to(x0, 9.8);
            pb.line_to(x1, y1);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &stripe_stroke, tf, None);
            }
        }
    }

    // 4. 眼睛：暂停时画闭眼休眠弧，运行态按三套皮肤区分。
    if paused {
        if orange {
            paint.set_color_rgba8(74, 31, 6, 255);
        } else {
            paint.set_color_rgba8(230, 236, 240, 255);
        }
        let lid = round_stroke(1.5);
        for cx in [12.1_f32, 19.9_f32] {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 2.3, 18.2);
            pb.quad_to(cx, 20.0, cx + 2.3, 18.2);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &lid, tf, None);
            }
        }
    } else {
        for cx in [12.1_f32, 19.9_f32] {
            if xiaohei {
                if let Some(sc) = PathBuilder::from_circle(cx, 18.2, 2.65) {
                    paint.set_color_rgba8(250, 252, 250, 255);
                    pixmap.fill_path(&sc, &paint, FillRule::Winding, tf, None);
                }
                if let Some(pup) = PathBuilder::from_circle(cx, 18.2, 1.65) {
                    paint.set_color_rgba8(7, 8, 8, 255);
                    pixmap.fill_path(&pup, &paint, FillRule::Winding, tf, None);
                }
                if let Some(hl) = PathBuilder::from_circle(cx - 0.85, 17.35, 0.65) {
                    paint.set_color_rgba8(255, 255, 255, 255);
                    pixmap.fill_path(&hl, &paint, FillRule::Winding, tf, None);
                }
            } else if orange {
                if let Some(eye) = PathBuilder::from_circle(cx, 18.2, 2.05) {
                    paint.set_color_rgba8(74, 31, 6, 255);
                    pixmap.fill_path(&eye, &paint, FillRule::Winding, tf, None);
                }
                if let Some(hl) = PathBuilder::from_circle(cx - 0.7, 17.4, 0.7) {
                    paint.set_color_rgba8(255, 255, 255, 255);
                    pixmap.fill_path(&hl, &paint, FillRule::Winding, tf, None);
                }
            } else {
                if let Some(iris) = PathBuilder::from_circle(cx, 18.2, 2.25) {
                    paint.set_color_rgba8(234, 183, 60, 255);
                    pixmap.fill_path(&iris, &paint, FillRule::Winding, tf, None);
                }
                if let Some(pup) = PathBuilder::from_circle(cx, 18.2, 1.2) {
                    paint.set_color_rgba8(12, 12, 14, 255);
                    pixmap.fill_path(&pup, &paint, FillRule::Winding, tf, None);
                }
                if let Some(hl) = PathBuilder::from_circle(cx - 0.65, 17.45, 0.65) {
                    paint.set_color_rgba8(255, 255, 255, 255);
                    pixmap.fill_path(&hl, &paint, FillRule::Winding, tf, None);
                }
            }
        }
    }

    // 5. 转换为 StatusNotifierItem 要求的网络字节序 ARGB32。
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        let a = if paused {
            (c.alpha() as f32 * 0.72).round() as u8
        } else {
            c.alpha()
        };
        data.extend_from_slice(&[a, c.red(), c.green(), c.blue()]);
    }
    ksni::Icon {
        width: size as i32,
        height: size as i32,
        data,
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
        String::new()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![
            render_tray_icon(32, self.settings.orange, self.settings.xiaohei, self.settings.paused),
            render_tray_icon(64, self.settings.orange, self.settings.xiaohei, self.settings.paused),
        ]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let coat = if self.settings.xiaohei {
            "青耳小黑"
        } else if self.settings.orange {
            "橘猫"
        } else {
            "黑猫"
        };
        let title = if self.settings.paused {
            format!("猫猫光标 · {coat}（已暂停）")
        } else if self.stats.is_empty() {
            format!("猫猫光标 · {coat}")
        } else {
            format!("猫猫光标 · {coat} · {}", self.stats)
        };
        ksni::ToolTip {
            title,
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
            StandardItem {
                label: "扔出毛线球".into(),
                enabled: !self.settings.paused && self.settings.behaviors.fetch,
                activate: Box::new(|t: &mut Self| {
                    t.sender.send(Event::TossYarn);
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
                        "趣味彩蛋（生气/追蝶/追尾/喷嚏/做梦）",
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
                    .unwrap_or(2),
                select: Box::new(|t: &mut Self, i| {
                    t.settings.scale = SCALES[i];
                    t.apply("scale", &t.settings.scale.to_string());
                }),
                options: vec![
                    radio("小 (55%)"),
                    radio("偏小 (65%)"),
                    radio("中 (78%)"),
                    radio("大 (116%)"),
                ],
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
        assert_eq!(
            Settings::parse(&update_key(text, "scale", "0.65")).scale,
            0.65
        );
        assert_eq!(Settings::parse("[General]\ncoat=black\n").scale, 0.78);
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

    #[test]
    fn tray_icon_pixmap_reflects_coat_and_paused_state() {
        let black = render_tray_icon(32, false, false, false);
        let orange = render_tray_icon(32, true, false, false);
        let xiaohei = render_tray_icon(32, false, true, false);
        let paused = render_tray_icon(32, false, true, true);
        assert_eq!(black.data.len(), 32 * 32 * 4);
        assert!(black.data.chunks_exact(4).any(|p| p[0] > 0));
        assert_ne!(black.data, orange.data);
        assert_ne!(black.data, xiaohei.data);
        assert_ne!(xiaohei.data, paused.data);
    }
}
