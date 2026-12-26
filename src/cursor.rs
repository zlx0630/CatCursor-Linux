//! 单套猫系多形态指针：默认保持简洁黑点，随桌面语义和猫状态切换紧凑清晰的矢量形态。
use std::f32::consts::{FRAC_PI_4, PI, TAU};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// 画布逻辑边长与点击热点中心（像素），与 `Layer::Laser` 的偏移保持一致。
pub const SIDE: u32 = 48;
pub const HOTSPOT: f32 = 24.0;
/// 点击回弹与涟漪的衰减时长（秒）。
const CLICK_DURATION: f32 = 0.22;

/// 桌面光标语义形态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Default,
    Pointer,
    Text,
    ResizeEW,
    ResizeNS,
    ResizeNWSE,
    ResizeNESW,
    Move,
    Wait,
    NotAllowed,
    Crosshair,
}

impl CursorShape {
    /// 将 CSS / XCursor / Breeze / Qt 光标名称映射为内部枚举。
    /// @param name 合成器报告的光标形状名
    /// @return 对应的光标形态，未知名称回退到默认黑点
    pub fn parse(name: &str) -> Self {
        let lower = name.trim().to_ascii_lowercase();
        match lower.as_str() {
            "pointer" | "hand" | "hand1" | "hand2" | "pointing_hand" | "openhand" | "grab"
            | "grabbing" | "closedhand" | "dnd-link" | "dnd-move" | "dnd-copy" => Self::Pointer,
            "text" | "xterm" | "ibeam" | "vertical-text" => Self::Text,
            "ew-resize" | "e-resize" | "w-resize" | "col-resize" | "sb_h_double_arrow"
            | "size_hor" | "left_side" | "right_side" => Self::ResizeEW,
            "ns-resize" | "n-resize" | "s-resize" | "row-resize" | "sb_v_double_arrow"
            | "size_ver" | "top_side" | "bottom_side" => Self::ResizeNS,
            "nwse-resize"
            | "nw-resize"
            | "se-resize"
            | "size_fdiag"
            | "top_left_corner"
            | "bottom_right_corner" => Self::ResizeNWSE,
            "nesw-resize" | "ne-resize" | "sw-resize" | "size_bdiag" | "top_right_corner"
            | "bottom_left_corner" => Self::ResizeNESW,
            "move" | "all-scroll" | "fleur" | "size_all" => Self::Move,
            "wait" | "progress" | "watch" | "left_ptr_watch" | "half-busy" => Self::Wait,
            "not-allowed" | "no-drop" | "forbidden" | "crossed_circle" => Self::NotAllowed,
            "crosshair" | "cross" | "tcross" | "plus" => Self::Crosshair,
            _ => Self::Default,
        }
    }
}

/// 缓存绘制键，避免静止时在高刷屏幕上重复光栅化。
#[derive(Clone, Copy, PartialEq, Eq)]
struct RenderKey {
    shape: CursorShape,
    orange: bool,
    pressed: bool,
    click_q: u8,
    stalking: bool,
    affectionate: bool,
    /// 等待转球或微颤的时间量化步长。
    anim_q: u16,
    /// 速度拖尾量化向量。
    vel_q: (i8, i8),
}

/// 维护光标语义、猫系联动状态及复用画布。
pub struct Cursor {
    dpr: u32,
    pixmap: Pixmap,
    kwin_shape: CursorShape,
    pressed: bool,
    click_pulse: f32,
    time: f32,
    last_pos: Option<(f64, f64, f64)>,
    velocity: (f32, f32),
    dirty: bool,
    last_key: Option<RenderKey>,
}

impl Cursor {
    /// 创建光标渲染器并预绘初始默认黑点。
    /// @param dpr 屏幕像素倍率
    /// @return 初始化后的光标状态
    pub fn new(dpr: u32) -> Self {
        let mut cursor = Self {
            dpr: dpr.max(1),
            pixmap: Pixmap::new(SIDE * dpr.max(1), SIDE * dpr.max(1)).unwrap(),
            kwin_shape: CursorShape::Default,
            pressed: false,
            click_pulse: 0.,
            time: 0.,
            last_pos: None,
            velocity: (0., 0.),
            dirty: true,
            last_key: None,
        };
        cursor.update(0., false, false, false);
        cursor
    }

    /// 接收 KWin 插件推送的真实光标形状。
    /// @param shape 合成器当前光标形态
    pub fn set_shape(&mut self, shape: CursorShape) {
        if self.kwin_shape != shape {
            self.kwin_shape = shape;
            self.dirty = true;
        }
    }

    /// 更新左键按下状态，用于小猫爪等形态的轻压手感。
    /// @param down 是否处于按下状态
    pub fn set_pressed(&mut self, down: bool) {
        if self.pressed != down {
            self.pressed = down;
            self.dirty = true;
        }
    }

