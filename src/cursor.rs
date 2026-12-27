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
    xiaohei: bool,
    pressed: bool,
    click_q: u8,
    stalking: bool,
    affectionate: bool,
    /// 等待转球或微颤的时间量化步长。
    anim_q: u16,
    /// 液态拉伸弹簧位移、流向角与融球副滴滞后向量。
    stretch_q: i8,
    angle_q: i8,
    lag_q: (i8, i8),
}

/// 维护光标语义、猫系联动状态及复用画布。
pub struct Cursor {
    dpr: u32,
    pixmap: Pixmap,
    kwin_shape: CursorShape,
    xiaohei: bool,
    pressed: bool,
    click_pulse: f32,
    time: f32,
    last_pos: Option<(f64, f64, f64)>,
    velocity: (f32, f32),
    /// 液态拉伸与急停 Q 弹回弹的欠阻尼弹簧位移与速度。
    stretch: f32,
    stretch_vel: f32,
    /// 平滑后的移动流向角（弧度）。
    flow_angle: f32,
    /// 快速甩动时尾部融球小副滴的滞后向量（逻辑像素）。
    lag_offset: (f32, f32),
    dirty: bool,
    last_key: Option<RenderKey>,
}

impl Cursor {
    /// 创建光标渲染器并预绘初始液态玻璃露珠。
    /// @param dpr 屏幕像素倍率
    /// @return 初始化后的光标状态
    pub fn new(dpr: u32) -> Self {
        let mut cursor = Self {
            dpr: dpr.max(1),
            pixmap: Pixmap::new(SIDE * dpr.max(1), SIDE * dpr.max(1)).unwrap(),
            kwin_shape: CursorShape::Default,
            xiaohei: false,
            pressed: false,
            click_pulse: 0.,
            time: 0.,
            last_pos: None,
            velocity: (0., 0.),
            stretch: 0.,
            stretch_vel: 0.,
            flow_angle: 0.,
            lag_offset: (0., 0.),
            dirty: true,
            last_key: None,
        };
        cursor.update(0., false, false, false);
        cursor
    }

    /// 切换青耳小黑主题光标（加载态改为绕热点公转的小黑团嘿咻）。
    /// @param enabled 是否启用青耳小黑主题
    pub fn set_xiaohei(&mut self, enabled: bool) {
        if self.xiaohei != enabled {
            self.xiaohei = enabled;
            self.dirty = true;
        }
    }

    /// @return 当前是否启用青耳小黑主题光标
    pub fn is_xiaohei(&self) -> bool {
        self.xiaohei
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
            || (self.effective_shape() == CursorShape::Default
                && (self.stretch.abs() > 0.006
                    || self.stretch_vel.abs() > 0.06
                    || self.lag_offset.0.hypot(self.lag_offset.1) > 0.15
                    || self.velocity.0.hypot(self.velocity.1) > 25.))
    }

