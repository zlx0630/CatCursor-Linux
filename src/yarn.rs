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
    /// 真实松手时刻与渲染步长分开计时，卡顿不会延长毛线球寿命。
    released: Option<Instant>,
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
            released: None,
            opacity: 1.0,
        }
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
            if elapsed >= LIFETIME {
                return false;
            }
            self.opacity = ((LIFETIME - elapsed) / 0.5).min(1.0);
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
}