    /// 触发一次轻盈的点击/拍击/扑落反馈。
    pub fn pulse_click(&mut self) {
        self.click_pulse = 1.0;
        self.dirty = true;
    }

    /// 记录指针移动样本，用于计算默认黑点在快速甩动时的极短拖尾。
    /// @param x 本屏逻辑横坐标
    /// @param y 本屏逻辑纵坐标
    /// @param now 单调时钟秒数
    pub fn moved(&mut self, x: f64, y: f64, now: f64) {
        if let Some((px, py, pt)) = self.last_pos {
            let dt = (now - pt).max(0.001);
            if dt <= 0.12 {
                let vx = ((x - px) / dt).clamp(-2200., 2200.) as f32;
                let vy = ((y - py) / dt).clamp(-2200., 2200.) as f32;
                let blend = (1. - (-dt / 0.03).exp()) as f32;
                self.velocity.0 += (vx - self.velocity.0) * blend;
                self.velocity.1 += (vy - self.velocity.1) * blend;
            } else {
                self.velocity = (0., 0.);
            }
        }
        self.last_pos = Some((x, y, now));
    }

    /// @return 当前实际应该显示的光标形态
    pub fn effective_shape(&self) -> CursorShape {
        self.kwin_shape
    }

    /// @return 当前是否存在需要平滑刷新的光标动画
    pub fn animating(&self) -> bool {
        self.click_pulse > 0.001
            || matches!(
                self.effective_shape(),
                CursorShape::Wait | CursorShape::Pointer
            )
            || self.velocity.0.hypot(self.velocity.1) > 260.
    }

    /// 推进光标动画并按需重绘复用画布。
    /// @param dt 本帧间隔（秒）
    /// @param orange 是否为橘猫配色（仅影响迷你毛线团色调）
    /// @param stalking 猫是否正蹲下蓄力盯住光标
    /// @param affectionate 猫是否处于撒娇或抚摸状态
    /// @return 本帧是否更新了画布像素
    pub fn update(&mut self, dt: f32, orange: bool, stalking: bool, affectionate: bool) -> bool {
        // 1. 推进时钟、衰减点击回弹和短拖尾速度。
        let dt = dt.clamp(0., 0.1);
        self.time += dt;
        if self.click_pulse > 0. {
            self.click_pulse = (self.click_pulse - dt / CLICK_DURATION).max(0.);
        }
        let decay = (-dt / 0.055).exp();
        self.velocity.0 *= decay;
        self.velocity.1 *= decay;
        if self.velocity.0.hypot(self.velocity.1) < 20. {
            self.velocity = (0., 0.);
        }

        // 2. 仅当量化后的视觉状态变化时重绘，避免静止时浪费 CPU。
        let shape = self.effective_shape();
        let speed = self.velocity.0.hypot(self.velocity.1);
        let vel_q = if shape == CursorShape::Default && speed > 260. {
            let taper = ((speed - 260.) / 1200.).clamp(0., 1.) * 5.5;
            let (ux, uy) = (self.velocity.0 / speed, self.velocity.1 / speed);
            (
                (-ux * taper * 2.).round() as i8,
                (-uy * taper * 2.).round() as i8,
            )
        } else {
            (0, 0)
        };
        let anim_q = if shape == CursorShape::Wait {
            ((self.time * 30.) as u16) % 120
        } else if shape == CursorShape::Pointer {
            ((self.time * 20.) as u16) % 120
        } else if stalking && shape == CursorShape::Default {
            ((self.time * 24.) as u16) % 64
        } else if affectionate && shape == CursorShape::Default {
            ((self.time * 16.) as u16) % 64
        } else {
            0
        };
        let key = RenderKey {
            shape,
            orange,
            pressed: self.pressed,
            click_q: (self.click_pulse * 40.).round() as u8,
            stalking: stalking && shape == CursorShape::Default,
            affectionate: affectionate && shape == CursorShape::Default,
            anim_q,
            vel_q,
        };
        if !self.dirty && self.last_key == Some(key) {
            return false;
        }
        self.dirty = false;
        self.last_key = Some(key);

        // 3. 清空画布并以热点 (24, 24) 为基准绘制当前形态。
        self.pixmap.fill(tiny_skia::Color::TRANSPARENT);
        let tf = Transform::from_scale(self.dpr as f32, self.dpr as f32);
        let trail = (vel_q.0 as f32 * 0.5, vel_q.1 as f32 * 0.5);
        match shape {
            CursorShape::Default => {
                draw_default(
                    &mut self.pixmap,
                    tf,
                    self.click_pulse,
                    self.pressed,
                    stalking,
                    affectionate,
                    self.time,
                    trail,
                );
            }
            CursorShape::Text => draw_text(&mut self.pixmap, tf, self.click_pulse),
            CursorShape::Pointer => draw_pointer(
                &mut self.pixmap,
                tf,
                self.pressed,
                self.click_pulse,
                self.time,
            ),
            CursorShape::ResizeEW => draw_resize(&mut self.pixmap, tf, 0.),
            CursorShape::ResizeNS => draw_resize(&mut self.pixmap, tf, PI * 0.5),
            CursorShape::ResizeNWSE => draw_resize(&mut self.pixmap, tf, FRAC_PI_4),
            CursorShape::ResizeNESW => draw_resize(&mut self.pixmap, tf, -FRAC_PI_4),
            CursorShape::Move => draw_move(&mut self.pixmap, tf),
            CursorShape::Wait => draw_wait(&mut self.pixmap, tf, orange, self.time),
            CursorShape::NotAllowed => draw_not_allowed(&mut self.pixmap, tf, self.click_pulse),
            CursorShape::Crosshair => draw_crosshair(&mut self.pixmap, tf),
        }
        true
    }

