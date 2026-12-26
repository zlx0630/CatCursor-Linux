//! 毛线球的滚动、尾线与投影。沿用 CatCursor (MIT) 的几何和阻尼参数。

use std::sync::LazyLock;
use std::time::Instant;

use tiny_skia::{
    FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

/// 原版相机俯角 22°，地面深度和球心高度分别按正弦、余弦投到屏幕纵轴。
const SIN: f64 = 0.374606593415912;
const COS: f64 = 0.9271838545667874;
/// 松手后显示 0.9 秒，其中最后 0.5 秒淡出。
const LIFETIME: f64 = 0.9;

/// 按球面六个分区排列弧线，每次拖动复用相同的单位球面采样。
static THREADS: LazyLock<Vec<Vec<[f64; 3]>>> = LazyLock::new(|| {
    let mut arcs = Vec::with_capacity(30);
    for axis in 0..3 {
        let next = (axis + 1) % 3;
        let last = (axis + 2) % 3;
        for sign in [1.0, -1.0] {
            for band in -2..=2 {
                let offset = band as f64 * 0.27;
                let radius = (1.0 - offset * offset).sqrt();
                let mut arc = Vec::with_capacity(19);
                for sample in -9..=9 {
                    let (sin, cos) = (sample as f64 / 9.0 * 0.86).sin_cos();
                    let mut point = [0.0; 3];
                    point[axis] = sign * radius * cos;
                    point[next] = offset;
                    point[last] = radius * sin;
                    if point[axis].abs() >= offset.abs().max(point[last].abs()) - 0.03 {
                        arc.push(point);
                    }
                }
                arcs.push(arc);
            }
        }
    }
    arcs
});

pub struct Yarn {
    radius: f64,
    /// 物理模拟在地面 (x, z) 平面进行，绘制前才转换成屏幕坐标。
    pos: [f64; 2],
    velocity: [f64; 2],
    bounds: [[f64; 2]; 2],
    rotation: [[f64; 3]; 3],
    tail: [[f64; 2]; 15],
    grip_time: f64,
    /// 上一次拖动时的真实指针位置（屏幕逻辑像素），用于过滤双爪接管导致的虚假加速。
    last_pointer: [f64; 2],
    /// 平滑后的真实指针拖动速度（逻辑像素/秒）。
    drag_speed: f64,
    /// 拖动期间衰减保留的近期峰值拖动速度，用于兼容甩球松手前的短暂停顿。
    peak_speed: f64,
    /// 最近一次有效拖动方向的单位向量（地面坐标系），用于补足短停顿后的滚出方向。
    last_dir: [f64; 2],
    /// 真实松手时刻与渲染步长分开计时，卡顿不会延长毛线球寿命。
    released: Option<Instant>,
    /// 本次松手后保持可见的总时长（秒），追球期间可延长。
    lifetime: f64,
    opacity: f64,
}

impl Yarn {
    /// 指针位置作为初始球心，给白边、阴影及尾线预留碰撞边距。
    pub fn new(x: f64, y: f64, scale: f64, width: f64, height: f64) -> Self {
        let radius = 17.0 * scale;
        let margin = radius + 8.0;
        let z = (y + radius * COS) / SIN;
        Self {
            radius,
            pos: [x, z],
            velocity: [0.0; 2],
            bounds: [
                [margin, (width - margin - radius * 0.4).max(margin)],
                [
                    margin * 1.2 / SIN,
                    (height - radius * 0.6).max(margin * 1.2) / SIN,
                ],
            ],
            rotation: [[0.8, 0.36, 0.48], [-0.6, 0.48, 0.64], [0.0, -0.8, 0.6]],
            tail: std::array::from_fn(|i| {
                [
                    x + i as f64 * radius * 0.2,
                    z + (i as f64 * 0.62).sin() * radius * 0.42,
                ]
            }),
            grip_time: 0.0,
            last_pointer: [x, y],
            drag_speed: 0.0,
            peak_speed: 0.0,
            last_dir: [1.0, 0.0],
            released: None,
            lifetime: LIFETIME,
            opacity: 1.0,
        }
    }

    /// 返回当前球在屏幕上的平面速度，单位为逻辑像素/秒。
    pub fn speed(&self) -> f64 {
        self.velocity[0].hypot(self.velocity[1] * SIN)
    }

    /// 延长松手后的显示时长，追球期间维持完全不透明。
    /// @param now 重新计时的单调时刻
    /// @param lifetime 延长的总存活时长（秒）
    pub fn extend(&mut self, now: Instant, lifetime: f64) {
        self.released = Some(now);
        self.lifetime = lifetime;
        self.opacity = 1.0;
    }

    /// 由猫拍击毛线球，按地面速度施加冲量并重新计算存活时长。
    /// @param vx 地面横向速度（逻辑像素/秒）
    /// @param vz 地面纵向速度（地面单位/秒）
    /// @param now 拍击生效的单调时刻
    /// @param lifetime 拍击后毛线球存活时长（秒）
    pub fn bat(&mut self, vx: f64, vz: f64, now: Instant, lifetime: f64) {
        let speed = vx.hypot(vz);
        let factor = if speed > 1100.0 { 1100.0 / speed } else { 1.0 };
        self.velocity = [vx * factor, vz * factor];
        self.released = Some(now);
        self.lifetime = lifetime;
        self.opacity = 1.0;
    }

    /// 取消追球时缩短剩余寿命，使毛线球在最多 0.5 秒内平滑淡出。
    /// @param now 触发淡出的单调时刻
    pub fn fade(&mut self, now: Instant) {
        if let Some(released) = self.released {
            let elapsed = now.saturating_duration_since(released).as_secs_f64();
            self.lifetime = self.lifetime.min(elapsed + 0.5);
        }
    }

    /// 判断松手时是否满足追球速度（兼容甩动后短暂停顿），满足则延长球寿命。
    /// @param now 松手的单调时刻
    /// @param lifetime 追球期间保持可见的时长（秒）
    /// @return 是否成功启动追球
    pub fn launch_fetch(&mut self, now: Instant, lifetime: f64) -> bool {
        if self.drag_speed < 145.0 && self.peak_speed < 185.0 {
            return false;
        }
        if self.speed() < 180.0 {
            self.velocity = [self.last_dir[0] * 360.0, self.last_dir[1] * 360.0];
        }
        self.extend(now, lifetime);
        true
    }

    /// 获取当前球心在屏幕内的逻辑坐标。
    pub fn center(&self) -> (f64, f64) {
        (self.pos[0], self.pos[1] * SIN - self.radius * COS)
    }

    /// 返回原版 grab 的前爪高度（骨骼单位）和指针到地面的垂直偏移（逻辑像素）。
    pub fn grab(&self, scale: f64) -> (f64, f64) {
        (self.radius * 1.45 / scale, self.radius * COS)
    }

    /// grip 为控制器给出的双爪地面投影及抓取权重，yaw 是最终姿态朝向（弧度）。
    pub fn carry(&mut self, x: f64, y: f64, grip: Option<(f64, f64, f64)>, yaw: f64, dt: f64) {
        // 1. 未追上时球心贴近指针，抓住后平滑移到双爪前方 0.85 个半径处。
        let (gx, gy, weight) = grip.unwrap_or_default();
        let (sin, cos) = yaw.sin_cos();
        let floor = y + self.radius * COS;
        let target = [
            x + weight * (gx + sin * self.radius * 0.85 - x),
            (floor + weight * (gy + cos * self.radius * 0.85 * SIN - floor)) / SIN,
        ];

        // 2. 前 0.3 秒逐步跟紧目标，同时用实际滚动距离估计松手时的惯性。
        let dt = dt.clamp(0.001, 0.05);
        self.grip_time += dt;
        let blend = (1.0 - (-dt / 0.035).exp()).max((self.grip_time / 0.3).min(1.0));
        let smoothing = 1.0 - (-dt / 0.06).exp();
        let delta = std::array::from_fn(|i| (target[i] - self.pos[i]) * blend);
        self.roll(delta);
        for (i, distance) in delta.into_iter().enumerate() {
            self.pos[i] += distance;
            self.velocity[i] += (distance / dt.max(0.004) - self.velocity[i]) * smoothing;
        }
        // 只统计真实指针拖动速度，避免猫爪接管毛线球时被误判成快速甩球。
        let (px, py) = (x - self.last_pointer[0], y - self.last_pointer[1]);
        self.last_pointer = [x, y];
        self.drag_speed += (px.hypot(py) / dt.max(0.004) - self.drag_speed) * smoothing;
        self.peak_speed = (self.peak_speed * (-dt / 0.15).exp()).max(self.drag_speed);
        let (gx, gz) = (px, py / SIN);
        let dist = gx.hypot(gz);
        if dist > 0.5 {
            self.last_dir = [gx / dist, gz / dist];
        }
    }

    /// 过滤轻微抖动并限制快速甩动的初速度，避免首帧飞出显示器。
    pub fn release(&mut self, now: Instant) {
        let speed = self.velocity[0].hypot(self.velocity[1]);
        let factor = if speed < 60.0 {
            0.0
        } else {
            (1100.0 / speed).min(1.0)
        };
        self.velocity = self.velocity.map(|v| v * factor);
        self.released = Some(now);
    }

    /// 根据无滑动滚动距离计算旋转，转轴在地面内并垂直于位移。
    fn roll(&mut self, [dx, dz]: [f64; 2]) {
        let distance = dx.hypot(dz);
        if distance < 0.0001 {
            return;
        }
        let (x, z) = (dz / distance, -dx / distance);
        let (s, c) = (distance / self.radius).sin_cos();
        let v = 1.0 - c;
        let delta = [
            [v * x * x + c, -s * z, v * x * z],
            [s * z, c, -s * x],
            [v * x * z, s * x, v * z * z + c],
        ];
        let [a, b, c] = self.rotation;
        self.rotation =
            delta.map(|[x, y, z]| std::array::from_fn(|i| x * a[i] + y * b[i] + z * c[i]));
    }

    /// 松手后按阻尼及摩擦减速，在屏幕边缘弹回。已被拖到边缘外时平滑回收。
    fn coast(&mut self, dt: f64) {
        let speed = self.velocity[0].hypot(self.velocity[1]);
        let friction = if speed > 0.0 {
            ((-1.05 * dt).exp() - 46.0 * dt / speed).max(0.0)
        } else {
            0.0
        };
        let mut delta = [0.0; 2];
        for (i, displacement) in delta.iter_mut().enumerate() {
            let [min, max] = self.bounds[i];
            let p = &mut self.pos[i];
            let v = &mut self.velocity[i];
            let offset = p.clamp(min, max) - *p;
            if offset != 0.0 {
                *p += if offset.abs() < 0.5 {
                    offset
                } else {
                    offset * (1.0 - (-dt / 0.09).exp())
                };
                *v = 0.0;
                continue;
            }
            *v *= friction;
            *displacement = *v * dt;
            *p += *displacement;
            if *p < min || *p > max {
                *p = p.clamp(min, max);
                *v *= -0.72;
            }
        }
        self.roll(delta);
    }

    /// 推进一帧，dt 单位为秒。淡出结束返回 false，通知调用方移除窗口。
    pub fn step(&mut self, dt: f64, now: Instant) -> bool {
        // 1. 拖动时球心由 carry 控制，仅松手后计算惯性。
        if let Some(released) = self.released {
            let elapsed = now.saturating_duration_since(released).as_secs_f64();
            if elapsed >= self.lifetime {
                return false;
            }
            self.opacity = ((self.lifetime - elapsed) / 0.5).min(1.0);
            self.coast(dt.clamp(0.001, 0.05));
        }

        // 2. 从根部逐段限制最大长度，拖动时保留尾线的自然弯折。
        let mut prev = self.pos;
        let mut length = self.radius * 0.55;
        for (i, point) in self.tail.iter_mut().enumerate() {
            let dx = point[0] - prev[0];
            let dz = point[1] - prev[1];
            let distance = dx.hypot(dz);
            if distance > length {
                let bend = (distance - length).min(length) * 0.5 * (i as f64 * 0.75).sin();
                point[0] = prev[0] + (dx * length - dz * bend) / distance;
                point[1] = prev[1] + (dz * length + dx * bend) / distance;
            }
            prev = *point;
            length = self.radius * 0.24;
        }
        true
    }

    /// 只连结朝向相机的球面采样点，隐藏背面的缠线。
    fn threads(&self, cx: f32, cy: f32) -> Path {
        let mut path = PathBuilder::new();
        for arc in THREADS.iter() {
            let mut drawing = false;
            for &[x, y, z] in arc {
                let [u, v, w] = self.rotation.map(|[a, b, c]| a * x + b * y + c * z);
                if w * COS + v * SIN < 0.0 {
                    drawing = false;
                    continue;
                }
                let sx = cx + (u * self.radius) as f32;
                let sy = cy + ((w * SIN - v * COS) * self.radius) as f32;
                if drawing {
                    path.line_to(sx, sy);
                } else {
                    path.move_to(sx, sy);
                    drawing = true;
                }
            }
        }
        path.finish().unwrap()
    }

    /// 返回屏幕内逻辑左上角及物理尺寸的预乘 RGBA 图像。
    pub fn draw(&self, dpr: u32) -> (i32, i32, Pixmap) {
        // 1. 以球心为基准固定窗口大小，能容纳完全拉直的尾线，避免逐帧调整缓冲区。
        let (x, y) = self.center();
        let half_w = (self.radius * 5.0).ceil() as i32 + 6;
        let half_h = (self.radius * 3.0).ceil() as i32 + 6;
        let left = x.round() as i32 - half_w;
        let top = y.round() as i32 - half_h;
        let (cx, cy) = ((x - left as f64) as f32, (y - top as f64) as f32);
        let r = self.radius as f32;
        let floor = cy + r * COS as f32;
        let mut image = Pixmap::new(2 * half_w as u32 * dpr, 2 * half_h as u32 * dpr).unwrap();
        let transform = Transform::from_scale(dpr as f32, dpr as f32);
        let mut paint = Paint::default();
        let mut stroke = Stroke {
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };

        // 2. 逐层叠加椭圆阴影，尾线用相邻节点的中点拼接二次曲线。
        // 原版 Canvas 以 0.03 的透明度叠六层。预先合成各层的 8 位透明度，
        // 避免 tiny-skia 每层取整后把最深处从 42 加深到 46。
        paint.blend_mode = tiny_skia::BlendMode::Source;
        for (i, alpha) in [8, 15, 22, 29, 36, 42].into_iter().enumerate() {
            paint.set_color_rgba8(0, 0, 0, alpha);
            let w = r * (1.22 - i as f32 * 0.12);
            let h = w * SIN as f32;
            let rect =
                Rect::from_xywh(cx + r * 0.5 - w, floor + r * 0.1 - h, w * 2.0, h * 2.0).unwrap();
            let shadow = PathBuilder::from_oval(rect).unwrap();
            image.fill_path(&shadow, &paint, FillRule::Winding, transform, None);
        }
        paint.blend_mode = tiny_skia::BlendMode::SourceOver;
        let mut tail = PathBuilder::new();
        tail.move_to(cx, floor - 2.0);
        let points = self.tail.map(|[x, z]| {
            (
                (x - left as f64) as f32,
                (z * SIN - top as f64) as f32 - 1.5,
            )
        });
        for pair in points.windows(2) {
            let (x, y) = pair[0];
            tail.quad_to(x, y, (x + pair[1].0) * 0.5, (y + pair[1].1) * 0.5);
        }
        let &(end_x, end_y) = points.last().unwrap();
        tail.line_to(end_x, end_y);
        let tail = tail.finish().unwrap();

        // 3. 白边先画，金色球面再覆盖，缠线只在球面内可见。
        let ball = PathBuilder::from_circle(cx, cy, r).unwrap();
        let outline = PathBuilder::from_circle(cx, cy, r + 3.4).unwrap();
        for (circle, color, extra) in [
            (&outline, [246, 246, 243], 5.0),
            (&ball, [233, 181, 58], 0.0),
        ] {
            paint.set_color_rgba8(color[0], color[1], color[2], 255);
            stroke.width = r * 0.135 + extra;
            image.stroke_path(&tail, &paint, &stroke, transform, None);
            image.fill_path(circle, &paint, FillRule::Winding, transform, None);
        }
        let mut mask = Mask::new(image.width(), image.height()).unwrap();
        mask.fill_path(&ball, FillRule::Winding, true, transform);
        paint.set_color_rgba8(185, 135, 23, 255);
        stroke.width = (r * 0.085).max(1.3);
        image.stroke_path(
            &self.threads(cx, cy),
            &paint,
            &stroke,
            transform,
            Some(&mask),
        );

        // 4. 合成后统一调整预乘颜色和透明度，避免层叠处淡出不一致。
        if self.opacity < 1.0 {
            let factor = (self.opacity * 65536.0).round() as u32;
            for channel in image.data_mut() {
                *channel = ((*channel as u32 * factor + 32768) >> 16) as u8;
            }
        }
        (left, top, image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn grip_follows_both_paws_and_preserves_roll_after_release() {
        let mut ball = Yarn::new(120.0, 80.0, 0.78, 340.0, 220.0);
        let now = Instant::now();
        let dt = 1.0 / 60.0;
        let (height, dy) = ball.grab(0.78);
        assert!((height - 24.65).abs() < 1e-6);
        assert!((dy - 12.2944579).abs() < 1e-6);

        // 对照原版 desktop.js 的 drawYarn，控制器逐帧靠近指针并转身。
        for i in 1..=24 {
            let t = i as f64;
            let grip = (120. + t * 4., 90. + t * 2., t / 24.);
            ball.carry(120. + t * 6., 80. + t * 3., Some(grip), t * 0.055, dt);
            assert!(ball.step(dt, now));
        }
        let (x, y) = ball.center();
        assert!((x - 226.9183879).abs() < 1e-6);
        assert!((y - 126.7533862).abs() < 1e-6);
        let (_, _, frame) = ball.draw(2);
        for rgba in [
            [246, 246, 243, 255],
            [233, 181, 58, 255],
            [185, 135, 23, 255],
            [0, 0, 0, 42],
        ] {
            assert!(frame.data().chunks_exact(4).any(|pixel| pixel == rgba));
        }

        ball.release(now);
        for i in 1..=24 {
            assert!(ball.step(dt, now + Duration::from_secs_f64(i as f64 * dt)));
        }
        let (x, y) = ball.center();
        assert!((x - 288.6346858).abs() < 1e-6);
        assert!((y - 147.9867845).abs() < 1e-6);
        assert!((ball.rotation[0][0] - 0.7920133).abs() < 1e-6);
        assert!((ball.tail[14][0] - 258.0570338).abs() < 1e-6);
    }

    #[test]
    fn throw_matches_original_after_two_edge_bounces() {
        let mut ball = Yarn::new(120.0, 80.0, 0.78, 340.0, 220.0);
        let now = Instant::now();
        let dt = 1.0 / 60.0;
        for i in 1..=24 {
            ball.carry(120.0 + i as f64 * 6.0, 80.0 + i as f64 * 3.0, None, 0., dt);
            assert!(ball.step(dt, now));
        }
        ball.release(now);
        for i in 1..=24 {
            assert!(ball.step(dt, now + Duration::from_secs_f64(i as f64 * dt)));
        }
        // 同样的轨迹运行原版 yarn.js，核对位置、球面旋转和末端线头。
        let (x, y) = ball.center();
        assert!((x - 265.6962595).abs() < 1e-6);
        assert!((y - 192.5615165).abs() < 1e-6);
        assert!((ball.rotation[0][0] - 0.3995872).abs() < 1e-6);
        assert!((ball.tail[14][0] - 297.5635219).abs() < 1e-6);
        assert!(ball.step(dt, now + Duration::from_millis(650)));
        let (left, top, image) = ball.draw(2);
        let (x, y) = ball.center();
        let pixel = image
            .pixel(
                ((x - left as f64) * 2.0) as u32,
                ((y - top as f64) * 2.0) as u32,
            )
            .unwrap();
        assert_eq!(pixel.alpha(), 128);
        assert!(!ball.step(dt, now + Duration::from_millis(900)));
    }

    #[test]
    fn fetch_extend_bat_and_fade_control_velocity_and_lifetime() {
        let mut ball = Yarn::new(200.0, 120.0, 0.78, 800.0, 600.0);
        let now = Instant::now();
        let dt = 1.0 / 60.0;
        for i in 1..=12 {
            ball.carry(200.0 + i as f64 * 12.0, 120.0, None, 0.0, dt);
            assert!(ball.step(dt, now));
        }
        ball.release(now);
        assert!(ball.speed() > 220.0);

        // 1. 延长寿命后超过默认 0.9 秒仍应完全不透明。
        ball.extend(now, 3.0);
        let later = now + Duration::from_millis(1200);
        assert!(ball.step(dt, later));
        assert_eq!(ball.opacity, 1.0);

        // 2. 拍击速度会被限制到 1100，随后继续滚动。
        ball.bat(2000.0, 0.0, later, 1.5);
        assert!((ball.velocity[0] - 1100.0).abs() < 1e-6);
        let before = ball.center().0;
        assert!(ball.step(dt, later + Duration::from_millis(100)));
        assert!(ball.center().0 > before);

        // 3. 提前淡出时最多再保留 0.5 秒。
        let cancel_at = later + Duration::from_millis(150);
        ball.fade(cancel_at);
        assert!(ball.step(dt, cancel_at + Duration::from_millis(250)));
        assert!((ball.opacity - 0.5).abs() < 1e-6);
        assert!(!ball.step(dt, cancel_at + Duration::from_millis(500)));

        // 4. 甩球后短暂停顿仍可用峰值速度触发追球，缓慢拖动不会触发。
        let mut paused = Yarn::new(200.0, 120.0, 0.78, 800.0, 600.0);
        for i in 1..=12 {
            paused.carry(200.0 + i as f64 * 12.0, 120.0, None, 0.0, dt);
        }
        for _ in 0..8 {
            paused.carry(344.0, 120.0, None, 0.0, dt);
        }
        paused.release(now);
        assert!(paused.speed() < 145.0);
        assert!(paused.launch_fetch(now, 3.4));
        assert!(paused.speed() >= 300.0);

        let mut slow = Yarn::new(200.0, 120.0, 0.78, 800.0, 600.0);
        for i in 1..=12 {
            slow.carry(200.0 + i as f64 * 1.5, 120.0, None, 0.0, dt);
        }
        slow.release(now);
        assert!(!slow.launch_fetch(now, 3.4));
    }
}