    /// 推进光标动画并按需重绘复用画布。
    /// @param dt 本帧间隔（秒）
    /// @param orange 是否为橘猫配色（仅影响迷你毛线团色调）
    /// @param stalking 猫是否正蹲下蓄力盯住光标
    /// @param affectionate 猫是否处于撒娇或抚摸状态
    /// @return 本帧是否更新了画布像素
    pub fn update(&mut self, dt: f32, orange: bool, stalking: bool, affectionate: bool) -> bool {
        // 1. 推进时钟、衰减点击回弹、驱动液态玻璃露珠弹簧与融球副滴滞后。
        let dt = dt.clamp(0., 0.1);
        self.time += dt;
        if self.click_pulse > 0. {
            self.click_pulse = (self.click_pulse - dt / CLICK_DURATION).max(0.);
        }
        let decay = (-dt / 0.055).exp();
        self.velocity.0 *= decay;
        self.velocity.1 *= decay;
        if self.velocity.0.hypot(self.velocity.1) < 18. {
            self.velocity = (0., 0.);
        }

        let shape = self.effective_shape();
        let speed = self.velocity.0.hypot(self.velocity.1);
        let target_stretch = if shape == CursorShape::Default {
            ((speed - 25.) / 520.).clamp(0., 1.25)
        } else {
            0.
        };
        if speed > 35. {
            let aim = self.velocity.1.atan2(self.velocity.0);
            let diff = (aim - self.flow_angle)
                .sin()
                .atan2((aim - self.flow_angle).cos());
            self.flow_angle += diff * (1. - (-dt / 0.032).exp());
            self.flow_angle = self.flow_angle.sin().atan2(self.flow_angle.cos());
        }
        let sub = if dt > 0.012 { 2 } else { 1 };
        let h = dt / sub as f32;
        for _ in 0..sub {
            let acc = 400.0 * (target_stretch - self.stretch) - 13.5 * self.stretch_vel;
            self.stretch_vel += acc * h;
            self.stretch = (self.stretch + self.stretch_vel * h).clamp(-0.42, 1.35);
        }
        if target_stretch == 0. && self.stretch.abs() < 0.006 && self.stretch_vel.abs() < 0.06 {
            self.stretch = 0.;
            self.stretch_vel = 0.;
        }

        let lag_target = if shape == CursorShape::Default && speed > 75. {
            let mag = ((speed - 75.) / 550.).clamp(0., 1.) * 14.5;
            (
                -self.velocity.0 / speed * mag,
                -self.velocity.1 / speed * mag,
            )
        } else {
            (0., 0.)
        };
        let lag_tau =
            if lag_target.0.hypot(lag_target.1) > self.lag_offset.0.hypot(self.lag_offset.1) {
                0.028
            } else {
                0.095
            };
        let lag_blend = 1. - (-dt / lag_tau).exp();
        self.lag_offset.0 += (lag_target.0 - self.lag_offset.0) * lag_blend;
        self.lag_offset.1 += (lag_target.1 - self.lag_offset.1) * lag_blend;
        if lag_target == (0., 0.) && self.lag_offset.0.hypot(self.lag_offset.1) < 0.15 {
            self.lag_offset = (0., 0.);
        }

        // 2. 仅当量化后的视觉状态变化时重绘，避免静止时浪费 CPU。
        let stretch_q = if shape == CursorShape::Default {
            (self.stretch * 40.).round() as i8
        } else {
            0
        };
        let angle_q = if stretch_q != 0 {
            (self.flow_angle / TAU * 64.).round() as i8
        } else {
            0
        };
        let lag_q = if shape == CursorShape::Default {
            (
                (self.lag_offset.0 * 4.).round() as i8,
                (self.lag_offset.1 * 4.).round() as i8,
            )
        } else {
            (0, 0)
        };
        let anim_q = if matches!(shape, CursorShape::Wait | CursorShape::Pointer) {
            ((self.time * 60.) as u16) % 240
        } else if stalking && shape == CursorShape::Default {
            ((self.time * 48.) as u16) % 128
        } else if affectionate && shape == CursorShape::Default {
            ((self.time * 32.) as u16) % 128
        } else {
            0
        };
        let key = RenderKey {
            shape,
            orange,
            xiaohei: self.xiaohei,
            pressed: self.pressed,
            click_q: (self.click_pulse * 40.).round() as u8,
            stalking: stalking && shape == CursorShape::Default,
            affectionate: affectionate && shape == CursorShape::Default,
            anim_q,
            stretch_q,
            angle_q,
            lag_q,
        };
        if !self.dirty && self.last_key == Some(key) {
            return false;
        }
        self.dirty = false;
        self.last_key = Some(key);

        // 3. 清空画布并以热点 (24, 24) 为基准绘制当前形态，量化归零时直接恢复标准圆润静止态。
        let (draw_stretch, draw_angle, draw_lag) = if stretch_q == 0 {
            (0., 0., (lag_q.0 as f32 * 0.25, lag_q.1 as f32 * 0.25))
        } else {
            (self.stretch, self.flow_angle, self.lag_offset)
        };
        self.pixmap.fill(tiny_skia::Color::TRANSPARENT);
        let tf = Transform::from_scale(self.dpr as f32, self.dpr as f32);
        match shape {
            CursorShape::Default => {
                draw_default(
                    &mut self.pixmap,
                    tf,
                    self.click_pulse,
                    self.pressed,
                    stalking,
                    affectionate,
                    self.xiaohei,
                    self.time,
                    draw_stretch,
                    draw_angle,
                    draw_lag,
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
            CursorShape::ResizeEW => draw_resize(&mut self.pixmap, tf, 0., self.pressed, self.xiaohei),
            CursorShape::ResizeNS => {
                draw_resize(&mut self.pixmap, tf, PI * 0.5, self.pressed, self.xiaohei)
            }
            CursorShape::ResizeNWSE => {
                draw_resize(&mut self.pixmap, tf, FRAC_PI_4, self.pressed, self.xiaohei)
            }
            CursorShape::ResizeNESW => {
                draw_resize(&mut self.pixmap, tf, -FRAC_PI_4, self.pressed, self.xiaohei)
            }
            CursorShape::Move => draw_move(&mut self.pixmap, tf, self.pressed, self.xiaohei),
            CursorShape::Wait if self.xiaohei => {
                draw_wait_heixiu(&mut self.pixmap, tf, self.time);
            }
            CursorShape::Wait => draw_wait(&mut self.pixmap, tf, orange, self.time),
            CursorShape::NotAllowed => draw_not_allowed(&mut self.pixmap, tf, self.click_pulse),
            CursorShape::Crosshair => {
                draw_crosshair(&mut self.pixmap, tf, self.pressed, self.click_pulse, self.xiaohei)
            }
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

/// 绘制无缝液态小黑点（融球副滴 + 体积守恒拉长 + 急停 Q 弹回弹 + 点击轻波纹）。
#[allow(clippy::too_many_arguments)]
fn draw_default(
    pixmap: &mut Pixmap,
    tf: Transform,
    click: f32,
    pressed: bool,
    stalking: bool,
    affectionate: bool,
    xiaohei: bool,
    time: f32,
    stretch: f32,
    flow_angle: f32,
    lag: (f32, f32),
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

    let (core_c, ring_c) = if affectionate {
        ((240u8, 124u8, 152u8, 255u8), (240u8, 124u8, 152u8))
    } else if xiaohei {
        let core = if stalking {
            (28, 28, 34, 255)
        } else {
            (10, 10, 14, 255)
        };
        (core, (106, 224, 158))
    } else if stalking {
        ((28, 28, 34, 255), (22, 22, 26))
    } else {
        ((10, 10, 14, 255), (22, 22, 26))
    };

    // 1. 点击或被猫拍到时的克制轻波纹。
    if click > 0.01 {
        let t = 1. - click;
        let ring_r = 4.8 + 7.5 * (1. - (1. - t).powi(2));
        let alpha = (click * click * 185.).round() as u8;
        if let Some(ring) = PathBuilder::from_circle(cx, cy, ring_r) {
            paint.set_color_rgba8(255, 255, 255, (alpha as f32 * 0.78) as u8);
            pixmap.stroke_path(&ring, &paint, &round_stroke(2.0), tf, None);
            paint.set_color_rgba8(ring_c.0, ring_c.1, ring_c.2, alpha);
            pixmap.stroke_path(&ring, &paint, &round_stroke(0.95), tf, None);
        }
    }

    let pulse = if affectionate {
        1.0 + 0.07 * (time * 6.5).sin()
    } else {
        1.0
    };
    let squeeze = if pressed {
        0.84
    } else {
        1.0 - 0.16 * (click * PI).sin()
    };
    let core_r = (if affectionate { 4.4 } else { 4.0 }) * pulse * squeeze;
    let halo_pad = 1.25;

    // 2. 预计算主点体积守恒形变（叠加点击 Q 弹抖动）、尾部融球小副滴以及内凹液桥路径。
    let click_wobble = (click * TAU * 1.5).sin() * 0.28 * click;
    let eff_stretch = (stretch + click_wobble).clamp(-0.45, 1.35);
    let sx = (1.0 + 0.65 * eff_stretch).clamp(0.70, 1.85);
    let sy = (1.0 / sx.powf(0.65)).clamp(0.68, 1.30);
    let body_tf = Transform::from_translate(-cx, -cy)
        .post_scale(sx, sy)
        .post_rotate(flow_angle.to_degrees())
        .post_translate(cx, cy)
        .post_concat(tf);

    let lag_len = lag.0.hypot(lag.1);
    let satellite = (lag_len > 1.0).then(|| {
        let tx = cx + lag.0;
        let ty = cy + lag.1;
        let sat_r = (core_r * (0.34 + 0.28 * (lag_len / 14.5).min(1.))).min(core_r * 0.62);
        let max_bridge = core_r + sat_r + 4.8;
        let bridge = (lag_len < max_bridge).then(|| {
            let (ux, uy) = (lag.0 / lag_len, lag.1 / lag_len);
            let (nx, ny) = (-uy, ux);
            let pinch = (1. - (lag_len / max_bridge)).clamp(0.12, 0.78);
            let mx = (cx + tx) * 0.5;
            let my = (cy + ty) * 0.5;
            let w0 = core_r * 0.58;
            let w1 = sat_r * 0.70;
            let mw = (w0 + w1) * 0.22 * pinch;
            let mut pb = PathBuilder::new();
            pb.move_to(
                cx + ux * (core_r * 0.15) + nx * w0,
                cy + uy * (core_r * 0.15) + ny * w0,
            );
            pb.quad_to(mx + nx * mw, my + ny * mw, tx + nx * w1, ty + ny * w1);
            pb.line_to(tx - nx * w1, ty - ny * w1);
            pb.quad_to(
                mx - nx * mw,
                my - ny * mw,
                cx + ux * (core_r * 0.15) - nx * w0,
                cy + uy * (core_r * 0.15) - ny * w0,
            );
            pb.close();
            pb.finish()
        });
        (tx, ty, sat_r, bridge.flatten())
    });

    // 3. Pass 1：柔和接触阴影。
    paint.set_color_rgba8(0, 0, 0, 44);
    if let Some(shadow) = PathBuilder::from_circle(cx, cy + 0.55, core_r + halo_pad + 0.65) {
        pixmap.fill_path(&shadow, &paint, FillRule::Winding, body_tf, None);
    }
    if let Some((tx, ty, sat_r, _)) = &satellite
        && let Some(s_shadow) = PathBuilder::from_circle(*tx, *ty + 0.5, *sat_r + halo_pad + 0.55)
    {
        pixmap.fill_path(&s_shadow, &paint, FillRule::Winding, tf, None);
    }

    // 4. Pass 2：统一连续的白色外描边（主点、液桥、副滴融为一体，无内部接缝）。
    paint.set_color_rgba8(255, 255, 255, 255);
    if let Some((_, _, _, Some(bridge))) = &satellite {
        pixmap.fill_path(bridge, &paint, FillRule::Winding, tf, None);
        pixmap.stroke_path(bridge, &paint, &round_stroke(halo_pad * 2.0), tf, None);
    }
    if let Some((tx, ty, sat_r, _)) = &satellite
        && let Some(sat_halo) = PathBuilder::from_circle(*tx, *ty, *sat_r + halo_pad)
    {
        pixmap.fill_path(&sat_halo, &paint, FillRule::Winding, tf, None);
    }
    if let Some(main_halo) = PathBuilder::from_circle(cx, cy, core_r + halo_pad) {
        pixmap.fill_path(&main_halo, &paint, FillRule::Winding, body_tf, None);
    }

    // 5. Pass 3：统一无缝的液态黑墨（或暖粉）主体填充。
    paint.set_color_rgba8(core_c.0, core_c.1, core_c.2, core_c.3);
    if let Some((_, _, _, Some(bridge))) = &satellite {
        pixmap.fill_path(bridge, &paint, FillRule::Winding, tf, None);
    }
    if let Some((tx, ty, sat_r, _)) = &satellite
        && let Some(sat) = PathBuilder::from_circle(*tx, *ty, *sat_r)
    {
        pixmap.fill_path(&sat, &paint, FillRule::Winding, tf, None);
    }
    if let Some(drop) = PathBuilder::from_circle(cx, cy, core_r) {
        pixmap.fill_path(&drop, &paint, FillRule::Winding, body_tf, None);
    }

    // 6. Pass 4：克制的湿润液面光泽高光。
    let mut spec = PathBuilder::new();
    spec.move_to(cx - core_r * 0.56, cy - core_r * 0.04);
    spec.quad_to(
        cx - core_r * 0.50,
        cy - core_r * 0.54,
        cx - core_r * 0.04,
        cy - core_r * 0.62,
    );
    if let Some(path) = spec.finish() {
        paint.set_color_rgba8(255, 255, 255, 130);
        pixmap.stroke_path(&path, &paint, &round_stroke(0.9), tf, None);
    }
    if let Some(glint) = PathBuilder::from_circle(cx + core_r * 0.16, cy - core_r * 0.42, 0.45) {
        paint.set_color_rgba8(255, 255, 255, 165);
        pixmap.fill_path(&glint, &paint, FillRule::Winding, tf, None);
    }
    if let Some((tx, ty, sat_r, _)) = &satellite
        && let Some(s_glint) = PathBuilder::from_circle(
            *tx - *sat_r * 0.30,
            *ty - *sat_r * 0.30,
            (*sat_r * 0.28).max(0.4),
        )
    {
        paint.set_color_rgba8(255, 255, 255, 145);
        pixmap.fill_path(&s_glint, &paint, FillRule::Winding, tf, None);
    }
}

/// 绘制修长暖焦糖烤小鱼干（Style B）：竖直细身不挡字，点击轻弹扭身并飘出暖金碎屑。
fn draw_text(pixmap: &mut Pixmap, tf: Transform, click: f32) {
    let t = 1. - click;
    let fish_tf = if click > 0.005 {
        let bounce_y = -3.4 * (t * PI).sin() * click.sqrt();
        let tilt_deg = (click * TAU * 2.5).sin() * 13.0 * click;
        let sx = 1.0 + 0.14 * (t * PI).sin() * click;
        let sy = 1.0 - 0.10 * (t * PI).sin() * click;
        tf.pre_translate(HOTSPOT, 24.0 + bounce_y)
            .pre_rotate(tilt_deg)
            .pre_scale(sx, sy)
            .pre_translate(-HOTSPOT, -24.0)
    } else {
        tf
    };
    let wag = if click > 0.005 {
        (click * TAU * 2.5).sin() * 2.6 * click
    } else {
        0.
    };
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
        pixmap.stroke_path(p, &paint, &round_stroke(2.7), fish_tf, None);
    }
    // 2. 暖焦糖鱼身与分叉小鱼尾。
    paint.set_color_rgba8(217, 152, 76, 255);
    for p in [&body_path, &tail_path].into_iter().flatten() {
        pixmap.fill_path(p, &paint, FillRule::Winding, fish_tf, None);
    }
    paint.set_color_rgba8(42, 26, 12, 255);
    for p in [&body_path, &tail_path].into_iter().flatten() {
        pixmap.stroke_path(p, &paint, &round_stroke(1.1), fish_tf, None);
    }
    // 3. 暖金背脊高光、小黑眼点及高光星点、两条轻微烘烤纹。
    let mut ridge = PathBuilder::new();
    ridge.move_to(HOTSPOT - 0.85, 19.6);
    ridge.quad_to(HOTSPOT - 1.1, 22.8, HOTSPOT - 0.65, 26.8);
    if let Some(path) = ridge.finish() {
        paint.set_color_rgba8(248, 214, 148, 215);
        pixmap.stroke_path(&path, &paint, &round_stroke(0.75), fish_tf, None);
    }
    if let Some(eye) = PathBuilder::from_circle(HOTSPOT, 17.6, 0.72) {
        paint.set_color_rgba8(28, 18, 10, 255);
        pixmap.fill_path(&eye, &paint, FillRule::Winding, fish_tf, None);
    }
    if let Some(glint) = PathBuilder::from_circle(HOTSPOT - 0.25, 17.35, 0.28) {
        paint.set_color_rgba8(255, 248, 232, 235);
        pixmap.fill_path(&glint, &paint, FillRule::Winding, fish_tf, None);
    }
    let mut stripes = PathBuilder::new();
    for (y, w) in [(21.5, 1.3), (24.6, 1.2)] {
        stripes.move_to(HOTSPOT - w, y);
        stripes.line_to(HOTSPOT + w, y + 0.35);
    }
    if let Some(path) = stripes.finish() {
        paint.set_color_rgba8(138, 82, 34, 210);
        pixmap.stroke_path(&path, &paint, &round_stroke(0.8), fish_tf, None);
    }
    // 4. 点击瞬间从鱼身向外轻飘 3 颗暖金香脆小碎屑，随点击脉冲自然淡出。
    if click > 0.03 {
        let spread = t.sqrt();
        let radius = 1.25 * click.sqrt();
        let fade = click * click;
        let halo_a = (fade * 225.).round() as u8;
        let core_a = (fade * 255.).round() as u8;
        for (ox, oy) in [(-6.2_f32, -5.5_f32), (6.5, -4.0), (4.8, 3.2)] {
            let cx = HOTSPOT + ox * spread;
            let cy = 22.8 + oy * spread;
            if let Some(crumb) = PathBuilder::from_circle(cx, cy, radius) {
                paint.set_color_rgba8(255, 250, 235, halo_a);
                pixmap.stroke_path(&crumb, &paint, &round_stroke(1.1), tf, None);
                paint.set_color_rgba8(242, 186, 92, core_a);
                pixmap.fill_path(&crumb, &paint, FillRule::Winding, tf, None);
            }
        }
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
    // 点击瞬间翅鞘轻振，两侧浮出一对通透翅光弧。
    if click > 0.01 {
        let spread = (click * PI).sin();
        let wing_a = (spread * 195.).round() as u8;
        let mut wings = PathBuilder::new();
        for side in [-1.0_f32, 1.0_f32] {
            let x0 = cx + side * 4.4;
            let x1 = cx + side * (5.9 + 2.2 * spread);
            wings.move_to(x0, by - 2.4);
            wings.quad_to(x1, by + 0.1, x0 + side * (0.8 + 0.9 * spread), by + 3.2);
        }
        if let Some(path) = wings.finish() {
            paint.set_color_rgba8(255, 255, 255, wing_a);
            pixmap.stroke_path(&path, &paint, &round_stroke(1.15), tf, None);
        }
    }
}

/// 绘制细长双向缩放箭头，中心配微圆润锚点珠保持贴纸风格统一；按住时微扩抓稳，小黑模式加薄荷环。
fn draw_resize(pixmap: &mut Pixmap, tf: Transform, angle: f32, pressed: bool, xiaohei: bool) {
    let tf = Transform::from_rotate_at(angle.to_degrees(), HOTSPOT, HOTSPOT).post_concat(tf);
    let span = if pressed { 10.0 } else { 8.5 };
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
        dual_stroke(pixmap, &path, tf, 4.0, 1.9);
    }
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(halo) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 2.65) {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.fill_path(&halo, &paint, FillRule::Winding, tf, None);
    }
    if xiaohei && let Some(ring) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 2.15) {
        paint.set_color_rgba8(106, 224, 158, 240);
        pixmap.stroke_path(&ring, &paint, &round_stroke(0.9), tf, None);
    }
    if let Some(core) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 1.65) {
        paint.set_color_rgba8(24, 24, 26, 255);
        pixmap.fill_path(&core, &paint, FillRule::Winding, tf, None);
    }
    if let Some(glint) = PathBuilder::from_circle(HOTSPOT - 0.45, HOTSPOT - 0.45, 0.55) {
        paint.set_color_rgba8(255, 255, 255, 195);
        pixmap.fill_path(&glint, &paint, FillRule::Winding, tf, None);
    }
}

/// 绘制四向移动小箭头，中心配紧凑圆润枢纽；按住时箭头微扩并轻压中心珠，小黑模式加薄荷环。
fn draw_move(pixmap: &mut Pixmap, tf: Transform, pressed: bool, xiaohei: bool) {
    let span = if pressed { 9.0 } else { 8.0 };
    let bead_scale = if pressed { 0.86 } else { 1.0 };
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
        dual_stroke(pixmap, &path, tf, 3.8, 1.75);
    }
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(halo) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 3.0 * bead_scale) {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.fill_path(&halo, &paint, FillRule::Winding, tf, None);
    }
    if xiaohei && let Some(ring) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 2.4 * bead_scale) {
        paint.set_color_rgba8(106, 224, 158, 240);
        pixmap.stroke_path(&ring, &paint, &round_stroke(0.9), tf, None);
    }
    if let Some(core) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 1.95 * bead_scale) {
        paint.set_color_rgba8(24, 24, 26, 255);
        pixmap.fill_path(&core, &paint, FillRule::Winding, tf, None);
    }
    if let Some(glint) = PathBuilder::from_circle(HOTSPOT - 0.5, HOTSPOT - 0.5, 0.6 * bead_scale) {
        paint.set_color_rgba8(255, 255, 255, 195);
        pixmap.fill_path(&glint, &paint, FillRule::Winding, tf, None);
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

/// 绘制青耳小黑主题加载光标：两颗大小小黑团“嘿咻”带薄荷白弧光绕热点公转。
fn draw_wait_heixiu(pixmap: &mut Pixmap, tf: Transform, time: f32) {
    let orbit_r = 6.2;
    let theta = time * 4.6;
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    // 中心极淡小环保留点击热点可读性。
    if let Some(center) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 2.0) {
        paint.set_color_rgba8(255, 255, 255, 60);
        pixmap.stroke_path(&center, &paint, &round_stroke(0.9), tf, None);
    }
    // 约 140° 的薄荷白拖尾弧光。
    let arc_span = 140.0_f32.to_radians();
    let steps = 16;
    let mut arc = PathBuilder::new();
    for i in 0..=steps {
        let a = theta - arc_span * (1. - i as f32 / steps as f32);
        let (sa, ca) = a.sin_cos();
        let px = HOTSPOT + orbit_r * ca;
        let py = HOTSPOT + orbit_r * sa;
        if i == 0 {
            arc.move_to(px, py);
        } else {
            arc.line_to(px, py);
        }
    }
    if let Some(path) = arc.finish() {
        paint.set_color_rgba8(126, 240, 176, 165);
        pixmap.stroke_path(&path, &paint, &round_stroke(1.8), tf, None);
    }
    // 尾随小号副嘿咻与领跑主嘿咻（白边 + 纯黑圆团）。
    for (angle, r, alpha) in [(theta - 1.05, 2.3_f32, 210_u8), (theta, 3.9_f32, 255_u8)] {
        let (sa, ca) = angle.sin_cos();
        let cx = HOTSPOT + orbit_r * ca;
        let cy = HOTSPOT + orbit_r * sa;
        if let Some(halo) = PathBuilder::from_circle(cx, cy, r + 1.35) {
            paint.set_color_rgba8(255, 255, 255, if alpha == 255 { 248 } else { alpha });
            pixmap.fill_path(&halo, &paint, FillRule::Winding, tf, None);
        }
        if let Some(body) = PathBuilder::from_circle(cx, cy, r) {
            paint.set_color_rgba8(8, 10, 10, alpha);
            pixmap.fill_path(&body, &paint, FillRule::Winding, tf, None);
        }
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

/// 绘制中心留空的细十字准星与外圈极简光学环；点击/按住四臂微收锁定，小黑模式换薄荷环。
fn draw_crosshair(pixmap: &mut Pixmap, tf: Transform, pressed: bool, click: f32, xiaohei: bool) {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(ring) = PathBuilder::from_circle(HOTSPOT, HOTSPOT, 4.5) {
        paint.set_color_rgba8(255, 255, 255, 155);
        pixmap.stroke_path(&ring, &paint, &round_stroke(1.8), tf, None);
        if xiaohei {
            paint.set_color_rgba8(106, 224, 158, 215);
        } else {
            paint.set_color_rgba8(24, 24, 26, 185);
        }
        pixmap.stroke_path(&ring, &paint, &round_stroke(0.85), tf, None);
    }
    let pull = if pressed {
        1.1
    } else {
        1.1 * (click * PI).sin()
    };
    let inner = (2.2 - pull * 0.55).max(1.2);
    let outer = 7.8 - pull;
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
        dual_stroke(pixmap, &path, tf, 3.4, 1.45);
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

        // 小鱼干点击应产生弹跳扭身与暖金碎屑帧差异。
        cursor.set_shape(CursorShape::Text);
        cursor.update(0.05, false, false, false);
        let fish_rest = cursor.pixmap().data().to_vec();
        cursor.pulse_click();
        assert!(cursor.update(0.06, false, false, false));
        assert_ne!(
            cursor.pixmap().data(),
            fish_rest.as_slice(),
            "Text dried fish should animate on click"
        );
    }

    #[test]
    fn liquid_droplet_stretches_spawns_satellite_and_bounces_back() {
        let mut cursor = Cursor::new(1);
        let base = cursor.pixmap().data().to_vec();
        let dt = 1. / 60.;
        let mut t = 0.;

        // 快速甩动应拉长主露珠并在尾部甩出融球小副滴。
        for i in 0..8 {
            t += dt as f64;
            cursor.moved(100. + i as f64 * 24., 100., t);
            cursor.update(dt, false, false, false);
        }
        assert!(
            cursor.stretch > 0.2,
            "fast whip should stretch droplet: {}",
            cursor.stretch
        );
        assert!(
            cursor.lag_offset.0.hypot(cursor.lag_offset.1) > 2.0,
            "fast whip should trail a satellite droplet: {:?}",
            cursor.lag_offset
        );
        assert!(cursor.animating());
        assert_ne!(cursor.pixmap().data(), base.as_slice());

        // 急停后应出现明显果冻压扁回弹，并在 55 帧内完全收敛回圆润静止态。
        let mut min_stretch = cursor.stretch;
        for _ in 0..55 {
            cursor.update(dt, false, false, false);
            min_stretch = min_stretch.min(cursor.stretch);
        }
        assert!(
            min_stretch < -0.02,
            "sudden stop should show jelly squash bounce: {min_stretch}"
        );
        assert!(!cursor.animating());
        assert_eq!(cursor.stretch, 0.);
        assert_eq!(cursor.lag_offset, (0., 0.));
        assert_eq!(cursor.pixmap().data(), base.as_slice());
    }

    #[test]
    fn xiaohei_wait_cursor_renders_orbiting_heixiu() {
        let mut cursor = Cursor::new(1);
        cursor.set_shape(CursorShape::Wait);
        cursor.update(0.05, false, false, false);
        let yarn_wait = cursor.pixmap().data().to_vec();

        cursor.set_xiaohei(true);
        assert!(cursor.update(0.0, false, false, false));
        let heixiu_a = cursor.pixmap().data().to_vec();
        assert_ne!(
            yarn_wait.as_slice(),
            heixiu_a.as_slice(),
            "xiaohei Wait cursor should render orbiting Heixiu instead of yarn ball"
        );

        assert!(cursor.update(0.15, false, false, false));
        let heixiu_b = cursor.pixmap().data().to_vec();
        assert_ne!(
            heixiu_a.as_slice(),
            heixiu_b.as_slice(),
            "xiaohei Wait cursor should animate smoothly over time"
        );
    }

    #[test]
    fn resize_move_crosshair_and_pointer_reflect_pressed_xiaohei_and_60hz_wait() {
        for shape in [
            CursorShape::ResizeEW,
            CursorShape::Move,
            CursorShape::Crosshair,
        ] {
            let mut cursor = Cursor::new(1);
            cursor.set_shape(shape);
            cursor.update(0., false, false, false);
            let idle = cursor.pixmap().data().to_vec();

            cursor.set_pressed(true);
            assert!(cursor.update(0., false, false, false));
            let down = cursor.pixmap().data().to_vec();
            assert_ne!(idle, down, "{shape:?} should respond to press state");

            cursor.set_pressed(false);
            cursor.set_xiaohei(true);
            assert!(cursor.update(0., false, false, false));
            let xh = cursor.pixmap().data().to_vec();
            assert_ne!(idle, xh, "{shape:?} should show xiaohei mint accent");
        }

        let mut pointer = Cursor::new(1);
        pointer.set_shape(CursorShape::Pointer);
        pointer.update(0., false, false, false);
        let p_idle = pointer.pixmap().data().to_vec();
        pointer.pulse_click();
        assert!(pointer.update(0.05, false, false, false));
        assert_ne!(
            p_idle.as_slice(),
            pointer.pixmap().data(),
            "ladybug pointer click should flutter wings visibly"
        );

        let mut wait = Cursor::new(1);
        wait.set_shape(CursorShape::Wait);
        wait.set_xiaohei(true);
        wait.update(0., false, false, false);
        let w0 = wait.pixmap().data().to_vec();
        assert!(
            wait.update(1. / 60., false, false, false),
            "Wait cursor should update at 60Hz"
        );
        assert_ne!(w0.as_slice(), wait.pixmap().data());
    }
}