    /// @return 当前已渲染好的光标画布引用
    pub fn pixmap(&self) -> &Pixmap {
        &self.pixmap
    }
}

/// 构造圆角细描边样式。
fn round_stroke(width: f32) -> Stroke {
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

/// 依次绘制白底外描边与深色主笔触，保证深浅桌面背景下都清晰不糊。
fn dual_stroke(pixmap: &mut Pixmap, path: &tiny_skia::Path, tf: Transform, halo: f32, core: f32) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(255, 255, 255, 255);
    pixmap.stroke_path(path, &paint, &round_stroke(halo), tf, None);
    paint.set_color_rgba8(20, 20, 22, 255);
    pixmap.stroke_path(path, &paint, &round_stroke(core), tf, None);
}

/// 绘制默认小黑点，融合点击微缩轻圈、捕猎轻颤、抚摸暖粉与短速拖尾。
#[allow(clippy::too_many_arguments)]
fn draw_default(
    pixmap: &mut Pixmap,
    tf: Transform,
    click: f32,
    pressed: bool,
    stalking: bool,
    affectionate: bool,
    time: f32,
    trail: (f32, f32),
) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };

    let (jx, jy) = if stalking {
        ((time * 38.).sin() * 0.85, (time * 47.).cos() * 0.65)
    } else {
        (0., 0.)
    };
    let cx = HOTSPOT + jx;
    let cy = HOTSPOT + jy;

    // 极短的甩动残影，长度上限 5.5px，不遮挡文字。
    let trail_len = trail.0.hypot(trail.1);
    if trail_len > 0.6 {
        let mut pb = PathBuilder::new();
        pb.move_to(cx, cy);
        pb.line_to(cx + trail.0, cy + trail.1);
        if let Some(path) = pb.finish() {
            let (r, g, b) = if affectionate {
                (240, 124, 152)
            } else {
                (20, 20, 24)
            };
            paint.set_color_rgba8(r, g, b, (trail_len / 5.5 * 85.).round().min(85.) as u8);
            pixmap.stroke_path(&path, &paint, &round_stroke(4.2), tf, None);
        }
    }

    // 点击或被猫拍到时的克制轻波纹。
    if click > 0.01 {
        let t = 1. - click;
        let ring_r = 5.0 + 6.5 * (1. - (1. - t).powi(2));
        let alpha = (click * click * 175.).round() as u8;
        if let Some(ring) = PathBuilder::from_circle(cx, cy, ring_r) {
            paint.set_color_rgba8(255, 255, 255, (alpha as f32 * 0.7) as u8);
            pixmap.stroke_path(&ring, &paint, &round_stroke(2.2), tf, None);
            let (r, g, b) = if affectionate {
                (240, 124, 152)
            } else {
                (24, 24, 28)
            };
            paint.set_color_rgba8(r, g, b, alpha);
            pixmap.stroke_path(&ring, &paint, &round_stroke(1.1), tf, None);
        }
    }

    let pulse = if affectionate {
        1.0 + 0.08 * (time * 6.5).sin()
    } else {
        1.0
    };
    let squeeze = if pressed {
        0.82
    } else {
        1.0 - 0.2 * (click * PI).sin()
    };
    let core_r = (if affectionate { 4.1 } else { 3.5 }) * pulse * squeeze;
    let halo_r = core_r + 1.25;

    // 柔和接触阴影，保证纯白背景下黑点外围的白边仍清晰分明。
    if let Some(shadow) = PathBuilder::from_circle(cx, cy + 0.55, halo_r + 0.65) {
        paint.set_color_rgba8(0, 0, 0, 46);
        pixmap.fill_path(&shadow, &paint, FillRule::Winding, tf, None);
    }
    if let Some(halo) = PathBuilder::from_circle(cx, cy, halo_r) {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.fill_path(&halo, &paint, FillRule::Winding, tf, None);
    }
    if let Some(dot) = PathBuilder::from_circle(cx, cy, core_r) {
        if affectionate {
            paint.set_color_rgba8(240, 124, 152, 255);
        } else {
            paint.set_color_rgba8(0, 0, 0, 255);
        }
        pixmap.fill_path(&dot, &paint, FillRule::Winding, tf, None);
    }
}

/// 绘制修长暖焦糖烤小鱼干（Style B）：竖直细身不挡字，点击轻摆尾。
fn draw_text(pixmap: &mut Pixmap, tf: Transform, click: f32) {
    let wag = (click * TAU * 1.5).sin() * 1.3;
    let mut body = PathBuilder::new();
    body.move_to(HOTSPOT, 15.2);
    body.cubic_to(26.4, 17.6, 26.3, 25.0, 24.7, 29.0);
    body.line_to(23.3, 29.0);
    body.cubic_to(21.7, 25.0, 21.6, 17.6, HOTSPOT, 15.2);
    body.close();
    let body_path = body.finish();

    let mut tail = PathBuilder::new();
    tail.move_to(HOTSPOT, 28.6);
    tail.line_to(21.6 + wag, 32.6);
    tail.line_to(HOTSPOT + wag * 0.4, 31.1);
    tail.line_to(26.4 + wag, 32.6);
    tail.close();
    let tail_path = tail.finish();

    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    // 1. 干净白边确保深浅编辑器背景下都清晰锐利。
    paint.set_color_rgba8(255, 255, 255, 255);
    for p in [&body_path, &tail_path].into_iter().flatten() {
        pixmap.stroke_path(p, &paint, &round_stroke(2.7), tf, None);
    }
    // 2. 暖焦糖鱼身与分叉小鱼尾。
    paint.set_color_rgba8(217, 152, 76, 255);
    for p in [&body_path, &tail_path].into_iter().flatten() {
        pixmap.fill_path(p, &paint, FillRule::Winding, tf, None);
    }
    paint.set_color_rgba8(42, 26, 12, 255);
    for p in [&body_path, &tail_path].into_iter().flatten() {
        pixmap.stroke_path(p, &paint, &round_stroke(1.1), tf, None);
    }
    // 3. 暖金背脊高光、小黑眼点及高光星点、两条轻微烘烤纹。
    let mut ridge = PathBuilder::new();
    ridge.move_to(HOTSPOT - 0.85, 19.6);
    ridge.quad_to(HOTSPOT - 1.1, 22.8, HOTSPOT - 0.65, 26.8);
    if let Some(path) = ridge.finish() {
        paint.set_color_rgba8(248, 214, 148, 215);
        pixmap.stroke_path(&path, &paint, &round_stroke(0.75), tf, None);
    }
    if let Some(eye) = PathBuilder::from_circle(HOTSPOT, 17.6, 0.72) {
        paint.set_color_rgba8(28, 18, 10, 255);
        pixmap.fill_path(&eye, &paint, FillRule::Winding, tf, None);
    }
    if let Some(glint) = PathBuilder::from_circle(HOTSPOT - 0.25, 17.35, 0.28) {
        paint.set_color_rgba8(255, 248, 232, 235);
        pixmap.fill_path(&glint, &paint, FillRule::Winding, tf, None);
    }
    let mut stripes = PathBuilder::new();
    for (y, w) in [(21.5, 1.3), (24.6, 1.2)] {
        stripes.move_to(HOTSPOT - w, y);
        stripes.line_to(HOTSPOT + w, y + 0.35);
    }
    if let Some(path) = stripes.finish() {
        paint.set_color_rgba8(138, 82, 34, 210);
        pixmap.stroke_path(&path, &paint, &round_stroke(0.8), tf, None);
    }
}

/// 绘制迷你七星瓢虫小虫子：触角与头部对齐热点 (24, 24)，六足轻动、点击微缩一颤。
fn draw_pointer(pixmap: &mut Pixmap, tf: Transform, pressed: bool, click: f32, time: f32) {
    let wobble = -32.0 + (time * 8.5).sin() * 4.5 + (click * TAU * 3.0).sin() * 12.0 * click;
    let scale = if pressed {
        0.88
    } else {
        1.0 - 0.10 * (click * PI).sin()
    };
    let tf = Transform::from_translate(-HOTSPOT, -HOTSPOT)
        .post_scale(scale, scale)
        .post_rotate(wobble)
        .post_translate(HOTSPOT, HOTSPOT)
        .post_concat(tf);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let cx = HOTSPOT;
    let hy = 24.8;
    let by = 29.8;

    // 1. 六条交替微动的小足与一对细触角。
    let mut limbs = PathBuilder::new();
    let leg_phase = (time * 18.0).sin() * 1.15;
    for (i, y) in [27.6_f32, 29.9, 32.1].into_iter().enumerate() {
        let swing = if i % 2 == 0 { leg_phase } else { -leg_phase };
        limbs.move_to(cx - 3.6, y);
        limbs.line_to(cx - 6.3, y + swing);
        limbs.move_to(cx + 3.6, y);
        limbs.line_to(cx + 6.3, y - swing);
    }
    let ant_w = (time * 14.0).cos() * 0.55;
    limbs.move_to(cx - 0.9, hy - 1.6);
    limbs.quad_to(cx - 1.9, hy - 3.1, cx - 2.2, 21.8 + ant_w);
    limbs.move_to(cx + 0.9, hy - 1.6);
    limbs.quad_to(cx + 1.9, hy - 3.1, cx + 2.2, 21.8 - ant_w);
    if let Some(path) = limbs.finish() {
        dual_stroke(pixmap, &path, tf, 2.4, 1.0);
    }

    // 2. 统一白色外描边（头部与椭圆形背壳）。
    paint.set_color_rgba8(255, 255, 255, 255);
    if let Some(head_halo) = PathBuilder::from_circle(cx, hy, 3.65) {
        pixmap.fill_path(&head_halo, &paint, FillRule::Winding, tf, None);
    }
    if let Some(rect) = tiny_skia::Rect::from_ltrb(cx - 5.65, by - 6.45, cx + 5.65, by + 6.45) {
        let mut halo = PathBuilder::new();
        halo.push_oval(rect);
        if let Some(path) = halo.finish() {
            pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
        }
    }

    // 3. 黑色小圆头与白色小眼点。
    if let Some(head) = PathBuilder::from_circle(cx, hy, 2.45) {
        paint.set_color_rgba8(30, 30, 34, 255);
        pixmap.fill_path(&head, &paint, FillRule::Winding, tf, None);
    }
    paint.set_color_rgba8(255, 255, 255, 240);
    for ex in [cx - 0.95, cx + 0.95] {
        if let Some(eye) = PathBuilder::from_circle(ex, hy - 0.55, 0.5) {
            pixmap.fill_path(&eye, &paint, FillRule::Winding, tf, None);
        }
    }

    // 4. 朱红椭圆形背壳、深色勾线、翅缝、七颗黑斑与高光弧。
    if let Some(rect) = tiny_skia::Rect::from_ltrb(cx - 4.45, by - 5.25, cx + 4.45, by + 5.25) {
        let mut shell = PathBuilder::new();
        shell.push_oval(rect);
        if let Some(path) = shell.finish() {
            paint.set_color_rgba8(228, 66, 52, 255);
            pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
            paint.set_color_rgba8(34, 24, 22, 255);
            pixmap.stroke_path(&path, &paint, &round_stroke(1.05), tf, None);
        }
    }
    let mut seam = PathBuilder::new();
    seam.move_to(cx, 26.2);
    seam.line_to(cx, 34.8);
    if let Some(path) = seam.finish() {
        paint.set_color_rgba8(34, 24, 22, 255);
        pixmap.stroke_path(&path, &paint, &round_stroke(1.0), tf, None);
    }
    paint.set_color_rgba8(34, 24, 22, 255);
    for (dx, dy, dr) in [
        (0.0, 27.0, 0.82),
        (-2.0, 28.8, 0.90),
        (2.0, 28.8, 0.90),
        (-1.85, 31.3, 0.88),
        (1.85, 31.3, 0.88),
        (-1.2, 33.4, 0.68),
        (1.2, 33.4, 0.68),
    ] {
        if let Some(dot) = PathBuilder::from_circle(cx + dx, dy, dr) {
            pixmap.fill_path(&dot, &paint, FillRule::Winding, tf, None);
        }
    }
    let mut sheen = PathBuilder::new();
    sheen.move_to(cx - 2.6, 28.4);
    sheen.quad_to(cx - 2.3, 26.8, cx - 0.9, 26.3);
    if let Some(path) = sheen.finish() {
        paint.set_color_rgba8(255, 255, 255, 165);
        pixmap.stroke_path(&path, &paint, &round_stroke(0.95), tf, None);
    }
}

/// 绘制细长双向缩放箭头。
fn draw_resize(pixmap: &mut Pixmap, tf: Transform, angle: f32) {
    let tf = Transform::from_rotate_at(angle.to_degrees(), HOTSPOT, HOTSPOT).post_concat(tf);
    let span = 8.5;
    let head = 3.4;
    let mut pb = PathBuilder::new();
    pb.move_to(HOTSPOT - span, HOTSPOT);
    pb.line_to(HOTSPOT + span, HOTSPOT);
    pb.move_to(HOTSPOT - span + head, HOTSPOT - head);
    pb.line_to(HOTSPOT - span, HOTSPOT);
    pb.line_to(HOTSPOT - span + head, HOTSPOT + head);
    pb.move_to(HOTSPOT + span - head, HOTSPOT - head);
    pb.line_to(HOTSPOT + span, HOTSPOT);
    pb.line_to(HOTSPOT + span - head, HOTSPOT + head);
    if let Some(path) = pb.finish() {
        dual_stroke(pixmap, &path, tf, 3.6, 1.7);
    }
}

/// 绘制四向移动小箭头。
fn draw_move(pixmap: &mut Pixmap, tf: Transform) {
    let span = 8.0;
    let head = 2.8;
    let mut pb = PathBuilder::new();
    for (dx, dy) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
        let ex = HOTSPOT + dx * span;
        let ey = HOTSPOT + dy * span;
        pb.move_to(HOTSPOT, HOTSPOT);
        pb.line_to(ex, ey);
        pb.move_to(ex - dx * head - dy * head, ey - dy * head + dx * head);
        pb.line_to(ex, ey);
        pb.line_to(ex - dx * head + dy * head, ey - dy * head - dx * head);
    }
    if let Some(path) = pb.finish() {
        dual_stroke(pixmap, &path, tf, 3.3, 1.5);
    }
}

/// 绘制与拖拽毛线球同款画风的迷你毛线团加载指示器。
fn draw_wait(pixmap: &mut Pixmap, tf: Transform, orange: bool, time: f32) {
    let tf = Transform::from_rotate_at((time * 165.) % 360., HOTSPOT, HOTSPOT).post_concat(tf);
    let r = 6.5;
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    // 随球转动的短翘毛线头（白边 + 对应球色）。
    let mut tail = PathBuilder::new();
    tail.move_to(HOTSPOT + r - 0.6, HOTSPOT + 1.0);
    tail.quad_to(
        HOTSPOT + r + 2.8,
        HOTSPOT + 2.6,
        HOTSPOT + r + 1.4,
        HOTSPOT + 4.8,
    );
    if let Some(path) = tail.finish() {
        paint.set_color_rgba8(255, 255, 255, 245);
        pixmap.stroke_path(&path, &paint, &round_stroke(2.5), tf, None);
        if orange {
            paint.set_color_rgba8(234, 183, 60, 255);
        } else {
            paint.set_color_rgba8(232, 114, 128, 255);
        }
        pixmap.stroke_path(&path, &paint, &round_stroke(1.15), tf, None);
    }
    if let Some(halo) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, r + 1.35) {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.fill_path(&halo, &paint, FillRule::Winding, tf, None);
    }
    if let Some(ball) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, r) {
        if orange {
            paint.set_color_rgba8(234, 183, 60, 255);
        } else {
            paint.set_color_rgba8(232, 114, 128, 255);
        }
        pixmap.fill_path(&ball, &paint, FillRule::Winding, tf, None);
        paint.set_color_rgba8(24, 24, 26, 255);
        pixmap.stroke_path(&ball, &paint, &round_stroke(1.1), tf, None);
    }

    // 三条缓缓转动的毛线纹理弧。
    let mut pb = PathBuilder::new();
    for i in 0..3 {
        let a = i as f32 * TAU / 3.;
        let (sa, ca) = a.sin_cos();
        let (nx, ny) = (-ca, sa);
        pb.move_to(HOTSPOT - sa * (r - 0.8), HOTSPOT - ca * (r - 0.8));
        pb.quad_to(
            HOTSPOT + nx * 2.8,
            HOTSPOT + ny * 2.8,
            HOTSPOT + sa * (r - 0.8),
            HOTSPOT + ca * (r - 0.8),
        );
    }
    if let Some(lines) = pb.finish() {
        paint.set_color_rgba8(255, 255, 255, 210);
        pixmap.stroke_path(&lines, &paint, &round_stroke(1.15), tf, None);
    }
    if let Some(glint) = PathBuilder::from_circle(HOTSPOT - 2.2, HOTSPOT - 2.3, 1.35) {
        paint.set_color_rgba8(255, 255, 255, 165);
        pixmap.fill_path(&glint, &paint, FillRule::Winding, tf, None);
    }
}

/// 绘制迷你手绘小黄瓜（猫最怕的东西，斜置呼应禁止斜杠语义；点击轻微左右摇头拒绝）。
fn draw_not_allowed(pixmap: &mut Pixmap, tf: Transform, click: f32) {
    let shake = (click * TAU * 2.5).sin() * 1.8 * click;
    let tf = Transform::from_translate(shake, 0.)
        .post_concat(Transform::from_rotate_at(-40., HOTSPOT, HOTSPOT))
        .post_concat(tf);
    let mut pb = PathBuilder::new();
    pb.move_to(HOTSPOT - 6.8, HOTSPOT);
    pb.line_to(HOTSPOT + 6.8, HOTSPOT);
    let body = pb.finish();
    let mut stem = PathBuilder::new();
    stem.move_to(HOTSPOT + 7.0, HOTSPOT);
    stem.line_to(HOTSPOT + 9.2, HOTSPOT - 0.6);
    let stem_path = stem.finish();
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(path) = &stem_path {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.stroke_path(path, &paint, &round_stroke(2.7), tf, None);
    }
    if let Some(path) = &body {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.stroke_path(path, &paint, &round_stroke(7.8), tf, None);
        paint.set_color_rgba8(28, 56, 28, 255);
        pixmap.stroke_path(path, &paint, &round_stroke(5.8), tf, None);
        paint.set_color_rgba8(86, 179, 86, 255);
        pixmap.stroke_path(path, &paint, &round_stroke(4.0), tf, None);
    }
    // 浅绿反光条、小瓜蒂、左端嫩黄花蒂点与三颗暗绿小凸点。
    let mut sheen = PathBuilder::new();
    sheen.move_to(HOTSPOT - 5.2, HOTSPOT - 0.8);
    sheen.line_to(HOTSPOT + 4.8, HOTSPOT - 0.8);
    if let Some(path) = sheen.finish() {
        paint.set_color_rgba8(150, 224, 114, 230);
        pixmap.stroke_path(&path, &paint, &round_stroke(1.1), tf, None);
    }
    if let Some(path) = &stem_path {
        paint.set_color_rgba8(54, 102, 34, 255);
        pixmap.stroke_path(path, &paint, &round_stroke(1.2), tf, None);
    }
    if let Some(tip) = PathBuilder::from_circle(HOTSPOT - 7.3, HOTSPOT, 0.72) {
        paint.set_color_rgba8(232, 212, 118, 235);
        pixmap.fill_path(&tip, &paint, FillRule::Winding, tf, None);
    }
    paint.set_color_rgba8(44, 96, 44, 220);
    for (bx, by) in [(-4.2, 0.9), (0.0, 1.0), (3.8, 0.7)] {
        if let Some(bump) = PathBuilder::from_circle(HOTSPOT + bx, HOTSPOT + by, 0.65) {
            pixmap.fill_path(&bump, &paint, FillRule::Winding, tf, None);
        }
    }
}

/// 绘制中心留空的细十字准星，确保目标像素清晰可见。
fn draw_crosshair(pixmap: &mut Pixmap, tf: Transform) {
    let inner = 1.8;
    let outer = 7.5;
    let mut pb = PathBuilder::new();
    pb.move_to(HOTSPOT - outer, HOTSPOT);
    pb.line_to(HOTSPOT - inner, HOTSPOT);
    pb.move_to(HOTSPOT + inner, HOTSPOT);
    pb.line_to(HOTSPOT + outer, HOTSPOT);
    pb.move_to(HOTSPOT, HOTSPOT - outer);
    pb.line_to(HOTSPOT, HOTSPOT - inner);
    pb.move_to(HOTSPOT, HOTSPOT + inner);
    pb.line_to(HOTSPOT, HOTSPOT + outer);
    if let Some(path) = pb.finish() {
        dual_stroke(pixmap, &path, tf, 3.0, 1.3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_parser_maps_standard_css_and_xcursor_names() {
        assert_eq!(CursorShape::parse("pointer"), CursorShape::Pointer);
        assert_eq!(CursorShape::parse("pointing_hand"), CursorShape::Pointer);
        assert_eq!(CursorShape::parse("grab"), CursorShape::Pointer);
        assert_eq!(CursorShape::parse("text"), CursorShape::Text);
        assert_eq!(CursorShape::parse("xterm"), CursorShape::Text);
        assert_eq!(CursorShape::parse("ew-resize"), CursorShape::ResizeEW);
        assert_eq!(CursorShape::parse("size_ver"), CursorShape::ResizeNS);
        assert_eq!(CursorShape::parse("nwse-resize"), CursorShape::ResizeNWSE);
        assert_eq!(CursorShape::parse("nesw-resize"), CursorShape::ResizeNESW);
        assert_eq!(CursorShape::parse("fleur"), CursorShape::Move);
        assert_eq!(CursorShape::parse("progress"), CursorShape::Wait);
        assert_eq!(CursorShape::parse("left_ptr_watch"), CursorShape::Wait);
        assert_eq!(CursorShape::parse("not-allowed"), CursorShape::NotAllowed);
        assert_eq!(CursorShape::parse("crosshair"), CursorShape::Crosshair);
        assert_eq!(CursorShape::parse("default"), CursorShape::Default);
        assert_eq!(CursorShape::parse("unknown_xyz"), CursorShape::Default);
    }

    #[test]
    fn all_cursor_shapes_render_compact_inside_canvas_and_differ() {
        let mut cursor = Cursor::new(1);
        let default_bytes = cursor.pixmap().data().to_vec();
        let all = [
            CursorShape::Default,
            CursorShape::Pointer,
            CursorShape::Text,
            CursorShape::ResizeEW,
            CursorShape::ResizeNS,
            CursorShape::ResizeNWSE,
            CursorShape::ResizeNESW,
            CursorShape::Move,
            CursorShape::Wait,
            CursorShape::NotAllowed,
            CursorShape::Crosshair,
        ];
        let mut samples = Vec::new();
        for shape in all {
            cursor.set_shape(shape);
            cursor.update(0.016, false, false, false);
            let pix = cursor.pixmap();
            let mut count = 0usize;
            let mut min_x = SIDE;
            let mut max_x = 0;
            let mut min_y = SIDE;
            let mut max_y = 0;
            for (i, p) in pix.pixels().iter().enumerate() {
                if p.alpha() == 0 {
                    continue;
                }
                let x = (i as u32) % SIDE;
                let y = (i as u32) / SIDE;
                assert!(
                    (2..SIDE - 2).contains(&x) && (2..SIDE - 2).contains(&y),
                    "{shape:?} touched canvas border at ({x}, {y})"
                );
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                count += 1;
            }
            assert!(count > 10, "{shape:?} drew too few pixels: {count}");
            if shape == CursorShape::Text {
                assert!(max_x - min_x <= 12, "dried fish too wide: {min_x}..{max_x}");
                let has_caramel = pix
                    .pixels()
                    .iter()
                    .any(|p| p.alpha() > 200 && p.red() > 180 && p.green() > 120 && p.blue() < 110);
                assert!(has_caramel, "Text dried fish should show caramel pixels");
            }
            if shape == CursorShape::Pointer {
                let has_red = pix
                    .pixels()
                    .iter()
                    .any(|p| p.alpha() > 200 && p.red() > 190 && p.green() < 100 && p.blue() < 90);
                assert!(has_red, "Pointer bug should show red shell pixels");
            }
            if shape == CursorShape::NotAllowed {
                let has_green = pix.pixels().iter().any(|p| {
                    p.alpha() > 200 && p.green() > 140 && p.green() > p.red().saturating_add(40)
                });
                assert!(has_green, "NotAllowed cucumber should show green pixels");
            }
            samples.push((shape, pix.data().to_vec()));
        }
        assert_eq!(samples[0].1, default_bytes);
        for i in 0..samples.len() {
            for j in i + 1..samples.len() {
                assert_ne!(
                    samples[i].1, samples[j].1,
                    "{:?} and {:?} rendered identically",
                    samples[i].0, samples[j].0
                );
            }
        }
    }

    #[test]
    fn cat_interactions_animate_click_stalk_and_affection() {
        let mut cursor = Cursor::new(1);
        let base = cursor.pixmap().data().to_vec();

        // 点击触发轻波纹与收缩，并在 0.22s 后自然恢复。
        cursor.pulse_click();
        assert!(cursor.animating());
        assert!(cursor.update(0.05, false, false, false));
        assert_ne!(cursor.pixmap().data(), base.as_slice());
        for _ in 0..3 {
            cursor.update(0.1, false, false, false);
        }
        assert!(!cursor.animating());
        assert_eq!(cursor.pixmap().data(), base.as_slice());

        // 抚摸/撒娇时黑点柔和转暖粉，捕猎蓄力时产生轻微抖动。
        assert!(cursor.update(0.05, false, false, true));
        assert_ne!(cursor.pixmap().data(), base.as_slice());
        let has_pink =
            cursor.pixmap().pixels().iter().any(|p| {
                p.alpha() > 200 && p.red() > 200 && p.red() > p.green().saturating_add(50)
            });
        assert!(has_pink, "affectionate dot should shift warm pink");

        assert!(cursor.update(0.06, false, true, false));
        let stalk_a = cursor.pixmap().data().to_vec();
        assert!(cursor.update(0.05, false, true, false));
        assert_ne!(stalk_a.as_slice(), cursor.pixmap().data());
    }
}
