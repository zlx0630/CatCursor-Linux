//! 以屏幕空间胶囊体连接骨骼，按像素深度决定四肢、尾巴和头部的遮挡。
use crate::rig::{COS, Heixiu, PawPrint, PawPrintKind, Point, Portal, Pose, Prop, SIN, XiaoheiMood};
use std::f32::consts::{PI, TAU};
use std::sync::LazyLock;
use tiny_skia::{
    BlendMode, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke,
    Transform,
};

mod face;

pub const SIDE: u32 = 256;
pub const ORIGIN: (i32, i32) = (128, 158);
const WHITE: u32 = 0xf6f6f3;
const AMBER: u32 = 0xeab73c;
const STRIPE: u32 = 0xc55f14;
const DARK: u32 = 0x4a1f06;
const HEAD: u8 = 6;

#[derive(Clone, Copy)]
struct Pixel {
    distance: f32,
    depth: f32,
    part: u8,
    stripe: f32,
}
const EMPTY: Pixel = Pixel {
    distance: 100.,
    depth: -1000.,
    part: 0,
    stripe: 0.,
};

static STAR_PATH: LazyLock<Path> = LazyLock::new(|| {
    let mut star = PathBuilder::new();
    star.move_to(0., -1.);
    for i in 1..10 {
        let (sin, cos) = (TAU * i as f32 / 10.).sin_cos();
        let r = if i % 2 == 0 { 1. } else { 0.52 };
        star.line_to(r * sin, -r * cos);
    }
    star.close();
    star.finish().unwrap()
});

static HEART_PATH: LazyLock<Path> = LazyLock::new(|| {
    let mut heart = PathBuilder::new();
    heart.move_to(0., 1.);
    heart.cubic_to(-1.5, -0.05, -1.15, -1.15, -0.5, -1.05);
    heart.cubic_to(-0.2, -1., 0., -0.75, 0., -0.5);
    heart.cubic_to(0., -0.75, 0.2, -1., 0.5, -1.05);
    heart.cubic_to(1.15, -1.15, 1.5, -0.05, 0., 1.);
    heart.close();
    heart.finish().unwrap()
});

/// 按原版平滑曲线进入或退出特效，避免相位回绕时闪烁。
fn smooth(t: f32, start: f32, end: f32) -> f32 {
    let u = ((t - start) / (end - start)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

pub struct Renderer {
    /// 猫图层的整体不透明度，范围 0 到 1。
    /// 仅在所有绘制完成后应用一次，避免重叠处变深。
    pub opacity: f32,
    image: Pixmap,
    /// 距离和深度复用同一片小画布，静止时不创建新图层。
    pixels: Vec<Pixel>,
    scale: f32,
    orange: bool,
    xiaohei: bool,
    bounds: [usize; 4],
    /// 上一帧为纯猫体（无广域特效）时的脏矩形清零范围；`None` 表示下帧需整张画布清零。
    clear_rect: Option<[usize; 4]>,
}

impl Renderer {
    pub fn new(dpr: u32) -> Self {
        let side = SIDE * dpr;
        Self {
            image: Pixmap::new(side, side).unwrap(),
            opacity: 1.,
            pixels: vec![EMPTY; (side * side) as usize],
            scale: 1.,
            orange: false,
            xiaohei: false,
            bounds: [0; 4],
            clear_rect: None,
        }
    }

    /// 切换青耳小黑（罗小黑猫形态风）渲染样式。
    pub fn set_xiaohei(&mut self, enabled: bool) {
        self.xiaohei = enabled;
    }

    /// 在两关节间插值半径，描边只取整体轮廓，避免每个骨节都出现一圈白边。
    fn bone(&mut self, part: u8, a: Point, b: Point, r: f32, end: f32, striped: bool) {
        let s = self.scale;
        let n = self.image.width() as usize;
        let dpr = n as f32 / SIDE as f32;
        let margin = r.max(end) + (5. * s).max(4.2 * dpr) + 1.;
        let outline = (3.1 * s).max(2.35 * dpr);
        let softness = if part == 5 { 0.6 } else { 2.6 } * s;
        let x0 = ((a.0.min(b.0) - margin) as usize).min(n);
        let x1 = ((a.0.max(b.0) + margin).ceil() as usize).min(n);
        let y0 = ((a.1.min(b.1) - margin) as usize).min(n);
        let y1 = ((a.1.max(b.1) + margin).ceil() as usize).min(n);
        self.bounds[0] = self.bounds[0].min(x0);
        self.bounds[1] = self.bounds[1].min(y0);
        self.bounds[2] = self.bounds[2].max(x1);
        self.bounds[3] = self.bounds[3].max(y1);
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let inverse = 1. / (dx * dx + dy * dy).max(0.0001);
        let (tx, ty) = (dx * inverse, dy * inverse);
        // 不等半径的两个截面沿公共切线连接，避免耳郭和小腿出现折角。
        let slope = (end - r) / (dx * dx + dy * dy - (end - r).powi(2)).max(0.00001).sqrt();
        for y in y0..y1 {
            let v = y as f32 + 0.5 - a.1;
            for (i, pixel) in self.pixels[y * n + x0..y * n + x1].iter_mut().enumerate() {
                let u = (x0 + i) as f32 + 0.5 - a.0;
                let t = (u * tx + v * ty + (u * ty - v * tx).abs() * slope).clamp(0., 1.);
                let radius = r + (end - r) * t;
                let (x, y) = (u - dx * t, v - dy * t);
                let d2 = x * x + y * y;
                let max_d = radius + outline + softness + 2.0 * dpr;
                if d2 > max_d * max_d {
                    continue;
                }
                let d = d2.sqrt() - radius;
                // 平滑合并相交的轮廓，同时保留深度较近的部位用于上色。
                let h = (softness - (pixel.distance - d).abs()).max(0.);
                pixel.distance = pixel.distance.min(d) - h * h * (0.25 / softness);
                if d > 0.6 {
                    continue;
                }
                let depth = a.2 + (b.2 - a.2) * t + (radius * radius - d2).max(0.).sqrt();
                if depth > pixel.depth {
                    pixel.depth = depth;
                    pixel.part = part;
                    if self.orange && striped {
                        let band = 0.28 - (t - 0.5).abs();
                        pixel.stripe = (band * 7. * s + 0.4).clamp(0., 1.);
                    } else {
                        pixel.stripe = 0.;
                    }
                }
            }
        }
    }

    /// 依躯干或腿部曲面绘制逐渐变细的环纹，遮挡处截断。
    fn bands(&mut self, j: &[Point; 43], spine: Point, radii: [f32; 3], up: f32) {
        let unit = |p: Point| {
            let len = (p.0 * p.0 + p.1 * p.1 + p.2 * p.2).sqrt().max(1e-6);
            Point(p.0 / len, p.1 / len, p.2 / len)
        };
        let side = unit(j[10].along(j[15], -1.));
        let horizontal = Point(-side.1 * SIN - side.2 * COS, side.0 * SIN, side.0 * COS);
        let s = self.scale;
        let n = self.image.width() as usize;
        let mut band =
            |points: [Point; 3], rs: [f32; 3], axis: Point, t: f32, arc: f32, width: f32| {
                let [a, b, c] = points;
                let left = a.mix(b, t);
                let right = b.mix(c, t);
                let center = left.mix(right, t);
                let tangent = unit(right.along(left, -1.));
                let dot = tangent.0 * axis.0 + tangent.1 * axis.1 + tangent.2 * axis.2;
                let x = unit(axis.along(tangent, -dot));
                let y = Point(
                    tangent.1 * x.2 - tangent.2 * x.1,
                    tangent.2 * x.0 - tangent.0 * x.2,
                    tangent.0 * x.1 - tangent.1 * x.0,
                );
                let r = rs[0] * (1. - t).powi(2) + 2. * rs[1] * t * (1. - t) + rs[2] * t * t;
                let mut path = PathBuilder::new();
                let mut other = [Point::default(); 17];
                let mut count = 0;
                for i in 0..17 {
                    let u = i as f32 / 8. - 1.;
                    let (v, w) = (arc * u).sin_cos();
                    if x.2 * w + y.2 * v < -0.12 {
                        continue;
                    }
                    let p = center.along(x, r * w).along(y, r * v);
                    let (px, py) = (p.0 as usize, p.1 as usize);
                    if px >= n || py >= n {
                        continue;
                    }
                    let pixel = self.pixels[py * n + px];
                    if pixel.depth > p.2 + 3. * s || pixel.distance > 0. || pixel.part == HEAD {
                        continue;
                    }
                    let extent = width * s * (1. - u * u).powf(0.6);
                    let q = p.along(tangent, extent);
                    if count == 0 {
                        path.move_to(q.0, q.1)
                    } else {
                        path.line_to(q.0, q.1)
                    }
                    other[count] = p.along(tangent, -extent);
                    count += 1;
                }
                if count >= 3 {
                    for p in other[..count].iter().rev() {
                        path.line_to(p.0, p.1)
                    }
                    path.close();
                    self.fill(path, STRIPE, 1.);
                }
            };
        let back = Point(0., -COS, SIN).mix(horizontal.along(horizontal, -2.), up);
        for (t, arc, width) in [
            (-0.02, 1.5, 1.9),
            (0.24, 1.95, 2.1),
            (0.49, 1.5, 2.1),
            (0.74, 1.95, 2.1),
            (0.98, 1.45, 1.9),
        ] {
            band([j[0], spine, j[2]], radii, back, t, arc, width);
        }
        for k in [10, 15, 20, 25] {
            let hip = j[k].mix(j[if k < 20 { 2 } else { 0 }], 0.22);
            let ctl = j[k].mix(j[k + 2], 0.5).mix(j[k + 1], 1.7);
            let rs = if k < 20 {
                [7.4, 6.4, 5.1]
            } else {
                [8.6 + 3.4 * up, 7.2 + 2.3 * up, 5.1]
            };
            let outward = horizontal.along(side, if k % 10 == 0 { 1. / 0.35 } else { -1. / 0.35 });
            for t in [0.56, 0.86] {
                band(
                    [hip, ctl, j[k + 2]],
                    rs.map(|r| r * s),
                    outward,
                    t,
                    1.35,
                    1.35,
                );
            }
        }
    }

    /// 从相机投影的椭球协方差求头部轮廓和前表面深度，头部侧转时保持正确宽高。
    fn skull(&mut self, j: &[Point; 43]) {
        let axes = if self.xiaohei {
            [(j[7], 29.0), (j[8], 22.0), (j[9], 22.5)]
        } else {
            [(j[7], 26.), (j[8], 20.), (j[9], 21.5)]
        };
        let (mut a, mut b, mut c, mut d, mut e, mut f) = (0., 0., 0., 0., 0., 0.);
        for (Point(x, y, z), r) in axes {
            a += x * x * r * r;
            b += x * y * r * r;
            c += y * y * r * r;
            d += x * z * r * r;
            e += y * z * r * r;
            f += z * z * r * r;
        }
        let inv = 1. / (a * c - b * b).max(1e-5);
        let (dx, dy) = ((c * d - b * e) * inv, (a * e - b * d) * inv);
        let depth = (f - d * dx - e * dy).max(0.);
        let r = ((a + c) * 0.5).sqrt();
        let head = j[4];
        let n = self.image.width() as usize;
        let dpr = n as f32 / SIDE as f32;
        let margin = (5. * self.scale).max(4.2 * dpr) + 1.;
        let x0 = ((head.0 - a.sqrt() - margin) as usize).min(n);
        let x1 = ((head.0 + a.sqrt() + margin) as usize).min(n);
        let y0 = ((head.1 - c.sqrt() - margin) as usize).min(n);
        let y1 = ((head.1 + c.sqrt() + margin) as usize).min(n);
        self.bounds[0] = self.bounds[0].min(x0);
        self.bounds[1] = self.bounds[1].min(y0);
        self.bounds[2] = self.bounds[2].max(x1);
        self.bounds[3] = self.bounds[3].max(y1);
        for y in y0..y1 {
            let v = y as f32 + 0.5 - head.1;
            for (i, p) in self.pixels[y * n + x0..y * n + x1].iter_mut().enumerate() {
                let u = (x0 + i) as f32 + 0.5 - head.0;
                let q = ((c * u - 2. * b * v) * u + a * v * v) * inv;
                let distance = (q.sqrt() - 1.) * r;
                let h = (4. * self.scale - (p.distance - distance).abs()).max(0.);
                p.distance = p.distance.min(distance) - h * h / (16. * self.scale);
                if distance > 0.6 {
                    continue;
                }
                let z = head.2 + u * dx + v * dy + ((1. - q) * depth).max(0.).sqrt();
                if z > p.depth {
                    p.depth = z;
                    p.part = HEAD;
                    p.stripe = 0.;
                }
            }
        }
    }

    /// 沿肢体中心线插值关节和半径。
    fn curve(&mut self, part: u8, p: [Point; 3], r: [f32; 3]) {
        let mut prev = p[0];
        let mut radius = r[0];
        for i in 1..=4 {
            let t = i as f32 * 0.25;
            let next = p[0].mix(p[1], t).mix(p[1].mix(p[2], t), t);
            let end = (1. - t).powi(2) * r[0] + 2. * (1. - t) * t * r[1] + t * t * r[2];
            self.bone(part, prev, next, radius, end, false);
            prev = next;
            radius = end;
        }
    }

    /// 按各关节离地高度投影，越高的部分阴影越分散。
    fn shadow(&mut self, j: &[Point; 43], pose: &Pose, dpr: f32) {
        let s = self.scale;
        let ground = ORIGIN.1 as f32 * dpr;
        let origin = ORIGIN.0 as f32 * dpr;
        let root_h = pose.shape[2].max(0.);
        let air = (root_h / 28.0).clamp(0., 1.);
        let scale = pose.shape[9] * (1. - 0.24 * air);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color_rgba8(0, 0, 0, (5.4 * pose.shape[8] * (1. - 0.45 * air)) as u8);
        for layer in 0..8 {
            let mut path = PathBuilder::new();
            for (index, radius) in [
                (0, 15.),
                (1, 15.),
                (2, 15.),
                (4, 19.),
                (13, 6.),
                (18, 6.),
                (23, 6.),
                (28, 6.),
                (31, 4.),
                (34, 3.5),
                (37, 3.),
                (40, 2.),
            ] {
                let p = j[index];
                let h = ((p.2 * SIN - (p.1 - ground) * COS) / s).max(0.);
                let shift = 34. * (1. - (-h / 34.).exp()) * s;
                let x = origin + (p.0 - origin + shift * 0.34) * scale;
                let y = ground + ((p.1 - ground) * SIN + p.2 * COS + shift * 0.13) * SIN * scale;
                let w = s * (radius * scale + (-4.5 + 9. * layer as f32 / 7.) * (0.55 + h / 38.));
                if w > 0.3
                    && let Some(rect) =
                        tiny_skia::Rect::from_xywh(x - w, y - w * SIN, 2. * w, 2. * w * SIN)
                {
                    path.push_oval(rect);
                }
            }
            if let Some(path) = path.finish() {
                self.image.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    /// 合成预乘透明像素，异色的细边只出现在不同肢体的交界处并随深度差平滑过渡。
    fn shade(&mut self) {
        let n = self.image.width() as usize;
        let dpr = n as f32 / SIDE as f32;
        let [left, top, right, bottom] = self.bounds;
        let data = self.image.data_mut();
        let fur = if self.orange { 0xee8e35 } else { 0x050505 };
        let rim = if self.orange {
            0xb4520f
        } else if self.xiaohei {
            0x222926
        } else {
            0x2a2d32
        };
        let outline = (3.1 * self.scale).max(2.35 * dpr);
        let aa = (0.65 * dpr).max(0.55);
        let max_dist = outline + 0.5 * aa;
        let unpack = |c: u32| -> [f32; 3] {
            [
                ((c >> 16) & 255) as f32,
                ((c >> 8) & 255) as f32,
                (c & 255) as f32,
            ]
        };
        let white_rgb = unpack(WHITE);
        let fur_rgb = unpack(fur);
        let rim_rgb = unpack(rim);
        let stripe_rgb = unpack(STRIPE);
        let rim_lo = 6. * self.scale;
        let rim_hi = 11. * self.scale;
        for y in top..bottom {
            for x in left..right {
                let i = y * n + x;
                let p = self.pixels[i];
                if p.distance >= max_dist {
                    continue;
                }
                let alpha = ((outline - p.distance) / aa + 0.5).clamp(0., 1.);
                if alpha == 0. {
                    continue;
                }
                let depth_diff = (p.depth - self.pixels[i.saturating_sub(n)].depth).abs();
                let seam = p.part != 0
                    && p.part != HEAD
                    && p.part != 5
                    && (self.pixels[i.saturating_sub(1)].part != p.part
                        || self.pixels[i.saturating_sub(n)].part != p.part);
                let rim_w = if seam {
                    smooth(depth_diff, rim_lo, rim_hi) * smooth(-p.distance, 1.0, 2.2)
                } else {
                    0.
                };
                let mix = ((-p.distance) / aa + 0.5).clamp(0., 1.);
                let dst = &mut data[4 * i..4 * i + 4];
                let old = dst[3] as f32;
                let out_a = (255. * alpha + old * (1. - alpha)).round().min(255.);
                for c in 0..3 {
                    let a = white_rgb[c];
                    let mut b = fur_rgb[c] + (rim_rgb[c] - fur_rgb[c]) * rim_w;
                    if p.stripe > 0. {
                        b += (stripe_rgb[c] - b) * p.stripe;
                    }
                    let src = (a + (b - a) * mix) * alpha;
                    dst[c] = (src + dst[c] as f32 * (1. - alpha))
                        .round()
                        .min(out_a) as u8;
                }
                dst[3] = out_a as u8;
            }
        }
    }

    /// 将输入姿势映射到固定大小的透明画布，位置仍由桌面图层控制。
    pub fn draw(
        &mut self,
        pose: &Pose,
        scale: f64,
        orange: bool,
        voice_time: f32,
        view: (f32, f32, f32),
    ) -> &Pixmap {
        let n = self.image.width() as usize;
        let dpr = n as f32 / SIDE as f32;
        let s = scale as f32 * dpr;
        self.scale = s;
        self.orange = orange;
        let [l, t, r, b] = self.bounds;
        for row in t..b {
            self.pixels[row * n + l..row * n + r].fill(EMPTY);
        }
        self.bounds = [n, n, 0, 0];
        if let Some([cl, ct, cr, cb]) = self.clear_rect {
            let data = self.image.data_mut();
            for row in ct..cb {
                data[(row * n + cl) * 4..(row * n + cr) * 4].fill(0);
            }
        } else {
            self.image.data_mut().fill(0);
        }

        // 1. 局部方向轴只缩放，关节位置还要平移到画布原点。
        let mut j = pose.joints;
        for (i, p) in j.iter_mut().enumerate() {
            *p = Point(p.0 * s, p.1 * s, p.2 * s);
            if !(7..10).contains(&i) {
                p.0 += ORIGIN.0 as f32 * dpr;
                p.1 += ORIGIN.1 as f32 * dpr;
            }
        }
        self.shadow(&j, pose, dpr);
        if let Some((progress, intensity)) = pose.space_ring {
            self.space_ring(progress, intensity, dpr);
        }
        if pose.paw_prints.iter().any(Option::is_some) {
            self.paw_prints(&pose.paw_prints, dpr);
        }
        if let Some(Prop::Drool {
            phase,
            alpha,
            puddle,
        }) = pose.prop
        {
            self.drool_puddle(&j, phase, alpha, puddle, dpr);
        }
        if let Some((mound, alpha)) = pose.dig_mound {
            self.dig_mound(pose.yaw, mound, alpha, dpr);
        }
        if let Some((phase, intensity)) = pose.run_dust {
            self.run_dust(pose.yaw, phase, intensity, dpr);
        }
        // 2. 原版的躯干、腿和颈部均为二次曲线，控制点从导出的中点和膝关节还原。
        let up = pose.shape[0].clamp(0., 1.);
        let adjust = (28. / pose.shape[1].max(8.))
            .sqrt()
            .sqrt()
            .clamp(0.93, 1.13);
        let radii = [14.8 + 4.2 * up, 14.4 + 4.6 * up, 14.6 + 1.8 * up].map(|r| r * adjust * s);
        let spine = j[0].mix(j[2], 0.5).mix(j[1], 2.);
        let neck = j[4].mix(j[3], 1. / 0.55);
        self.curve(0, [j[0], spine, j[2]], radii);
        self.curve(
            0,
            [j[2], neck, j[4]],
            [radii[2], (11. + up) * s, (10.6 + up * 2.) * s],
        );
        for leg in 0..4 {
            let k = 10 + leg * 5;
            let (hip, knee) = if leg < 2 {
                (7.4, 6.4)
            } else {
                (8.6 + 3.4 * up, 7.2 + 2.3 * up)
            };
            let start = j[k].mix(j[if leg < 2 { 2 } else { 0 }], 0.22);
            let ctl = j[k].mix(j[k + 2], 0.5).mix(j[k + 1], 1.7);
            self.curve(
                leg as u8 + 1,
                [start, ctl, j[k + 2]],
                [hip * s, knee * s, 5.1 * s],
            );
            let center = j[k + 3];
            self.bone(
                leg as u8 + 1,
                center.mix(j[k + 4], -0.34),
                center.mix(j[k + 4], 0.34),
                4.8 * s,
                4.8 * s,
                false,
            );
        }
        for i in 0..12 {
            let r = |i: usize| (4.5 - 2.8 * (i as f32 / 12.).powf(0.9)) * s;
            self.bone(
                5,
                j[30 + i],
                j[31 + i],
                r(i),
                r(i + 1),
                matches!(i, 2 | 4 | 6 | 9 | 11),
            );
        }
        let head = j[4];
        self.skull(&j);
        for (i, sign) in [(5, 1.), (6, -1.)] {
            let root = head
                .along(j[7], sign * 14.6)
                .along(j[8], 14.)
                .along(j[9], -1.);
            let tip = if self.xiaohei {
                root.mix(j[i], 0.96)
            } else {
                j[i]
            };
            let middle = root.mix(tip, 0.53);
            let (r0, r1, r2) = if self.xiaohei {
                (11.0 * s, 7.2 * s, 2.5 * s)
            } else {
                (9.3 * s, 6. * s, 1.9 * s)
            };
            self.bone(HEAD, root, middle, r0, r1, false);
            self.bone(HEAD, middle, tip.mix(root, 0.05), r1, r2, false);
        }
        // 星星后半圈、呼噜声波和青耳小黑腾空小翅膀在身体后方先绘制，保留躯干遮挡。
        if let Some((flap, alpha)) = pose.xiaohei_wings {
            self.xiaohei_wings(&j, flap, alpha, dpr);
        }
        if pose.face[7] > 0.01 {
            self.stars(head, pose.face[7], pose.face[14], true);
        }
        if pose.face[15] > 0.01 {
            self.purr(&j, pose.face[15], pose.face[14]);
        }
        if pose.heixiu.iter().any(Option::is_some) {
            self.heixiu(&pose.heixiu, true, dpr);
        }
        self.shade();
        if self.orange {
            self.bands(&j, spine, radii, up);
        } else if !self.xiaohei {
            self.black_sheen(&j, spine, radii);
        }
        if self.xiaohei {
            self.xiaohei_inner_ears(&j);
        }
        if pose.heixiu.iter().any(Option::is_some) {
            self.heixiu(&pose.heixiu, false, dpr);
        }
        if pose.pads {
            self.paw_pads(&j, dpr);
        }

        // 3. 五官随头部局部坐标转动，背向相机或被前景挡住时不可见。
        self.face(&j, &pose.face, pose.shape[10], pose.pupil, pose.xiaohei_mood);
        self.effects(&j, &pose.face, pose.face[14], pose.night_moon, dpr);
        if let Some(prop) = pose.prop {
            self.prop(&j, prop, dpr);
        }
        if let Some((phase, drop, tossed)) = pose.carry_note {
            self.carry_note(&j, phase, drop, tossed, dpr);
        }
        if let Some((size, pop)) = pose.sleep_bubble {
            self.sleep_bubble(&j, size, pop, dpr);
        }
        if let Some((phase, alpha, intensity)) = pose.scroll_dig {
            self.scroll_dig(pose.yaw, phase, alpha, intensity, dpr);
        }
        if let Some((amount, phase)) = pose.dig_coat {
            self.dig_coat(&j, amount, phase, dpr);
        }
        if pose.night_moon {
            self.night_moon(j[4], pose.face[14], dpr);
        }
        if let Some((phase, alpha)) = pose.shake_lines {
            self.shake_lines(j[4], phase, alpha, dpr);
        }
        let meow_showing = pose.face[12] > 0.1;
        let meow_side = if j[9].0 >= 0. { 1.0_f32 } else { -1.0_f32 };
        let chime_side = if meow_showing { -meow_side } else { 1.0 };
        let tea_side = if meow_showing {
            -meow_side
        } else if pose.hour_chime.is_some() {
            -chime_side
        } else {
            1.0
        };
        if let Some((alpha, side)) = pose.question
            && !meow_showing
            && pose.notify_alert.is_none()
        {
            self.question_mark(&j, alpha, side, pose.face[14], dpr);
        }
        if let Some((alpha, steam_phase)) = pose.break_tea {
            self.break_tea(&j, alpha, steam_phase, tea_side, dpr);
        }
        if let Some((alpha, phase)) = pose.notify_alert
            && !meow_showing
        {
            self.notify_alert(&j, alpha, phase, dpr);
        }
        if let Some((alpha, phase, hour)) = pose.hour_chime {
            self.hour_chime(&j, alpha, phase, hour, chime_side, dpr);
        }
        if let Some(p) = pose.power_spark {
            self.power_spark(&j, p, dpr);
        }
        if pose.face[12] > 0.1 {
            self.meow(
                j[4],
                pose.face[12],
                pose.shape[11],
                j[9].0 / (0.8 * s),
                voice_time,
                view,
            );
        }
        // 4. 只淡化猫和特效，指针和毛线球独立绘制，保留操作目标的对比度。
        if self.opacity < 0.998 {
            let alpha = (self.opacity * 256.).round() as u16;
            for px in self.image.data_mut().chunks_exact_mut(4) {
                if px[3] == 0 {
                    continue;
                }
                for c in px {
                    *c = ((*c as u16 * alpha + 128) >> 8) as u8;
                }
            }
        }
        // 5. 空间传送门在整体淡化之后绘制，保持翡翠辉光清晰包裹淡入淡出的小猫。
        if let Some(portal) = pose.portal {
            self.portal(portal, dpr);
        }
        // 纯猫体帧记录安全清零包围盒（含阴影区域），含广域特效时下帧整张清零杜绝残影。
        let simple_frame = pose.space_ring.is_none()
            && pose.portal.is_none()
            && pose.prop.is_none()
            && pose.dig_mound.is_none()
            && pose.run_dust.is_none()
            && pose.scroll_dig.is_none()
            && pose.dig_coat.is_none()
            && pose.xiaohei_wings.is_none()
            && pose.carry_note.is_none()
            && pose.sleep_bubble.is_none()
            && !pose.night_moon
            && pose.shake_lines.is_none()
            && pose.question.is_none()
            && pose.break_tea.is_none()
            && pose.notify_alert.is_none()
            && pose.hour_chime.is_none()
            && pose.power_spark.is_none()
            && pose.paw_prints.iter().all(Option::is_none)
            && pose.heixiu.iter().all(Option::is_none)
            && pose.face[5] <= 0.01
            && pose.face[6] <= 0.01
            && pose.face[7] <= 0.01
            && pose.face[8] <= 0.01
            && pose.face[9] <= 0.01
            && pose.face[12] <= 0.1
            && pose.face[15] <= 0.01;
        if simple_frame && self.bounds[0] < self.bounds[2] && self.bounds[1] < self.bounds[3] {
            let pad = (38.0 * s).max(28.0 * dpr).ceil() as usize;
            let ox = (ORIGIN.0 as f32 * dpr) as usize;
            let oy = (ORIGIN.1 as f32 * dpr) as usize;
            let sx = (56.0 * s).ceil() as usize;
            let sy = (36.0 * s).ceil() as usize;
            let l = self.bounds[0].min(ox.saturating_sub(sx)).saturating_sub(pad);
            let t = self.bounds[1].min(oy.saturating_sub(sy)).saturating_sub(pad);
            let r = (self.bounds[2].max(ox + sx) + pad).min(n);
            let b = (self.bounds[3].max(oy + sy) + pad).min(n);
            self.clear_rect = Some([l, t, r, b]);
        } else {
            self.clear_rect = None;
        }
        &self.image
    }

    /// 用圆角折线画眼睛、斑纹和动作特效。
    fn line(&mut self, points: &[Point], color: u32, width: f32, closed: bool) {
        self.stroke(points, color, width, closed, 1.);
    }

    fn fill(&mut self, path: PathBuilder, color: u32, opacity: f32) {
        let Some(path) = path.finish() else { return };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color_rgba8(
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
            (opacity * 255.) as u8,
        );
        self.image.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    fn stroke(&mut self, points: &[Point], color: u32, width: f32, closed: bool, opacity: f32) {
        if points.len() < 2 {
            return;
        }
        let mut path = PathBuilder::new();
        path.move_to(points[0].0, points[0].1);
        for p in &points[1..] {
            path.line_to(p.0, p.1)
        }
        if closed {
            path.close()
        }
        let Some(path) = path.finish() else { return };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color_rgba8(
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
            (opacity * 255.) as u8,
        );
        if closed && self.orange && color == 0xfff3d6 {
            let mut fill = Paint {
                anti_alias: true,
                ..Paint::default()
            };
            fill.set_color_rgba8(29, 13, 4, (opacity * 255.) as u8);
            self.image
                .fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
        }
        self.image.stroke_path(
            &path,
            &paint,
            &Stroke {
                width: width.max(0.8),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    /// 原版喵叫由头顶气泡、两颗小圆泡和手写字形组成。
    fn meow(
        &mut self,
        head: Point,
        amount: f32,
        loud: f32,
        dir: f32,
        clock: f32,
        (x, y, width): (f32, f32, f32),
    ) {
        let s = self.scale * (0.72 + 0.28 * loud) * (0.35 + 0.65 * amount);
        let dir = (dir * 1.5).clamp(-1., 1.);
        // 1. 贴边时让气泡留在当前屏幕内，小圆泡仍指向头部。
        let dpr = self.image.width() as f32 / SIDE as f32;
        let margin = 36.6 * s + 5. * self.scale;
        let left = (ORIGIN.0 as f32 - x) * dpr;
        let cx = (head.0 + dir * 24. * self.scale)
            .clamp(
                left + margin,
                (left + width * dpr - margin).max(left + margin),
            )
            .clamp(margin, self.image.width() as f32 - margin);
        let cy = (head.1 - (53.5 + 4. * loud) * self.scale)
            .max(((ORIGIN.1 as f32 - y) * dpr).max(0.) + 16. * s + 1.);
        let tip = (head.0 + dir * 5. * self.scale - cx) / s;
        let neck = (tip * 0.55).clamp(-22.7, 22.7);
        let slope = ((tip - neck) * s / self.scale).clamp(-8., 8.);
        let base = 13.6 * (1. - (neck / 36.6).powi(2)).sqrt() + 1.2;
        let boil = (clock * 7.).floor() % 3. * 31.;
        let ink = 0x050505;
        let accent = if self.xiaohei { 0x2fb86f } else { ink };
        let at = |x: f32, y: f32| Point(cx + x * s, cy + y * s, 0.);
        for (x, y, w, h, width) in [
            (neck + slope * 0.35, base + 4.6, 3.9, 3., 1.7),
            (neck + slope, base + 11.2, 2.2, 1.8, 1.4),
            (0., 0., 36.6, 13.6, 3.),
        ] {
            let mut path = PathBuilder::new();
            let pts: [Point; 48] = std::array::from_fn(|i| {
                let angle = i as f32 * TAU / 48.;
                let (sin, cos) = angle.sin_cos();
                let phase = 0.6 + boil * 0.4;
                let k = 1.
                    + 0.045
                        * (0.5 * (2. * angle + phase).sin()
                            + 0.35 * (3. * angle + phase * 1.7).sin()
                            + 0.18 * (5. * angle + phase * 2.3).sin());
                let axis = |a: f32| a.signum() * a.abs().powf(0.86) * k;
                let p = at(x + w * axis(cos), y + h * axis(sin));
                if i == 0 {
                    path.move_to(p.0, p.1)
                } else {
                    path.line_to(p.0, p.1)
                }
                p
            });
            path.close();
            self.fill(path, 0xfefefd, 1.);
            self.line(&pts, ink, width * s, true);
        }
        // 2. 以原版手写字形为中心线，按发声时钟每秒切换七次笔画扰动。
        let noise = |n: f32| {
            let v = (n as f64 * 127.1 + 3.7).sin() * 43758.5453;
            ((v - v.floor()) * 2. - 1.) as f32
        };
        let mut letter = |index: usize, stroke: usize, offset: f32, points: &[(f32, f32)]| {
            let (tilt, dy) = [
                (-7_f32, 0.7),
                (4., -0.8),
                (-3., 0.5),
                (6., -0.3),
                (9., -0.9),
            ][index];
            let (sn, cs) = (tilt + 1.6 * noise(index as f32 + boil))
                .to_radians()
                .sin_cos();
            let mut path = [Point::default(); 9];
            for (n, &(x, y)) in points.iter().enumerate() {
                let seed = (index * 40 + stroke * 9 + n) as f32 + boil;
                let (x, y) = (x + 0.32 * noise(seed), y + 0.32 * noise(seed + 0.5));
                path[n] = at(offset + x * cs - y * sn, dy + x * sn + y * cs);
            }
            let weight = (2.45 + 0.35 * noise((index * 3 + stroke) as f32)) * s;
            let color = if index == 4 { accent } else { ink };
            self.line(&path[..points.len()], color, weight, index == 2);
        };
        letter(
            0,
            0,
            -20.8,
            &[
                (-5.1, 5.3),
                (-4.4, -4.9),
                (-0.6, 1.6),
                (3.2, -5.3),
                (4.2, 5.),
            ],
        );
        letter(
            1,
            0,
            -9.1,
            &[(3., -4.8), (-2.8, -5.), (-3.3, 4.8), (3.3, 5.1)],
        );
        letter(1, 1, -9.1, &[(-3.6, 0.1), (2., -0.4)]);
        letter(
            2,
            0,
            2.,
            &[
                (0.7, -5.2),
                (-3.2, -4.1),
                (-4.8, 0.2),
                (-2.9, 4.4),
                (0.5, 5.1),
                (4.1, 3.),
                (4.6, -1.),
                (2.6, -4.4),
                (-0.7, -4.9),
            ],
        );
        letter(
            3,
            0,
            15.8,
            &[
                (-6., -5.2),
                (-3.2, 5.1),
                (0., -2.4),
                (2.9, 4.8),
                (6.1, -5.6),
            ],
        );
        if loud > 0.5 {
            letter(4, 0, 25.5, &[(0.3, -5.9), (-0.2, 1.3)]);
            letter(4, 1, 25.5, &[(-0.5, 4.7), (-0.2, 5.)]);
        }
        // 3. 保留音量事件的音符，沿气泡侧面浮动，避免挡住文字。
        let side = if cx > self.image.width() as f32 * 0.5 {
            -1.
        } else {
            1.
        };
        for i in [0., 1.] {
            let x = side * (44. + i * 8.);
            let y = 5. - i * 10. - (TAU * clock + i * 2.).sin() * 2.;
            for (color, width) in [(WHITE, 5.), (accent, 2.2)] {
                self.line(
                    &[at(x, y), at(x + 1., y - 9.), at(x + 5., y - 7.)],
                    color,
                    width * s,
                    false,
                );
                self.line(
                    &[at(x - 2., y), at(x, y - 0.4)],
                    color,
                    (width + 2.) * s,
                    false,
                );
            }
        }
    }

    /// 睡眠、摇晃和拍击的特效锚定在当前头部或前掌。
    fn effects(&mut self, j: &[Point; 43], f: &[f32; 16], phase: f32, night_moon: bool, dpr: f32) {
        let s = self.scale;
        let h = j[4];
        let point = |x: f32, y: f32| Point(h.0 + x * s, h.1 + y * s, 0.);
        if f[5] > 0.01 {
            let ink = if self.xiaohei {
                0x1f5c42
            } else if night_moon {
                0x465278
            } else {
                0x32363d
            };
            for k in 0..3 {
                let t = (phase + k as f32 / 3.).rem_euclid(1.);
                let alpha = smooth(t, 0., 0.18) * (1. - smooth(t, 0.72, 1.)) * f[5];
                if alpha < 0.02 {
                    continue;
                }
                let size = 2.4 + 3. * t;
                let x = 17. + 17. * t + (t * 7.).sin() * 2.2;
                let y = -20. - t * 30.;
                let (sin, cos) = (-0.14 + 0.1 * (t * 6.).sin()).sin_cos();
                let p = [(-0.8, -1.), (0.8, -1.), (-0.8, 1.), (0.8, 1.)].map(|(u, v)| {
                    point(
                        x + size * (u * cos - v * sin),
                        y + size * (u * sin + v * cos),
                    )
                });
                let width = 1.5 + 0.7 * t;
                let core_w = (s * width).max(1.15 * dpr);
                let halo_w = (s * (width + 2.6)).max(core_w + 1.8 * dpr);
                self.stroke(&p, WHITE, halo_w, false, alpha);
                self.stroke(&p, ink, core_w, false, alpha);
            }
        }
        let both = f[8] > 0.01 && f[9] > 0.01;
        let direction = (j[2].0 - j[0].0).atan2((j[2].1 - j[0].1) * SIN + (j[2].2 - j[0].2) * COS);
        for (k, impact) in [(13, f[8]), (18, f[9])] {
            if impact < 0.01 || (both && k == 18) {
                continue;
            }
            let paw = if both { j[13].mix(j[18], 0.5) } else { j[k] };
            let distance = if both { 17. } else { 11. } + (1. - impact) * 7.;
            let reach = (3. + 5. * impact) * if both { 1.15 } else { 1. };
            let baseline = ORIGIN.1 as f32 * self.image.width() as f32 / SIDE as f32;
            let y = baseline + ((paw.1 - baseline) * SIN + paw.2 * COS) * SIN;
            for i in -2..=2 {
                let (u, v) = (direction + i as f32 * 0.62).sin_cos();
                let ray = |r: f32| Point(paw.0 + s * r * u, y + s * r * v * SIN, 0.);
                let p = [
                    ray(distance),
                    ray(distance + reach * if i % 2 == 0 { 1. } else { 0.6 }),
                ];
                let alpha = (impact * 1.8).min(1.);
                self.stroke(&p, WHITE, s * 4.4, false, alpha);
                self.stroke(&p, 0x2b2b2b, s * 2., false, alpha);
            }
        }
        if f[7] > 0.01 {
            self.stars(h, f[7], f[14], false);
        }
        if f[6] > 0.01 {
            self.hearts(h, f[6], f[14]);
        }
    }

    /// 计算口水起滴嘴角坐标与正下方落点地面纵坐标，保证水滴与水潭严格对齐。
    fn drool_anchor(j: &[Point; 43], s: f32, dpr: f32) -> (Point, f32) {
        let side = if j[7].2 >= 0. { 1. } else { -1. };
        let mouth = j[4]
            .along(j[7], side * 3.8)
            .along(j[8], -7.0)
            .along(j[9], 20.5);
        let ground_y = (ORIGIN.1 as f32 * dpr + 8. * s).max(mouth.1 + 19. * s);
        (mouth, ground_y)
    }

    /// 绘制地面层不断扩大的半透明口水潭与水滴落地涟漪，垫在猫爪下方避免盖住猫咪。
    fn drool_puddle(&mut self, j: &[Point; 43], phase: f32, alpha: f32, puddle: f32, dpr: f32) {
        if alpha < 0.02 || puddle < 0.005 {
            return;
        }
        let s = self.scale;
        let (mouth, ground_y) = Self::drool_anchor(j, s, dpr);
        let (cx, cy) = (mouth.0, ground_y);
        let canvas = self.image.width() as f32;
        let max_rx = (cx.min(canvas - cx) - 4.0 * dpr).max(8.0 * s) / 1.08;
        let max_ry = ((canvas - cy) - 4.0 * dpr).max(4.0 * s) / 0.85;
        let cap_rx = max_rx.min(max_ry / 0.39);
        let raw_rx = (4.5 + 30.0 * puddle.sqrt().min(1.0) + 28.0 * (puddle * 0.75).ln_1p()) * s;
        let rx = raw_rx.min(cap_rx);
        let ry = rx * 0.39;

        let build_pool = |grow: f32| {
            let mut pb = PathBuilder::new();
            let (rx, ry) = (rx + grow, ry + grow * 0.45);
            pb.push_oval(tiny_skia::Rect::from_ltrb(cx - rx, cy - ry, cx + rx, cy + ry).unwrap());
            if puddle > 0.15 {
                let lobe = smooth(puddle, 0.15, 0.45);
                for (ox, oy, lx, ly) in [(-0.46, 0.14, 0.58, 0.56), (0.44, -0.10, 0.52, 0.52)] {
                    let (lx, ly) = (rx * lx * lobe, ry * ly * lobe);
                    let (mx, my) = (cx + ox * rx, cy + oy * ry);
                    if let Some(rect) =
                        tiny_skia::Rect::from_ltrb(mx - lx, my - ly, mx + lx, my + ly)
                    {
                        pb.push_oval(rect);
                    }
                }
            }
            if puddle > 1.2 {
                let lobe2 = smooth(puddle, 1.2, 2.5);
                let (lx, ly) = (rx * 0.46 * lobe2, ry * 0.46 * lobe2);
                let (mx, my) = (cx + 0.08 * rx, cy + 0.24 * ry);
                if let Some(rect) = tiny_skia::Rect::from_ltrb(mx - lx, my - ly, mx + lx, my + ly) {
                    pb.push_oval(rect);
                }
            }
            pb.finish()
        };

        let mut pnt = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        if let Some(rim) = build_pool(1.2 * s) {
            pnt.set_color_rgba8(240, 250, 255, (alpha * 190.).round() as u8);
            self.image
                .fill_path(&rim, &pnt, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(pool) = build_pool(0.) {
            pnt.set_color_rgba8(154, 216, 255, (alpha * 165.).round() as u8);
            self.image
                .fill_path(&pool, &pnt, FillRule::Winding, Transform::identity(), None);
        }
        // 中央略深的水体核心，增强玻璃水洼的通透层次。
        let (crx, cry) = ((rx * 0.68).max(1.2), (ry * 0.62).max(0.8));
        if let Some(rect) = tiny_skia::Rect::from_ltrb(cx - crx, cy - cry, cx + crx, cy + cry) {
            let mut core = PathBuilder::new();
            core.push_oval(rect);
            if let Some(path) = core.finish() {
                pnt.set_color_rgba8(118, 198, 255, (alpha * 105.).round() as u8);
                self.image
                    .fill_path(&path, &pnt, FillRule::Winding, Transform::identity(), None);
            }
        }
        // 左上侧柔和反光。
        let (hx, hy) = (cx - rx * 0.28, cy - ry * 0.22);
        let (hrx, hry) = ((rx * 0.28).max(1.0), (ry * 0.22).max(0.6));
        if let Some(rect) = tiny_skia::Rect::from_ltrb(hx - hrx, hy - hry, hx + hrx, hy + hry) {
            let mut hi = PathBuilder::new();
            hi.push_oval(rect);
            if let Some(path) = hi.finish() {
                pnt.set_color_rgba8(255, 255, 255, (alpha * 185.).round() as u8);
                self.image
                    .fill_path(&path, &pnt, FillRule::Winding, Transform::identity(), None);
            }
        }
        // 每滴口水撞击水面时泛开一圈细椭圆涟漪。
        let rip = (phase + 0.14).rem_euclid(1.0);
        if rip < 0.32 {
            let t = rip / 0.32;
            let r_x = (2.5 + (8.0 + 0.14 * (rx / s)) * t) * s;
            let r_y = r_x * 0.40;
            if let Some(rect) = tiny_skia::Rect::from_ltrb(cx - r_x, cy - r_y, cx + r_x, cy + r_y) {
                let mut ring = PathBuilder::new();
                ring.push_oval(rect);
                if let Some(path) = ring.finish() {
                    pnt.set_color_rgba8(255, 255, 255, (alpha * (1. - t) * 210.).round() as u8);
                    let stroke = Stroke {
                        width: (1.25 * s).max(0.7),
                        ..Stroke::default()
                    };
                    self.image
                        .stroke_path(&path, &pnt, &stroke, Transform::identity(), None);
                }
            }
        }
    }

    /// 爪子抬离地面时在前景爪底绘制粉色主肉垫与三颗小肉球。
    /// @param j 画布像素空间下的 43 个关节
    /// @param dpr 屏幕像素倍率
    fn paw_pads(&mut self, j: &[Point; 43], dpr: f32) {
        let s = self.scale;
        let ground = ORIGIN.1 as f32 * dpr;
        let n = self.image.width() as usize;
        let color = if self.orange { 0xf6b0bc } else { 0xf4a4b4 };
        for leg in 0..4 {
            let k = 10 + leg * 5;
            let paw = j[k + 3];
            let toe = j[k + 4];
            let h = ((paw.2 * SIN - (paw.1 - ground) * COS) / s).max(0.);
            if h <= 4.5 {
                continue;
            }
            let (px, py) = (paw.0 as usize, paw.1 as usize);
            if px >= n || py >= n {
                continue;
            }
            let pixel = self.pixels[py * n + px];
            if !(pixel.part == leg as u8 + 1
                || (pixel.distance < 0. && pixel.depth <= paw.2 + 2.5 * s))
            {
                continue;
            }
            let alpha = smooth(h, 4.5, 11.0);
            let (dx, dy) = (toe.0 - paw.0, toe.1 - paw.1);
            let len = dx.hypot(dy).max(1e-4);
            let (ux, uy) = (dx / len, dy / len);
            let (vx, vy) = (-uy, ux);
            let mut path = PathBuilder::new();
            path.push_circle(paw.0, paw.1, (2.2 * s).max(1.0));
            for (fwd, side) in [(2.6, -2.1), (3.2, 0.0), (2.6, 2.1)] {
                path.push_circle(
                    paw.0 + (ux * fwd + vx * side) * s,
                    paw.1 + (uy * fwd + vy * side) * s,
                    (0.95 * s).max(0.6),
                );
            }
            self.fill(path, color, alpha);
        }
    }

    /// 绘制蝴蝶、喷嚏气流与怒气井字符号等漫画道具。
    /// @param j 画布像素空间下的 43 个关节
    /// @param prop 待绘制的道具状态
    /// @param dpr 屏幕像素倍率
    fn prop(&mut self, j: &[Point; 43], prop: Prop, dpr: f32) {
        let s = self.scale;
        let head = j[4];
        match prop {
            Prop::Butterfly { x, y, wing, alpha } => {
                if alpha < 0.02 {
                    return;
                }
                let cx = ORIGIN.0 as f32 * dpr + x * s;
                let cy = ORIGIN.1 as f32 * dpr + y * s;
                let flap = (0.3 + 0.7 * wing.sin().abs()) * s;
                for side in [-1., 1.] {
                    let mut w = PathBuilder::new();
                    w.move_to(cx, cy);
                    w.cubic_to(
                        cx + side * 8. * flap,
                        cy - 7.5 * s,
                        cx + side * 9.5 * flap,
                        cy + 1.5 * s,
                        cx,
                        cy + 1.8 * s,
                    );
                    w.cubic_to(
                        cx + side * 5.8 * flap,
                        cy + 6.5 * s,
                        cx + side * 2.5 * flap,
                        cy + 6.0 * s,
                        cx,
                        cy + 1.8 * s,
                    );
                    w.close();
                    if let Some(path) = w.finish() {
                        let mut halo = Paint {
                            anti_alias: true,
                            ..Paint::default()
                        };
                        halo.set_color_rgba8(246, 246, 243, (alpha * 0.92 * 255.).round() as u8);
                        let stroke = Stroke {
                            width: (2.4 * s).max(1.2),
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        };
                        self.image
                            .stroke_path(&path, &halo, &stroke, Transform::identity(), None);
                        let color = if side < 0. { 0xffd24c } else { 0x62c8f5 };
                        let mut fill_pnt = Paint {
                            anti_alias: true,
                            ..Paint::default()
                        };
                        fill_pnt.set_color_rgba8(
                            (color >> 16) as u8,
                            (color >> 8) as u8,
                            color as u8,
                            (alpha * 255.).round() as u8,
                        );
                        self.image.fill_path(
                            &path,
                            &fill_pnt,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                self.stroke(
                    &[Point(cx, cy - 3. * s, 0.), Point(cx, cy + 4.5 * s, 0.)],
                    WHITE,
                    (2.8 * s).max(1.6),
                    false,
                    alpha * 0.92,
                );
                self.stroke(
                    &[Point(cx, cy - 3. * s, 0.), Point(cx, cy + 4.5 * s, 0.)],
                    0x262626,
                    (1.5 * s).max(1.0),
                    false,
                    alpha,
                );
                for side in [-1., 1.] {
                    self.stroke(
                        &[
                            Point(cx, cy - 2.6 * s, 0.),
                            Point(cx + side * 2.6 * s, cy - 6.2 * s, 0.),
                        ],
                        0x262626,
                        (0.9 * s).max(0.7),
                        false,
                        alpha,
                    );
                }
            }
            Prop::Firefly { x, y, glow, alpha } => {
                if alpha < 0.02 {
                    return;
                }
                let n = self.image.width() as f32;
                let pad = 10.0 * dpr;
                let pulse = 0.72 + 0.28 * glow.sin();
                let cx = (ORIGIN.0 as f32 * dpr + x * s).clamp(pad, (n - pad).max(pad));
                let cy = (ORIGIN.1 as f32 * dpr + y * s).clamp(pad, (n - pad).max(pad));
                let mut paint = Paint {
                    anti_alias: true,
                    ..Paint::default()
                };
                // 两条淡微光拖尾小光点，增强深色背景下的飘浮轨迹感。
                for (k, (ox, oy, mul)) in [(-9.5_f32, 3.5_f32, 0.42_f32), (-17.5, 6.0, 0.22)]
                    .into_iter()
                    .enumerate()
                {
                    let tx = (cx + ox * s).clamp(pad, (n - pad).max(pad));
                    let ty = (cy + oy * s + (glow - k as f32).sin() * 2.0 * s)
                        .clamp(pad, (n - pad).max(pad));
                    let tr = (2.6 * s).max(1.5 * dpr) * (1. - k as f32 * 0.28);
                    if let Some(dot) = PathBuilder::from_circle(tx, ty, tr) {
                        paint.set_color_rgba8(0xd8, 0xff, 0x96, (alpha * mul * pulse * 255.).round() as u8);
                        self.image
                            .fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
                let outer_r = (9.0 * s).max(5.5 * dpr) * (0.9 + 0.16 * pulse);
                if let Some(halo) = PathBuilder::from_circle(cx, cy, outer_r) {
                    paint.set_color_rgba8(0xd8, 0xff, 0x96, (alpha * 0.34 * pulse * 255.).round() as u8);
                    self.image
                        .fill_path(&halo, &paint, FillRule::Winding, Transform::identity(), None);
                }
                let mid_r = (4.8 * s).max(3.0 * dpr);
                if let Some(mid) = PathBuilder::from_circle(cx, cy, mid_r) {
                    paint.set_color_rgba8(0xff, 0xf0, 0x78, (alpha * 0.85 * 255.).round() as u8);
                    self.image
                        .fill_path(&mid, &paint, FillRule::Winding, Transform::identity(), None);
                }
                let core_r = (2.4 * s).max(1.6 * dpr);
                if let Some(core) = PathBuilder::from_circle(cx, cy, core_r) {
                    paint.set_color_rgba8(255, 255, 255, (alpha * 255.).round() as u8);
                    self.image
                        .fill_path(&core, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
            Prop::Sneeze { progress } => {
                let p = progress.clamp(0., 1.);
                let alpha = (1. - p) * smooth(p, 0., 0.12);
                if alpha < 0.02 {
                    return;
                }
                let nose = head.along(j[9], 22.);
                let dir_x = (j[9].0 / s.max(0.01)).clamp(-1., 1.);
                let side = if dir_x.abs() < 0.2 {
                    1.
                } else {
                    dir_x.signum()
                };
                for i in [-1_f32, 0., 1.] {
                    let reach = (6. + 22. * p) * s;
                    let spread = i * (5. + 10. * p) * s;
                    let start = Point(nose.0 + side * 4. * s, nose.1 + i * 2. * s, 0.);
                    let end = Point(nose.0 + side * reach, nose.1 + spread, 0.);
                    self.stroke(&[start, end], WHITE, (3.2 * s).max(1.6), false, alpha);
                    self.stroke(&[start, end], 0x80c8ff, (1.5 * s).max(0.9), false, alpha);
                }
            }
            Prop::Anger { progress } => {
                let p = progress.clamp(0., 1.);
                let alpha = smooth(p, 0., 0.08) * (1. - smooth(p, 0.85, 1.));
                if alpha < 0.02 {
                    return;
                }
                let pulse = 1. + 0.18 * (TAU * 4. * p).sin();
                let r = 6.5 * s * pulse;
                let cx = head.0 + 21. * s;
                let cy = head.1 - 24. * s;
                for (color, width) in [(WHITE, 4.0 * s), (0xe83b3b, 2.0 * s)] {
                    for (sx, sy) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
                        self.stroke(
                            &[
                                Point(cx + sx * r * 0.95, cy + sy * r * 0.25, 0.),
                                Point(cx + sx * r * 0.35, cy + sy * r * 0.35, 0.),
                                Point(cx + sx * r * 0.25, cy + sy * r * 0.95, 0.),
                            ],
                            color,
                            width.max(1.0),
                            false,
                            alpha,
                        );
                    }
                }
            }
            Prop::Drool { phase, alpha, .. } => {
                // 转身背对时淡出口水丝与水珠，避免口水穿出后脑勺。
                let mouth_facing = smooth(j[9].2 / s.max(0.01), -0.15, 0.18);
                let alpha = alpha * mouth_facing;
                if alpha < 0.02 {
                    return;
                }
                // 锚定在朝向观察者一侧的嘴角下方，随周期完成“冒珠 -> 拉丝 -> 坠落进水潭”。
                let (mouth, ground_y) = Self::drool_anchor(j, s, dpr);
                let p = phase.rem_euclid(1.);
                let hang_y = mouth.1 + 9.5 * s;
                let (drop_y, r, drop_alpha) = if p < 0.60 {
                    let grow = smooth(p, 0., 0.56);
                    let hang = smooth(p, 0., 0.60);
                    (
                        mouth.1 + (2.0 + 7.5 * hang) * s,
                        (1.2 + 1.6 * grow) * s,
                        alpha,
                    )
                } else if p < 0.86 {
                    let fall = (p - 0.60) / 0.26;
                    (
                        hang_y + (ground_y - hang_y) * fall * fall,
                        (2.5 - 0.35 * fall) * s,
                        alpha,
                    )
                } else {
                    (ground_y, 0., 0.)
                };
                if p < 0.60 {
                    let strand_w = (1.6 * (1. - 0.5 * (p / 0.60)) * s).max(0.9);
                    self.stroke(
                        &[mouth, Point(mouth.0, drop_y - r * 0.4, 0.)],
                        WHITE,
                        strand_w + 1.4 * s,
                        false,
                        drop_alpha,
                    );
                    self.stroke(
                        &[mouth, Point(mouth.0, drop_y - r * 0.4, 0.)],
                        0x9ad8ff,
                        strand_w,
                        false,
                        drop_alpha,
                    );
                } else {
                    // 滴落后嘴角留一颗微小余珠，衔接下一轮。
                    let mut pnt = Paint {
                        anti_alias: true,
                        ..Paint::default()
                    };
                    pnt.set_color_rgba8(154, 216, 255, (alpha * 220.).round() as u8);
                    if let Some(bead) =
                        PathBuilder::from_circle(mouth.0, mouth.1 + 1.2 * s, 1.3 * s)
                    {
                        self.image.fill_path(
                            &bead,
                            &pnt,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                if drop_alpha > 0.03 && r > 0.1 {
                    let mut pnt = Paint {
                        anti_alias: true,
                        ..Paint::default()
                    };
                    // 坠落阶段拉长成竖椭圆水滴，悬挂阶段保持圆润珠形。
                    let (rx, ry) = if p >= 0.60 {
                        (r * 0.85, r * 1.28)
                    } else {
                        (r, r)
                    };
                    let drop_path = |grow: f32| {
                        tiny_skia::Rect::from_ltrb(
                            mouth.0 - (rx + grow),
                            drop_y - (ry + grow),
                            mouth.0 + (rx + grow),
                            drop_y + (ry + grow),
                        )
                        .and_then(|rect| {
                            let mut pb = PathBuilder::new();
                            pb.push_oval(rect);
                            pb.finish()
                        })
                    };
                    if let Some(halo) = drop_path(1.0 * s) {
                        pnt.set_color_rgba8(246, 246, 243, (drop_alpha * 255.).round() as u8);
                        self.image.fill_path(
                            &halo,
                            &pnt,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                    if let Some(drop) = drop_path(0.) {
                        pnt.set_color_rgba8(154, 216, 255, (drop_alpha * 255.).round() as u8);
                        self.image.fill_path(
                            &drop,
                            &pnt,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                    if let Some(glint) = PathBuilder::from_circle(
                        mouth.0 - rx * 0.28,
                        drop_y - ry * 0.28,
                        (rx * 0.32).max(0.6),
                    ) {
                        pnt.set_color_rgba8(255, 255, 255, (drop_alpha * 240.).round() as u8);
                        self.image.fill_path(
                            &glint,
                            &pnt,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
            Prop::Spook { phase, alpha } => {
                if alpha < 0.02 {
                    return;
                }
                // 沿弓起的脊背绘制五簇高速微颤的炸毛刺，头侧加两道惊吓短线。
                let jitter = (phase * 28.).sin();
                let anchors = [j[1], j[1].mix(j[2], 0.5), j[2], j[2].mix(j[3], 0.5), j[3]];
                for (i, anchor) in anchors.into_iter().enumerate() {
                    let spread = (i as f32 - 2.) * 0.22;
                    let len = (10. + 4. * (i % 2) as f32 + 2.2 * (jitter + i as f32).sin()) * s;
                    let base = Point(anchor.0, anchor.1 - 12. * s, 0.);
                    let tip = Point(base.0 + spread * len * 1.4, base.1 - len, 0.);
                    self.stroke(&[base, tip], WHITE, (3.2 * s).max(1.6), false, alpha);
                    self.stroke(&[base, tip], 0x262626, (1.5 * s).max(0.9), false, alpha);
                }
                let spark_x = head.0 + (if j[7].2 >= 0. { 20. } else { -20. }) * s;
                let spark_y = head.1 - 24. * s;
                for (dx, dy) in [(-0.7, -0.7), (0.8, -0.45)] {
                    let p0 = Point(spark_x + dx * 3. * s, spark_y + dy * 3. * s, 0.);
                    let p1 = Point(
                        spark_x + dx * (10. + 1.8 * jitter) * s,
                        spark_y + dy * (10. + 1.8 * jitter) * s,
                        0.,
                    );
                    self.stroke(&[p0, p1], WHITE, (3.0 * s).max(1.5), false, alpha);
                    self.stroke(&[p0, p1], 0xffd24c, (1.4 * s).max(0.8), false, alpha);
                }
            }
            Prop::Treasure { progress, yaw, orb } => {
                let p = progress.clamp(0., 1.);
                let alpha = smooth(p, 0., 0.08) * (1. - smooth(p, 0.80, 1.0));
                if alpha <= 0.02 {
                    return;
                }
                let n = self.image.width() as f32;
                let (sy, cy_yaw) = yaw.sin_cos();
                let pop_t = (p / 0.24).clamp(0., 1.);
                let nudge_t = smooth(p, 0.58, 0.78);
                let dist = (22. + 22. * pop_t + 14. * nudge_t) * s;
                let lift = (18. * (std::f32::consts::PI * pop_t).sin()
                    + 4.5 * (std::f32::consts::PI * nudge_t).sin())
                    * s;
                let cx = (ORIGIN.0 as f32 * dpr + sy * dist).clamp(14. * dpr, (n - 14. * dpr).max(14. * dpr));
                let ground_y = (ORIGIN.1 as f32 * dpr + cy_yaw * SIN * dist + 2. * s)
                    .clamp(14. * dpr, (n - 10. * dpr).max(14. * dpr));
                let cy = (ORIGIN.1 as f32 * dpr + cy_yaw * SIN * dist - lift)
                    .clamp(14. * dpr, (n - 14. * dpr).max(14. * dpr));
                let mut paint = Paint {
                    anti_alias: true,
                    ..Paint::default()
                };
                // 地面软投影，起跳与拨动时轻微变小。
                let sh_rx = ((8.5 * s).max(5.2 * dpr))
                    * (1. - 0.18 * (std::f32::consts::PI * pop_t).sin());
                let sh_ry = (sh_rx * 0.42).max(2.0 * dpr);
                if let Some(sh_rect) =
                    Rect::from_xywh(cx - sh_rx, ground_y - sh_ry, sh_rx * 2.0, sh_ry * 2.0)
                    && let Some(sh) = PathBuilder::from_oval(sh_rect)
                {
                    paint.set_color_rgba8(0, 0, 0, (48. * alpha).round() as u8);
                    self.image
                        .fill_path(&sh, &paint, FillRule::Winding, Transform::identity(), None);
                }
                if orb {
                    // 青耳小黑专属发光薄荷灵珠：外晕 + 贴纸白边 + 翠绿珠体 + 高光。
                    let r = (6.8 * s).max(4.4 * dpr);
                    let halo_r = r * (1.48 + 0.10 * (p * TAU * 2.0).sin());
                    let mut halo = PathBuilder::new();
                    halo.push_circle(cx, cy, halo_r);
                    if let Some(hp) = halo.finish() {
                        paint.set_color_rgba8(126, 240, 176, (85. * alpha).round() as u8);
                        self.image
                            .fill_path(&hp, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                    let mut rim = PathBuilder::new();
                    rim.push_circle(cx, cy, r + (1.6 * dpr).max(1.0));
                    if let Some(rp) = rim.finish() {
                        paint.set_color_rgba8(246, 246, 243, (240. * alpha).round() as u8);
                        self.image
                            .fill_path(&rp, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                    let mut core = PathBuilder::new();
                    core.push_circle(cx, cy, r);
                    if let Some(cp) = core.finish() {
                        paint.set_color_rgba8(92, 234, 154, (255. * alpha).round() as u8);
                        self.image
                            .fill_path(&cp, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                    let mut glint = PathBuilder::new();
                    glint.push_circle(cx - r * 0.30, cy - r * 0.30, r * 0.42);
                    if let Some(gp) = glint.finish() {
                        paint.set_color_rgba8(236, 255, 244, (235. * alpha).round() as u8);
                        self.image
                            .fill_path(&gp, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                    if p < 0.75 {
                        let sp = 1. - p / 0.75;
                        let sr = (4.2 * s).max(2.8 * dpr) * (0.7 + 0.3 * (p * TAU * 3.0).sin());
                        let sx = (cx + r * 1.15).clamp(4. * dpr, n - 4. * dpr);
                        let sy_pt = (cy - r * 1.15).clamp(4. * dpr, n - 4. * dpr);
                        let mut star = PathBuilder::new();
                        star.move_to(sx, sy_pt - sr);
                        star.line_to(sx, sy_pt + sr);
                        star.move_to(sx - sr, sy_pt);
                        star.line_to(sx + sr, sy_pt);
                        if let Some(sp_path) = star.finish() {
                            let st = Stroke {
                                width: (1.5 * dpr).max(1.0),
                                line_cap: LineCap::Round,
                                ..Stroke::default()
                            };
                            paint.set_color_rgba8(226, 255, 238, (220. * alpha * sp).round() as u8);
                            self.image.stroke_path(
                                &sp_path,
                                &paint,
                                &st,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                } else {
                    // 常规黑猫/橘猫迷你小鱼骨头：带贴纸白边、脊骨、双肋刺与头尾分叉。
                    let hl = (10.5 * s).max(6.8 * dpr);
                    let roll = 0.22 * (1. - pop_t) + 0.35 * nudge_t;
                    let (rs, rc) = roll.sin_cos();
                    let pt = |u: f32, v: f32| Point(cx + u * rc - v * rs, cy + u * rs + v * rc, 0.);
                    let rib = hl * 0.42;
                    let stroke_w = (4.0 * s).max(2.6 * dpr);
                    let bone_w = (2.1 * s).max(1.4 * dpr);
                    let segs = [
                        [pt(-hl, 0.), pt(hl, 0.)],
                        [pt(-hl * 0.28, -rib), pt(-hl * 0.28, rib)],
                        [pt(hl * 0.22, -rib * 0.85), pt(hl * 0.22, rib * 0.85)],
                        [pt(-hl, 0.), pt(-hl * 0.68, -rib * 0.9)],
                        [pt(-hl, 0.), pt(-hl * 0.68, rib * 0.9)],
                        [pt(hl, 0.), pt(hl * 1.24, -rib * 0.72)],
                        [pt(hl, 0.), pt(hl * 1.24, rib * 0.72)],
                    ];
                    for seg in &segs {
                        self.stroke(seg, WHITE, stroke_w, false, alpha);
                    }
                    for seg in &segs {
                        self.stroke(seg, 0x4a3d33, bone_w + 0.9 * dpr, false, alpha * 0.92);
                    }
                    for seg in &segs {
                        self.stroke(seg, 0xfff6e5, bone_w, false, alpha);
                    }
                    if p < 0.75 {
                        let sp = 1. - p / 0.75;
                        let sr = (4.0 * s).max(2.6 * dpr) * (0.7 + 0.3 * (p * TAU * 3.0).sin());
                        let sx = (cx + hl * 0.9).clamp(4. * dpr, n - 4. * dpr);
                        let sy_pt = (cy - hl * 0.9).clamp(4. * dpr, n - 4. * dpr);
                        let mut star = PathBuilder::new();
                        star.move_to(sx, sy_pt - sr);
                        star.line_to(sx, sy_pt + sr);
                        star.move_to(sx - sr, sy_pt);
                        star.line_to(sx + sr, sy_pt);
                        if let Some(sp_path) = star.finish() {
                            let st = Stroke {
                                width: (1.4 * dpr).max(1.0),
                                line_cap: LineCap::Round,
                                ..Stroke::default()
                            };
                            paint.set_color_rgba8(255, 224, 102, (235. * alpha * sp).round() as u8);
                            self.image.stroke_path(
                                &sp_path,
                                &paint,
                                &st,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
            }
        }
    }

    /// 在黑猫头顶与脊背毛发内部叠加极克制的冷月灰蓝光泽丝带，不越界到白边或五官。
    /// @param j 缩放并平移到画布坐标的关节数组
    /// @param spine 躯干二次曲线控制点
    /// @param radii 躯干三段半径
    fn black_sheen(&mut self, j: &[Point; 43], spine: Point, radii: [f32; 3]) {
        let s = self.scale;
        let n = self.image.width() as usize;
        let n_i = n as i32;
        let data = self.image.data_mut();
        let sheen_rgb = [68.0_f32, 80.0_f32, 106.0_f32];
        let blend_px = |px: usize, py: usize, k: f32, part: u8, data: &mut [u8], pixels: &[Pixel]| {
            let i = py * n + px;
            let p = pixels[i];
            if p.part != part || p.distance >= -2.2 {
                return;
            }
            let dst = &mut data[4 * i..4 * i + 4];
            if dst[3] != 255 || dst[0] > 12 || dst[1] > 12 || dst[2] > 12 {
                return;
            }
            for c in 0..3 {
                let v = dst[c] as f32;
                dst[c] = (v + (sheen_rgb[c] - v) * k).round().clamp(0., 255.) as u8;
            }
        };

        // 1. 头顶左上柔光月弧。
        let hx = j[4].0 - 4.0 * s;
        let hy = j[4].1 - 10.5 * s;
        let rx = (10.5 * s).max(2.0);
        let ry = (5.2 * s).max(1.5);
        let x0 = ((hx - rx).floor() as i32).clamp(0, n_i - 1) as usize;
        let x1 = ((hx + rx).ceil() as i32).clamp(0, n_i - 1) as usize;
        let y0 = ((hy - ry).floor() as i32).clamp(0, n_i - 1) as usize;
        let y1 = ((hy + ry).ceil() as i32).clamp(0, n_i - 1) as usize;
        for py in y0..=y1 {
            let dy = (py as f32 - hy) / ry;
            for px in x0..=x1 {
                let dx = (px as f32 - hx) / rx;
                let d2 = dx * dx + dy * dy;
                if d2 < 1.0 {
                    let f = 1.0 - d2;
                    blend_px(px, py, 0.30 * f * f, HEAD, data, &self.pixels);
                }
            }
        }

        // 2. 脊背上方顺曲线延展的丝绸反光带。
        let mid_r = (radii[0] + radii[1] + radii[2]) / 3.0;
        let bw = (mid_r * 0.44).max(1.8);
        let lift = mid_r * 0.48;
        let pts = [
            Point(j[0].0, j[0].1 - lift, 0.),
            Point(spine.0, spine.1 - lift, 0.),
            Point(j[2].0, j[2].1 - lift, 0.),
        ];
        let seg_dist = |px: f32, py: f32, a: Point, b: Point| {
            let abx = b.0 - a.0;
            let aby = b.1 - a.1;
            let len2 = (abx * abx + aby * aby).max(1e-4);
            let t = (((px - a.0) * abx + (py - a.1) * aby) / len2).clamp(0., 1.);
            let qx = a.0 + abx * t;
            let qy = a.1 + aby * t;
            (px - qx).hypot(py - qy)
        };
        let sx0 = (pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min) - bw).floor() as i32;
        let sx1 = (pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max) + bw).ceil() as i32;
        let sy0 = (pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min) - bw).floor() as i32;
        let sy1 = (pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max) + bw).ceil() as i32;
        for py in sy0.clamp(0, n_i - 1) as usize..=sy1.clamp(0, n_i - 1) as usize {
            for px in sx0.clamp(0, n_i - 1) as usize..=sx1.clamp(0, n_i - 1) as usize {
                let d = seg_dist(px as f32, py as f32, pts[0], pts[1])
                    .min(seg_dist(px as f32, py as f32, pts[1], pts[2]));
                if d < bw {
                    let f = 1.0 - d / bw;
                    blend_px(px, py, 0.25 * f * f, 0, data, &self.pixels);
                }
            }
        }
    }

    /// 全速奔跑或急停斜刹时在猫脚后方扬起轻柔的米白脚边淡尘。
    /// @param yaw 水平显示朝向（弧度）
    /// @param phase 周期相位（弧度）
    /// @param intensity 强度（0..=1）
    /// @param dpr 设备像素比
    fn run_dust(&mut self, yaw: f32, phase: f32, intensity: f32, dpr: f32) {
        if intensity <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let (sy, cy_yaw) = yaw.sin_cos();
        let (fwd_x, fwd_y) = (sy, cy_yaw * SIN);
        let base_x = ORIGIN.0 as f32 * dpr - fwd_x * 20.0 * s;
        let base_y = ORIGIN.1 as f32 * dpr - fwd_y * 20.0 * s + 2.0 * s;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.2 * dpr).max(0.8),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let flow = phase.abs() / TAU;
        for k in 0..3 {
            let life = (flow + k as f32 * 0.33).fract();
            let pa = intensity
                * (life / 0.16).min(1.0)
                * ((1.0 - life) / 0.45).clamp(0.0, 1.0);
            if pa <= 0.02 {
                continue;
            }
            let side = (k as f32 - 1.0) * 6.5 * s;
            let r = ((3.4 + 3.2 * life) * s).max(1.8);
            let pad = r + 3.0 * dpr;
            let px = (base_x - fwd_x * 16.0 * life * s + side).clamp(pad, (n - pad).max(pad));
            let py = (base_y - fwd_y * 10.0 * life * s - 9.0 * life * s)
                .clamp(pad, (n - pad).max(pad));
            if let Some(puff) = PathBuilder::from_circle(px, py, r) {
                paint.set_color_rgba8(248, 245, 238, (pa * 115.).round() as u8);
                self.image
                    .stroke_path(&puff, &paint, &stroke, Transform::identity(), None);
                paint.set_color_rgba8(232, 226, 214, (pa * 155.).round() as u8);
                self.image
                    .fill_path(&puff, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        // 全速奔跑时在后脚两侧掠过两条极克制的贴地气流丝，停步即收。
        if intensity > 0.72 {
            let wa = ((intensity - 0.72) / 0.28).clamp(0., 1.) * 0.34;
            let wisp_stroke = Stroke {
                width: (1.15 * dpr).max(0.8),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            let wisp_rgb = if self.xiaohei {
                (176u8, 248u8, 208u8)
            } else {
                (248, 248, 244)
            };
            let pad = 6.0 * dpr;
            for (k, lat) in [-11.0_f32, 11.0_f32].into_iter().enumerate() {
                let shift = ((flow * 1.8 + k as f32 * 0.45).fract()) * 14.0 * s;
                let nx = -fwd_y;
                let ny = fwd_x;
                let p0x = (base_x + nx * lat * s - fwd_x * shift).clamp(pad, (n - pad).max(pad));
                let p0y = (base_y + ny * lat * s * SIN - fwd_y * shift - 4.0 * s)
                    .clamp(pad, (n - pad).max(pad));
                let p1x = (p0x - fwd_x * 16.0 * s).clamp(pad, (n - pad).max(pad));
                let p1y = (p0y - fwd_y * 10.0 * s).clamp(pad, (n - pad).max(pad));
                let mut wisp = PathBuilder::new();
                wisp.move_to(p0x, p0y);
                wisp.line_to(p1x, p1y);
                if let Some(wp) = wisp.finish() {
                    paint.set_color_rgba8(
                        wisp_rgb.0,
                        wisp_rgb.1,
                        wisp_rgb.2,
                        (wa * 255.).round() as u8,
                    );
                    self.image
                        .stroke_path(&wp, &paint, &wisp_stroke, Transform::identity(), None);
                }
            }
        }
    }

    /// 滚轮刨坑期间在猫正前方地面绘制土坑，并随速度向外抛射土块、灰尘团与暖金小星子。
    /// @param yaw 猫的水平显示朝向（弧度），避免坐姿脊柱竖直导致前后方向算反
    /// @param phase 刨坑相位（弧度）
    /// @param alpha 整体透明度（0..=1）
    /// @param intensity 刨坑猛烈程度（0..=1）
    /// @param dpr 设备像素比
    fn scroll_dig(
        &mut self,
        yaw: f32,
        phase: f32,
        alpha: f32,
        intensity: f32,
        dpr: f32,
    ) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let inten = intensity.clamp(0.0, 1.0);
        let n = self.image.width() as f32;
        let (sy, cy_yaw) = yaw.sin_cos();
        let (fwd_x, fwd_y) = (sy, cy_yaw * SIN);
        let pit_rx = (12.5 + 7.5 * inten) * s;
        let pit_ry = (4.5 + 2.5 * inten) * s;
        let pit_pad = pit_rx + 4.0 * dpr;
        let cx = (ORIGIN.0 as f32 * dpr + fwd_x * 24.0 * s)
            .clamp(pit_pad, (n - pit_pad).max(pit_pad));
        let cy = (ORIGIN.1 as f32 * dpr + fwd_y * 24.0 * s)
            .clamp(pit_pad, (n - pit_pad).max(pit_pad));

        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.6 * dpr).max(1.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };

        // 1. 地面土坑：外圈暖沙土堆与亮边，内侧双层深棕凹坑增强立体感。
        if let Some(rim_rect) =
            Rect::from_xywh(cx - pit_rx, cy - pit_ry, pit_rx * 2.0, pit_ry * 2.0)
            && let Some(rim) = PathBuilder::from_oval(rim_rect)
        {
            paint.set_color_rgba8(244, 235, 218, (210. * alpha).round() as u8);
            self.image
                .stroke_path(&rim, &paint, &stroke, Transform::identity(), None);
            paint.set_color_rgba8(204, 158, 108, (225. * alpha).round() as u8);
            self.image
                .fill_path(&rim, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(hole_rect) = Rect::from_xywh(
            cx - pit_rx * 0.78,
            cy - pit_ry * 0.68,
            pit_rx * 1.56,
            pit_ry * 1.36,
        ) && let Some(hole) = PathBuilder::from_oval(hole_rect)
        {
            paint.set_color_rgba8(88, 58, 34, (235. * alpha).round() as u8);
            self.image
                .fill_path(&hole, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(deep_rect) = Rect::from_xywh(
            cx - pit_rx * 0.48,
            cy - pit_ry * 0.40,
            pit_rx * 0.96,
            pit_ry * 0.80,
        ) && let Some(deep) = PathBuilder::from_oval(deep_rect)
        {
            paint.set_color_rgba8(58, 36, 20, (230. * alpha).round() as u8);
            self.image
                .fill_path(&deep, &paint, FillRule::Winding, Transform::identity(), None);
        }

        // 2. 飞溅粒子数量、射程与高度随滚轮速度（intensity）线性放大。
        let count = 4 + (inten * 10.0).round() as usize;
        let flow = phase.abs() / TAU * (1.25 + 0.85 * inten);
        let spread_base = (14.0 + 28.0 * inten) * s;
        let lift_base = (18.0 + 28.0 * inten) * s;
        let draw_star =
            |img: &mut Pixmap, paint: &mut Paint, px: f32, py: f32, sr: f32, pa: f32| {
                let ir = sr * 0.34;
                let mut star = PathBuilder::new();
                star.move_to(px, py - sr);
                star.line_to(px + ir, py - ir);
                star.line_to(px + sr, py);
                star.line_to(px + ir, py + ir);
                star.line_to(px, py + sr);
                star.line_to(px - ir, py + ir);
                star.line_to(px - sr, py);
                star.line_to(px - ir, py - ir);
                star.close();
                if let Some(sp) = star.finish() {
                    paint.set_color_rgba8(255, 255, 246, (pa * 225.).round() as u8);
                    img.stroke_path(&sp, paint, &stroke, Transform::identity(), None);
                    paint.set_color_rgba8(255, 224, 102, (pa * 248.).round() as u8);
                    img.fill_path(&sp, paint, FillRule::Winding, Transform::identity(), None);
                }
            };
        for k in 0..count {
            let kf = k as f32;
            let life = (flow + kf / count as f32).fract();
            let pa = alpha * (life / 0.14).min(1.0) * ((1.0 - life) / 0.38).clamp(0.0, 1.0);
            if pa <= 0.02 {
                continue;
            }
            let side = if k % 2 == 0 { -1.0_f32 } else { 1.0 };
            let jitter = 0.72 + 0.56 * ((kf * 2.13).sin().abs());
            let fling_back = if k % 4 == 0 {
                18.0 + 28.0 * inten
            } else {
                6.0 + 16.0 * inten
            };
            let back = -fwd_x * fling_back * life * s;
            let spread = side * (6.0 * s + spread_base * jitter * life * if k % 4 == 0 { 0.55 } else { 1.0 });
            let arc = (life - 0.72 * life * life).max(0.0) * 3.1;
            let lift = lift_base * jitter * arc * if k % 4 == 0 { 1.25 } else { 1.0 }
                - fwd_y * 6.0 * life * s;
            let r = ((2.6 + 2.2 * inten) * (0.75 + 0.45 * life) * s).max(1.5);
            let pad = r + 3.5 * dpr;
            let px = (cx + back + spread).clamp(pad, (n - pad).max(pad));
            let py = (cy - lift).clamp(pad, (n - pad).max(pad));
            match k % 3 {
                0 => {
                    // 翻飞的小土块：深浅棕分层并带浅色细边，暗色壁纸下也清晰可见。
                    if let Some(rect) = Rect::from_xywh(px - r, py - r * 0.78, r * 2.0, r * 1.56)
                        && let Some(clod) = PathBuilder::from_oval(rect)
                    {
                        paint.set_color_rgba8(244, 232, 212, (pa * 185.).round() as u8);
                        self.image
                            .stroke_path(&clod, &paint, &stroke, Transform::identity(), None);
                        if k % 2 == 0 {
                            paint.set_color_rgba8(158, 107, 67, (pa * 240.).round() as u8);
                        } else {
                            paint.set_color_rgba8(117, 75, 43, (pa * 240.).round() as u8);
                        }
                        self.image.fill_path(
                            &clod,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                1 => {
                    // 暖米白灰尘团。
                    let dr = (r * 1.18).max(1.8);
                    if let Some(puff) = PathBuilder::from_circle(px, py, dr) {
                        paint.set_color_rgba8(248, 245, 238, (pa * 165.).round() as u8);
                        self.image
                            .stroke_path(&puff, &paint, &stroke, Transform::identity(), None);
                        paint.set_color_rgba8(230, 221, 204, (pa * 210.).round() as u8);
                        self.image.fill_path(
                            &puff,
                            &paint,
                            FillRule::Winding,
                            Transform::identity(),
                            None,
                        );
                    }
                }
                _ => {
                    // 暖金四角小星子，高速滚轮额外再添一点细小亮星。
                    let sr = (r * (1.05 + 0.35 * (life * TAU).sin())).max(2.4);
                    draw_star(&mut self.image, &mut paint, px, py, sr, pa);
                    if inten > 0.45 {
                        let sx = (px + side * r * 1.3).clamp(pad, (n - pad).max(pad));
                        let sy = (py - r * 0.9).clamp(pad, (n - pad).max(pad));
                        draw_star(
                            &mut self.image,
                            &mut paint,
                            sx,
                            sy,
                            (sr * 0.58).max(1.7),
                            pa * 0.85,
                        );
                    }
                }
            }
        }
    }

    /// 在猫身后地面绘制随持续滚轮慢慢堆高的暖棕小土堆、鹅卵石粒与点缀星尘。
    /// @param yaw 猫的水平显示朝向（弧度），确保坐姿时土堆仍在猫背后
    /// @param mound 累计土堆体积
    /// @param alpha 整体透明度（0..=1）
    /// @param dpr 设备像素比
    fn dig_mound(&mut self, yaw: f32, mound: f32, alpha: f32, dpr: f32) {
        if alpha <= 0.02 || mound <= 0.01 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let (sy, cy_yaw) = yaw.sin_cos();
        let (fwd_x, fwd_y) = (sy, cy_yaw * SIN);
        // 与口水潭保持相同的平滑对数增长曲线，不设逻辑上限，绘制侧按安全边距钳制。
        let raw_rx = (9.5 + 18.0 * mound.sqrt().min(1.0) + 18.0 * (mound * 0.70).ln_1p()) * s;
        let raw_h = (5.0 + 11.0 * mound.sqrt().min(1.0) + 12.0 * (mound * 0.65).ln_1p()) * s;
        let bx_raw = ORIGIN.0 as f32 * dpr - fwd_x * 28.0 * s;
        let by_raw = ORIGIN.1 as f32 * dpr - fwd_y * 28.0 * s;
        let margin = 4.0 * dpr;
        let cx = bx_raw.clamp(
            margin + 8.0 * s,
            (n - margin - 8.0 * s).max(margin + 8.0 * s),
        );
        let by = by_raw.clamp(
            margin + 8.0 * s,
            (n - margin - 6.0 * s).max(margin + 8.0 * s),
        );
        let max_rx = ((cx.min(n - cx) - margin) / 1.08).max(6.0 * s);
        let max_h = ((by - margin) / 1.2).max(4.0 * s);
        let rx = raw_rx.min(max_rx);
        let h = raw_h.min(max_h);
        let ry = (rx * 0.28).min(n - by - margin).max(2.0 * s);

        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.8 * dpr).max(1.1),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        // 1. 贴地柔影。
        if let Some(sr) = Rect::from_xywh(cx - rx * 1.06, by - ry * 0.5, rx * 2.12, ry * 1.5)
            && let Some(sh) = PathBuilder::from_oval(sr)
        {
            paint.set_color_rgba8(0, 0, 0, (38. * alpha).round() as u8);
            self.image
                .fill_path(&sh, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let build_dome = |dx: f32, drx: f32, dh: f32| {
            let mut pb = PathBuilder::new();
            let mx = cx + dx;
            pb.move_to(mx - drx, by);
            pb.quad_to(mx - drx * 0.45, by - dh * 1.18, mx, by - dh);
            pb.quad_to(mx + drx * 0.45, by - dh * 1.18, mx + drx, by);
            pb.quad_to(mx, by + ry * 0.95, mx - drx, by);
            pb.close();
            pb.finish()
        };
        // 2. 体积增大后在侧边鼓起一小块副土丘。
        if mound > 0.35 {
            let sub = ((mound - 0.35) / 0.8).clamp(0., 1.);
            if let Some(side_hill) = build_dome(rx * 0.48, rx * 0.54 * sub, h * 0.58 * sub) {
                paint.set_color_rgba8(246, 240, 228, (205. * alpha).round() as u8);
                self.image.stroke_path(
                    &side_hill,
                    &paint,
                    &stroke,
                    Transform::identity(),
                    None,
                );
                paint.set_color_rgba8(146, 98, 56, (240. * alpha).round() as u8);
                self.image.fill_path(
                    &side_hill,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        // 大土堆在另一侧再鼓起一小块肩丘，增强层次感。
        if mound > 1.6 {
            let sub2 = ((mound - 1.6) / 1.4).clamp(0., 1.);
            if let Some(left_hill) = build_dome(-rx * 0.46, rx * 0.50 * sub2, h * 0.66 * sub2) {
                paint.set_color_rgba8(246, 240, 228, (205. * alpha).round() as u8);
                self.image.stroke_path(
                    &left_hill,
                    &paint,
                    &stroke,
                    Transform::identity(),
                    None,
                );
                paint.set_color_rgba8(152, 102, 60, (240. * alpha).round() as u8);
                self.image.fill_path(
                    &left_hill,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        // 3. 主土丘：浅色贴纸边、暖棕主体、右下背光面与左上受光沙坡。
        if let Some(hill) = build_dome(0., rx, h) {
            paint.set_color_rgba8(246, 240, 228, (220. * alpha).round() as u8);
            self.image
                .stroke_path(&hill, &paint, &stroke, Transform::identity(), None);
            paint.set_color_rgba8(166, 114, 68, (248. * alpha).round() as u8);
            self.image
                .fill_path(&hill, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let mut shade = PathBuilder::new();
        shade.move_to(cx + rx * 0.05, by - h * 0.92);
        shade.quad_to(cx + rx * 0.52, by - h * 0.88, cx + rx * 0.90, by - ry * 0.05);
        shade.quad_to(cx + rx * 0.35, by + ry * 0.55, cx - rx * 0.12, by + ry * 0.15);
        shade.close();
        if let Some(sp) = shade.finish() {
            paint.set_color_rgba8(124, 80, 44, (165. * alpha).round() as u8);
            self.image
                .fill_path(&sp, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let mut lit = PathBuilder::new();
        lit.move_to(cx - rx * 0.58, by - h * 0.18);
        lit.quad_to(cx - rx * 0.34, by - h * 0.82, cx + rx * 0.04, by - h * 0.84);
        lit.quad_to(cx - rx * 0.16, by - h * 0.44, cx - rx * 0.58, by - h * 0.18);
        lit.close();
        if let Some(lp) = lit.finish() {
            paint.set_color_rgba8(214, 168, 116, (160. * alpha).round() as u8);
            self.image
                .fill_path(&lp, &paint, FillRule::Winding, Transform::identity(), None);
        }
        // 4. 坡面嵌着几颗小土砾和闪烁金星尘。
        let pebbles = 2 + (mound.min(2.4) * 1.7).round() as usize;
        for (i, &(ox, oy, rr)) in [
            (-0.42, 0.32, 1.8),
            (0.26, 0.42, 1.6),
            (-0.10, 0.62, 1.5),
            (0.46, 0.20, 1.4),
            (-0.26, 0.16, 1.7),
            (0.12, 0.22, 1.3),
        ]
        .iter()
        .take(pebbles)
        .enumerate()
        {
            let px = (cx + ox * rx).clamp(margin, n - margin);
            let py = (by - oy * h).clamp(margin, n - margin);
            if let Some(peb) = PathBuilder::from_circle(px, py, (rr * s).max(1.0)) {
                if i % 2 == 0 {
                    paint.set_color_rgba8(110, 70, 38, (235. * alpha).round() as u8);
                } else {
                    paint.set_color_rgba8(224, 182, 128, (225. * alpha).round() as u8);
                }
                self.image
                    .fill_path(&peb, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        let stars = 1 + (mound.min(2.0)).floor() as usize;
        for &(ox, oy, sr) in [(-0.22, 0.72, 2.5), (0.34, 0.56, 2.1), (0.04, 0.90, 2.3)]
            .iter()
            .take(stars)
        {
            let px = (cx + ox * rx).clamp(margin, n - margin);
            let py = (by - oy * h).clamp(margin, n - margin);
            let r = (sr * s).max(1.8);
            let ir = r * 0.34;
            let mut star = PathBuilder::new();
            star.move_to(px, py - r);
            star.line_to(px + ir, py - ir);
            star.line_to(px + r, py);
            star.line_to(px + ir, py + ir);
            star.line_to(px, py + r);
            star.line_to(px - ir, py + ir);
            star.line_to(px - r, py);
            star.line_to(px - ir, py - ir);
            star.close();
            if let Some(sp) = star.finish() {
                paint.set_color_rgba8(255, 255, 246, (215. * alpha).round() as u8);
                self.image
                    .stroke_path(&sp, &paint, &stroke, Transform::identity(), None);
                paint.set_color_rgba8(255, 224, 102, (245. * alpha).round() as u8);
                self.image
                    .fill_path(&sp, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    /// 在猫头、肩胸和脊背上绘制飞溅沾毛的小土粒与闪烁暖金星尘。
    /// @param j 缩放并平移到画布坐标的关节数组
    /// @param amount 沾毛程度（0..=1）
    /// @param phase 星尘闪烁相位（秒）
    /// @param dpr 设备像素比
    fn dig_coat(&mut self, j: &[Point; 43], amount: f32, phase: f32, dpr: f32) {
        if amount <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let margin = 3.0 * dpr;
        let spots = [
            // 局部方向轴 j[7..10] 在 draw 中已乘过 s，这里不再重复乘 s。
            j[4].along(j[7], 7.0).along(j[8], 9.0),
            j[4].along(j[7], -8.0).along(j[8], 5.0),
            j[2].mix(j[10], 0.55),
            j[2].mix(j[15], 0.55),
            Point(j[1].0 - 4.0 * s, j[1].1 - 6.0 * s, 0.),
            Point(j[1].0 + 5.0 * s, j[1].1 - 3.0 * s, 0.),
            j[0].mix(j[1], 0.45),
            Point(j[0].0 + 3.0 * s, j[0].1 - 7.0 * s, 0.),
        ];
        let count = (2.0 + amount * 6.0).round() as usize;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.2 * dpr).max(0.8),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        for (i, &pt) in spots.iter().take(count.min(spots.len())).enumerate() {
            let px = pt.0.clamp(margin, (n - margin).max(margin));
            let py = pt.1.clamp(margin, (n - margin).max(margin));
            let fade = (amount * 1.15 - i as f32 * 0.08).clamp(0., 1.);
            if fade <= 0.04 {
                continue;
            }
            if i % 2 == 0 {
                // 暖沙/红棕小土粒，加一层浅边保证黑猫身上同样清晰。
                let r = ((1.9 + (i % 3) as f32 * 0.45) * s).max(1.2);
                if let Some(speck) = PathBuilder::from_circle(px, py, r) {
                    paint.set_color_rgba8(246, 236, 218, (175. * fade).round() as u8);
                    self.image
                        .stroke_path(&speck, &paint, &stroke, Transform::identity(), None);
                    paint.set_color_rgba8(184, 128, 74, (240. * fade).round() as u8);
                    self.image.fill_path(
                        &speck,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            } else {
                // 随相位轻闪的小金星尘。
                let twinkle = 0.72 + 0.36 * (phase * 5.2 + i as f32 * 1.7).sin();
                let r = (2.6 * twinkle * s).max(1.8);
                let ir = r * 0.34;
                let mut star = PathBuilder::new();
                star.move_to(px, py - r);
                star.line_to(px + ir, py - ir);
                star.line_to(px + r, py);
                star.line_to(px + ir, py + ir);
                star.line_to(px, py + r);
                star.line_to(px - ir, py + ir);
                star.line_to(px - r, py);
                star.line_to(px - ir, py - ir);
                star.close();
                if let Some(sp) = star.finish() {
                    paint.set_color_rgba8(255, 255, 246, (215. * fade).round() as u8);
                    self.image
                        .stroke_path(&sp, &paint, &stroke, Transform::identity(), None);
                    paint.set_color_rgba8(255, 224, 102, (245. * fade).round() as u8);
                    self.image
                        .fill_path(&sp, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
    }

    /// 深夜睡眠时在猫头斜上方绘制一枚带微光晕与闪烁星点的迷你暖金弯月。
    /// @param head 头部中心画布坐标
    /// @param phase 睡眠特效循环相位
    /// @param dpr 设备像素比
    fn night_moon(&mut self, head: Point, phase: f32, dpr: f32) {
        let s = self.scale;
        let n = self.image.width() as f32;
        let r = (7.2 * s).max(4.6 * dpr);
        let pad = r * 1.6 + 3.5 * dpr;
        let bob = (phase * TAU).sin() * 2.5 * s;
        let cx = (head.0 - 20.0 * s).clamp(pad, (n - pad).max(pad));
        let cy = (head.1 - 30.0 * s + bob).clamp(pad, (n - pad).max(pad));
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        if let Some(glow) = PathBuilder::from_circle(cx, cy, r * 1.45) {
            paint.set_color_rgba8(255, 232, 148, 52);
            self.image
                .fill_path(&glow, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let Some(outer) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut cutout = PathBuilder::new();
        cutout.move_to(cx + r * 0.15, cy - r * 0.95);
        cutout.quad_to(cx + r * 1.15, cy - r * 0.55, cx + r * 0.92, cy + r * 0.42);
        cutout.quad_to(cx + r * 0.55, cy + r * 1.05, cx - r * 0.28, cy + r * 0.92);
        cutout.quad_to(cx + r * 0.32, cy + r * 0.58, cx + r * 0.32, cy - r * 0.08);
        cutout.quad_to(cx + r * 0.32, cy - r * 0.62, cx + r * 0.15, cy - r * 0.95);
        cutout.close();
        let stroke = Stroke {
            width: 2.2 * dpr,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        if let Some(moon) = cutout.finish().or(Some(outer)) {
            paint.set_color_rgba8(246, 246, 243, 210);
            self.image
                .stroke_path(&moon, &paint, &stroke, Transform::identity(), None);
            paint.set_color_rgba8(246, 214, 112, 235);
            self.image.fill_path(
                &moon,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        // 弯月右上角一颗轻柔闪烁的小星点。
        let twinkle = 0.55 + 0.45 * (phase * TAU * 1.5).sin().abs();
        let sx = (cx + r * 1.35).clamp(4.0 * dpr, (n - 4.0 * dpr).max(4.0 * dpr));
        let sy = (cy - r * 0.75).clamp(4.0 * dpr, (n - 4.0 * dpr).max(4.0 * dpr));
        if let Some(star) = PathBuilder::from_circle(sx, sy, (1.45 * dpr) * twinkle) {
            paint.set_color_rgba8(255, 244, 186, (220. * twinkle).round() as u8);
            self.image
                .fill_path(&star, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    /// 波浪抖毛期间在头侧绘制随相位闪动的双侧抖动弧线。
    /// @param head 头部中心画布坐标
    /// @param phase 抖毛进度（0..=1）
    /// @param alpha 整体透明度（0..=1）
    /// @param dpr 设备像素比
    fn shake_lines(&mut self, head: Point, phase: f32, alpha: f32, dpr: f32) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let pad = 6.0 * dpr;
        let pulse = 0.55 + 0.45 * (phase * 14.0 * TAU).sin().abs();
        let a = alpha * pulse;
        let stroke_w = (1.8 * s).max(1.2 * dpr);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let mut stroke = Stroke {
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let core_rgb = if self.xiaohei {
            (126u8, 240u8, 176u8)
        } else {
            (255, 224, 118)
        };
        for side in [-1.0_f32, 1.0_f32] {
            for offset in [0.0_f32, 6.5_f32] {
                let x = (head.0 + side * (25.0 + offset) * s).clamp(pad, (n - pad).max(pad));
                let y = (head.1 - 4.0 * s).clamp(pad + 9.0 * s, (n - pad - 9.0 * s).max(pad));
                let mut arc = PathBuilder::new();
                arc.move_to(
                    (x - side * 2.5 * s).clamp(pad, (n - pad).max(pad)),
                    (y - 9.0 * s).clamp(pad, (n - pad).max(pad)),
                );
                arc.quad_to(
                    (x + side * 4.5 * s).clamp(pad, (n - pad).max(pad)),
                    y,
                    (x - side * 2.5 * s).clamp(pad, (n - pad).max(pad)),
                    (y + 9.0 * s).clamp(pad, (n - pad).max(pad)),
                );
                if let Some(path) = arc.finish() {
                    stroke.width = stroke_w + 2.4 * dpr;
                    paint.set_color_rgba8(246, 246, 243, (235. * a).round() as u8);
                    self.image
                        .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    stroke.width = stroke_w;
                    paint.set_color_rgba8(core_rgb.0, core_rgb.1, core_rgb.2, (255. * a).round() as u8);
                    self.image
                        .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
    }

    /// 切换特殊形态歪头观望时在头顶轻柔浮现一枚白边小问号，锚定在耳尖上方避免与耳朵重合。
    /// @param j 画布上的 43 个关节
    /// @param alpha 整体透明度（0..=1）
    /// @param side 偏头方向（-1 左，+1 右）
    /// @param phase 浮动相位
    /// @param dpr 设备像素比
    fn question_mark(&mut self, j: &[Point; 43], alpha: f32, side: f32, phase: f32, dpr: f32) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let head = j[4];
        let ear_top = j[5].1.min(j[6].1).min(head.1 - 24.0 * s);
        let bob = (phase * TAU).sin() * 2.4 * s;
        let u = (1.0 * s).max(0.65 * dpr);
        let pad = 12.0 * u + 3.0 * dpr;
        let cx = (head.0 + side * (18.0 * s + 5.0 * dpr)).clamp(pad, (n - pad).max(pad));
        let cy = (ear_top - (8.5 * u + 6.5 * dpr) + bob).clamp(pad, (n - pad).max(pad));
        let core_rgb = if self.xiaohei {
            (126u8, 240u8, 176u8)
        } else {
            (255, 214, 78)
        };
        let mut q = PathBuilder::new();
        q.move_to(cx - 4.5 * u, cy - 4.5 * u);
        q.quad_to(cx - 4.5 * u, cy - 10.5 * u, cx + 0.5 * u, cy - 10.5 * u);
        q.quad_to(cx + 5.5 * u, cy - 10.5 * u, cx + 5.0 * u, cy - 5.2 * u);
        q.quad_to(cx + 4.5 * u, cy - 2.0 * u, cx + 0.5 * u, cy - 0.5 * u);
        q.line_to(cx + 0.5 * u, cy + 2.8 * u);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let mut stroke = Stroke {
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if let Some(stem) = q.finish() {
            stroke.width = (2.6 * u) + 2.8 * dpr;
            paint.set_color_rgba8(246, 246, 243, (240. * alpha).round() as u8);
            self.image
                .stroke_path(&stem, &paint, &stroke, Transform::identity(), None);
            stroke.width = (2.6 * u).max(1.6 * dpr);
            paint.set_color_rgba8(core_rgb.0, core_rgb.1, core_rgb.2, (255. * alpha).round() as u8);
            self.image
                .stroke_path(&stem, &paint, &stroke, Transform::identity(), None);
        }
        let dot_r = (1.8 * u).max(1.3 * dpr);
        if let Some(halo) = PathBuilder::from_circle(cx + 0.5 * u, cy + 7.2 * u, dot_r + 1.4 * dpr)
        {
            paint.set_color_rgba8(246, 246, 243, (240. * alpha).round() as u8);
            self.image
                .fill_path(&halo, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(dot) = PathBuilder::from_circle(cx + 0.5 * u, cy + 7.2 * u, dot_r) {
            paint.set_color_rgba8(core_rgb.0, core_rgb.1, core_rgb.2, (255. * alpha).round() as u8);
            self.image
                .fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    /// 踩完口水或刨完土跑开后在地面绘制渐淡的湿脚印 / 淡土色小梅花印。
    /// @param prints 最多 12 枚同屏可见的地面脚印（相对于当前猫原点）
    /// @param dpr 设备像素比
    fn paw_prints(&mut self, prints: &[Option<PawPrint>; 12], dpr: f32) {
        let s = self.scale;
        let n = self.image.width() as f32;
        let margin = 6.0 * dpr;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (0.9 * dpr).max(0.6),
            ..Stroke::default()
        };
        for p in prints.iter().flatten() {
            if p.alpha <= 0.02 {
                continue;
            }
            let cx = ORIGIN.0 as f32 * dpr + p.dx * dpr;
            let cy = ORIGIN.1 as f32 * dpr + p.dy * dpr;
            if cx < margin || cx > n - margin || cy < margin || cy > n - margin {
                continue;
            }
            let (sy, cy_yaw) = p.yaw.sin_cos();
            let (fill_rgb, rim_rgb) = match p.kind {
                PawPrintKind::Wet => ((156, 214, 255), (232, 246, 255)),
                PawPrintKind::Dirt => ((158, 108, 68), (228, 206, 178)),
            };
            let size_k = 0.78 + 0.22 * p.strength.clamp(0., 1.);
            let pr = (3.1 * size_k * s).max(1.4);
            let mut pad_path = PathBuilder::new();
            if let Some(rect) = Rect::from_xywh(cx - pr, cy - pr * 0.56, pr * 2., pr * 1.12) {
                pad_path.push_oval(rect);
            }
            for (fwd, side) in [(4.2, -2.9), (5.0, 0.0), (4.2, 2.9)] {
                let tx = cx + (sy * fwd + cy_yaw * side) * size_k * s;
                let ty = cy + (cy_yaw * fwd - sy * side) * SIN * size_k * s;
                pad_path.push_circle(tx, ty, (1.45 * size_k * s).max(0.8));
            }
            if let Some(path) = pad_path.finish() {
                paint.set_color_rgba8(
                    rim_rgb.0,
                    rim_rgb.1,
                    rim_rgb.2,
                    (170. * p.alpha).round() as u8,
                );
                self.image
                    .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                paint.set_color_rgba8(
                    fill_rgb.0,
                    fill_rgb.1,
                    fill_rgb.2,
                    (215. * p.alpha).round() as u8,
                );
                self.image
                    .fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    /// 在嘴边绘制复制事件叼起的暖奶油色高对比小信纸（贴纸白边、折角、墨迹横线与印章点）；
    /// 敲键或点击时沿着清晰弧线向前递送，并带拖尾星点与完成闪光。
    /// @param j 画布像素空间下的 43 个关节
    /// @param phase 轻颤相位
    /// @param drop 吐掉飘落或递送进度（0..=1）
    /// @param tossed 为真时向前上方抛出一段清晰弧线并附带星光
    /// @param dpr 设备像素比
    fn carry_note(&mut self, j: &[Point; 43], phase: f32, drop: f32, tossed: bool, dpr: f32) {
        let s = self.scale;
        if j[9].2 < -0.58 * s && !tossed {
            return;
        }
        let alpha = if tossed {
            1. - smooth(drop, 0.65, 1.0)
        } else {
            (1. - drop).clamp(0., 1.)
        };
        if alpha <= 0.02 {
            return;
        }
        let n = self.image.width() as f32;
        let pad = 14.0 * dpr;
        let dot_pad = 4.0 * dpr;
        let anchor = j[4].along(j[9], 20.0).along(j[8], -10.5);
        let dir_x = if j[9].0 >= 0. { 1.0_f32 } else { -1.0_f32 };
        let reach = (46.0 * s).max(34.0 * dpr);
        let lift = (26.0 * s).max(18.0 * dpr);
        let (raw_cx, raw_cy, angle, w, h) = if tossed {
            let w = (17.0 * s).max(12.8 * dpr);
            let h = (11.5 * s).max(8.8 * dpr);
            let start_x = anchor.0 + dir_x * (w * 0.45 + 2.0 * dpr);
            let start_y = anchor.1 + h * 0.25;
            let arc_y = -lift * (PI * drop).sin() + 7.0 * s * drop;
            (
                start_x + dir_x * reach * drop,
                start_y + arc_y,
                dir_x * drop * 1.1,
                w,
                h,
            )
        } else {
            let w = (15.5 * s).max(11.5 * dpr);
            let h = (10.5 * s).max(8.0 * dpr);
            (
                anchor.0 + dir_x * (w * 0.45 + 2.0 * dpr) + phase.sin() * 1.6 * s + drop * 6.0 * s,
                anchor.1 + h * 0.25 + drop * 16.0 * s,
                0.16 * phase.cos() + drop * 0.45,
                w,
                h,
            )
        };
        let cx = raw_cx.clamp(pad, (n - pad).max(pad));
        let cy = raw_cy.clamp(pad, (n - pad).max(pad));
        let (sa, ca) = angle.sin_cos();
        let xform = Transform::from_row(ca, sa, -sa, ca, cx, cy);
        let Some(rect) = Rect::from_xywh(-w * 0.5, -h * 0.5, w, h) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let seal_rgb = if self.xiaohei {
            (56_u8, 212_u8, 130_u8)
        } else {
            (232_u8, 92_u8, 92_u8)
        };
        if tossed {
            let trail_rgb = if self.xiaohei {
                (214_u8, 255_u8, 232_u8)
            } else {
                (255_u8, 246_u8, 214_u8)
            };
            let start_x = anchor.0 + dir_x * (w * 0.45 + 2.0 * dpr);
            let start_y = anchor.1 + h * 0.25;
            for k in 1..=3 {
                let f = k as f32 * 0.14;
                let back = (drop - f).max(0.);
                let sx = (start_x + dir_x * reach * back).clamp(dot_pad, (n - dot_pad).max(dot_pad));
                let sy = (start_y
                    - lift * (PI * back).sin()
                    + 7.0 * s * back
                    + (k as f32 - 2.) * 3.2 * s)
                    .clamp(dot_pad, (n - dot_pad).max(dot_pad));
                if let Some(dot) = PathBuilder::from_circle(sx, sy, (2.1 * dpr).max(1.4)) {
                    paint.set_color_rgba8(
                        trail_rgb.0,
                        trail_rgb.1,
                        trail_rgb.2,
                        (alpha * (0.95 - f) * 255.).round() as u8,
                    );
                    self.image
                        .fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
        let slip = PathBuilder::from_rect(rect);
        let halo_stroke = Stroke {
            width: (2.6 * dpr).max(1.8),
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        paint.set_color_rgba8(246, 246, 243, (245. * alpha).round() as u8);
        self.image
            .stroke_path(&slip, &paint, &halo_stroke, xform, None);
        paint.set_color_rgba8(255, 246, 206, (252. * alpha).round() as u8);
        self.image
            .fill_path(&slip, &paint, FillRule::Winding, xform, None);
        let border_stroke = Stroke {
            width: (1.5 * dpr).max(1.0),
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        paint.set_color_rgba8(54, 46, 38, (240. * alpha).round() as u8);
        self.image
            .stroke_path(&slip, &paint, &border_stroke, xform, None);
        // 右上角折角小三角阴影。
        let mut fold = PathBuilder::new();
        fold.move_to(w * 0.18, -h * 0.5);
        fold.line_to(w * 0.5, -h * 0.16);
        fold.line_to(w * 0.18, -h * 0.16);
        fold.close();
        if let Some(fp) = fold.finish() {
            paint.set_color_rgba8(232, 208, 146, (245. * alpha).round() as u8);
            self.image
                .fill_path(&fp, &paint, FillRule::Winding, xform, None);
        }
        // 两条醒目横线模拟信纸字迹。
        let mut lines = PathBuilder::new();
        lines.move_to(-w * 0.34, -h * 0.14);
        lines.line_to(w * 0.12, -h * 0.14);
        lines.move_to(-w * 0.34, h * 0.18);
        lines.line_to(w * 0.04, h * 0.18);
        if let Some(lp) = lines.finish() {
            let line_stroke = Stroke {
                width: (1.15 * dpr).max(0.85),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            paint.set_color_rgba8(98, 86, 72, (225. * alpha).round() as u8);
            self.image
                .stroke_path(&lp, &paint, &line_stroke, xform, None);
        }
        // 右下角彩色小印章点，增强小尺寸下的视觉锚点。
        if let Some(seal) = PathBuilder::from_circle(w * 0.24, h * 0.20, (1.45 * dpr).max(1.1)) {
            paint.set_color_rgba8(
                seal_rgb.0,
                seal_rgb.1,
                seal_rgb.2,
                (245. * alpha).round() as u8,
            );
            self.image
                .fill_path(&seal, &paint, FillRule::Winding, xform, None);
        }
        // 递送尾段弹出两颗四角小星芒。
        if tossed && (0.40..=0.95).contains(&drop) {
            let sp = ((drop - 0.40) / 0.55).clamp(0., 1.);
            let sa_star = (PI * sp).sin() * alpha;
            let sr = (3.4 * dpr).max(2.2) * (0.65 + 0.35 * sa_star);
            let spark_st = Stroke {
                width: (1.2 * dpr).max(0.85),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            for (ox, oy) in [(w * 0.68, -h * 0.48), (-w * 0.62, h * 0.36)] {
                let sx = (cx + ox).clamp(dot_pad, (n - dot_pad).max(dot_pad));
                let sy = (cy + oy).clamp(dot_pad, (n - dot_pad).max(dot_pad));
                let mut star = PathBuilder::new();
                star.move_to(sx, (sy - sr).clamp(dot_pad, (n - dot_pad).max(dot_pad)));
                star.line_to(sx, (sy + sr).clamp(dot_pad, (n - dot_pad).max(dot_pad)));
                star.move_to((sx - sr).clamp(dot_pad, (n - dot_pad).max(dot_pad)), sy);
                star.line_to((sx + sr).clamp(dot_pad, (n - dot_pad).max(dot_pad)), sy);
                if let Some(sp_path) = star.finish() {
                    paint.set_color_rgba8(
                        seal_rgb.0,
                        seal_rgb.1,
                        seal_rgb.2,
                        (240. * sa_star).round() as u8,
                    );
                    self.image.stroke_path(
                        &sp_path,
                        &paint,
                        &spark_st,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
    }

    /// 桌面通知到达瞬间在耳尖斜上方绘制白边弹性感叹号，避开耳朵与额头。
    /// @param j 画布上的 43 个关节
    /// @param alpha 整体透明度（0..=1）
    /// @param phase 动画进度（0..=1）
    /// @param dpr 设备像素比
    fn notify_alert(&mut self, j: &[Point; 43], alpha: f32, phase: f32, dpr: f32) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let head = j[4];
        let ear_top = j[5].1.min(j[6].1).min(head.1 - 24.0 * s);
        let side = if j[9].0 >= 0. { 1.0_f32 } else { -1.0_f32 };
        let pop = 0.78 + 0.28 * (std::f32::consts::FRAC_PI_2 * (phase / 0.22).min(1.)).sin();
        let u = (1.0 * s).max(0.68 * dpr) * pop;
        let pad = 12.0 * u + 3.0 * dpr;
        let cx = (head.0 + side * (12.0 * s + 6.0 * dpr)).clamp(pad, (n - pad).max(pad));
        let cy = (ear_top - (7.5 * u + 7.5 * dpr)).clamp(pad, (n - pad).max(pad));
        let core_rgb = if self.xiaohei {
            (126u8, 240u8, 176u8)
        } else {
            (255, 206, 66)
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let mut stroke = Stroke {
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let mut bar = PathBuilder::new();
        bar.move_to(cx, cy - 8.5 * u);
        bar.line_to(cx, cy + 1.5 * u);
        if let Some(bp) = bar.finish() {
            stroke.width = 2.8 * u + 3.0 * dpr;
            paint.set_color_rgba8(246, 246, 243, (245. * alpha).round() as u8);
            self.image
                .stroke_path(&bp, &paint, &stroke, Transform::identity(), None);
            stroke.width = (2.8 * u).max(1.8 * dpr);
            paint.set_color_rgba8(core_rgb.0, core_rgb.1, core_rgb.2, (255. * alpha).round() as u8);
            self.image
                .stroke_path(&bp, &paint, &stroke, Transform::identity(), None);
        }
        let dot_r = (1.85 * u).max(1.35 * dpr);
        if let Some(halo) = PathBuilder::from_circle(cx, cy + 6.2 * u, dot_r + 1.5 * dpr) {
            paint.set_color_rgba8(246, 246, 243, (245. * alpha).round() as u8);
            self.image
                .fill_path(&halo, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(dot) = PathBuilder::from_circle(cx, cy + 6.2 * u, dot_r) {
            paint.set_color_rgba8(core_rgb.0, core_rgb.1, core_rgb.2, (255. * alpha).round() as u8);
            self.image
                .fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    /// 插上电源瞬间在头顶斜上方闪现迷你闪电微光与两颗小星花。
    /// @param j 画布上的 43 个关节
    /// @param progress 动画进度（0..=1）
    /// @param dpr 设备像素比
    fn power_spark(&mut self, j: &[Point; 43], progress: f32, dpr: f32) {
        let p = progress.clamp(0., 1.);
        let alpha = smooth(p, 0., 0.14) * (1. - smooth(p, 0.72, 1.));
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let pad = 10.0 * dpr;
        let cx = (j[4].0 + 18.0 * s).clamp(pad, (n - pad).max(pad));
        let cy = (j[4].1 - (26.0 + 8.0 * p) * s).clamp(pad, (n - pad).max(pad));
        let u = (1.1 * s).max(0.75 * dpr);
        let bolt = [
            Point(cx + 1.8 * u, cy - 6.2 * u, 0.),
            Point(cx - 2.4 * u, cy + 0.2 * u, 0.),
            Point(cx + 0.4 * u, cy + 0.2 * u, 0.),
            Point(cx - 1.8 * u, cy + 6.2 * u, 0.),
        ];
        let core = if self.xiaohei { 0x46eb96 } else { 0xffcf38 };
        self.stroke(&bolt, WHITE, (4.0 * s).max(2.6 * dpr), false, alpha);
        self.stroke(&bolt, core, (2.0 * s).max(1.3 * dpr), false, alpha);
        let sr = (2.4 * s).max(1.5 * dpr) * (0.65 + 0.35 * (p * TAU * 2.0).sin().abs());
        for (ox, oy) in [(7.0_f32, -4.0_f32), (-7.0, 3.0)] {
            let sx = (cx + ox * s).clamp(pad, (n - pad).max(pad));
            let sy = (cy + oy * s).clamp(pad, (n - pad).max(pad));
            self.stroke(
                &[Point(sx, sy - sr, 0.), Point(sx, sy + sr, 0.)],
                core,
                (1.1 * dpr).max(0.8),
                false,
                alpha * 0.9,
            );
            self.stroke(
                &[Point(sx - sr, sy, 0.), Point(sx + sr, sy, 0.)],
                core,
                (1.1 * dpr).max(0.8),
                false,
                alpha * 0.9,
            );
        }
    }

    /// 整点轻报时在耳尖斜上方绘制一枚指向当前整点的极简小圆钟气泡。
    /// @param j 画布上的 43 个关节
    /// @param alpha 整体透明度（0..=1）
    /// @param phase 动画进度（0..=1）
    /// @param hour 当前整点（1..=12）
    /// @param side 水平偏移方向（-1 左，+1 右），用于避让 MEOW 气泡
    /// @param dpr 设备像素比
    fn hour_chime(
        &mut self,
        j: &[Point; 43],
        alpha: f32,
        phase: f32,
        hour: u8,
        side: f32,
        dpr: f32,
    ) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let head = j[4];
        let ear_top = j[5].1.min(j[6].1).min(head.1 - 24.0 * s);
        let r = (11.5 * s).max(7.8 * dpr);
        let pad = r + 4.5 * dpr;
        let bob = (phase * TAU).sin() * 2.2 * s;
        let cx = (head.0 + side * (24.0 * s + 6.0 * dpr)).clamp(pad, (n - pad).max(pad));
        let cy = (ear_top - r - 6.0 * dpr + bob).clamp(pad, (n - pad).max(pad));
        let rim_rgb = if self.xiaohei {
            (47u8, 184u8, 111u8)
        } else {
            (72, 64, 54)
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let mut stroke = Stroke {
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if let Some(halo) = PathBuilder::from_circle(cx, cy, r + 2.0 * dpr) {
            paint.set_color_rgba8(246, 246, 243, (245. * alpha).round() as u8);
            self.image
                .fill_path(&halo, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(dial) = PathBuilder::from_circle(cx, cy, r) {
            paint.set_color_rgba8(0xfd, 0xfa, 0xf0, (250. * alpha).round() as u8);
            self.image
                .fill_path(&dial, &paint, FillRule::Winding, Transform::identity(), None);
            stroke.width = (1.5 * dpr).max(1.0);
            paint.set_color_rgba8(rim_rgb.0, rim_rgb.1, rim_rgb.2, (245. * alpha).round() as u8);
            self.image
                .stroke_path(&dial, &paint, &stroke, Transform::identity(), None);
        }
        // 四个整点刻度（12/3/6/9）。
        stroke.width = (1.0 * dpr).max(0.75);
        for i in 0..4 {
            let a = i as f32 * std::f32::consts::FRAC_PI_2;
            let (sa, ca) = a.sin_cos();
            let mut tk = PathBuilder::new();
            tk.move_to(cx + ca * r * 0.68, cy + sa * r * 0.68);
            tk.line_to(cx + ca * r * 0.84, cy + sa * r * 0.84);
            if let Some(tp) = tk.finish() {
                paint.set_color_rgba8(120, 114, 102, (200. * alpha).round() as u8);
                self.image
                    .stroke_path(&tp, &paint, &stroke, Transform::identity(), None);
            }
        }
        // 分针指 12，时针指当前整点。
        let mut hands = PathBuilder::new();
        hands.move_to(cx, cy);
        hands.line_to(cx, cy - r * 0.60);
        let h_ang = (hour as f32 / 12.0) * TAU - std::f32::consts::FRAC_PI_2;
        hands.move_to(cx, cy);
        hands.line_to(cx + h_ang.cos() * r * 0.44, cy + h_ang.sin() * r * 0.44);
        if let Some(hp) = hands.finish() {
            stroke.width = (1.55 * dpr).max(1.05);
            paint.set_color_rgba8(48, 44, 40, (255. * alpha).round() as u8);
            self.image
                .stroke_path(&hp, &paint, &stroke, Transform::identity(), None);
        }
        if let Some(pin) = PathBuilder::from_circle(cx, cy, (1.25 * dpr).max(0.85)) {
            paint.set_color_rgba8(rim_rgb.0, rim_rgb.1, rim_rgb.2, (255. * alpha).round() as u8);
            self.image
                .fill_path(&pin, &paint, FillRule::Winding, Transform::identity(), None);
        }
        // 前半段在表盘左上/右上加两道轻震铃弧。
        if phase < 0.55 {
            let ring_a = alpha * (1. - phase / 0.55);
            let ring_r = r + 3.0 * dpr;
            stroke.width = (1.2 * dpr).max(0.85);
            for side in [-1.0_f32, 1.0_f32] {
                let bx = (cx + side * ring_r * 0.78).clamp(3. * dpr, (n - 3. * dpr).max(3. * dpr));
                let by = (cy - ring_r * 0.78).clamp(3. * dpr, (n - 3. * dpr).max(3. * dpr));
                let mut arc = PathBuilder::new();
                arc.move_to(bx - side * 1.4 * dpr, by + 2.0 * dpr);
                arc.quad_to(bx, by - 1.2 * dpr, bx + side * 2.0 * dpr, by + 0.8 * dpr);
                if let Some(ap) = arc.finish() {
                    paint.set_color_rgba8(rim_rgb.0, rim_rgb.1, rim_rgb.2, (215. * ring_a).round() as u8);
                    self.image
                        .stroke_path(&ap, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
    }

    /// 久坐温柔提醒时在猫头斜上方绘制一枚轻柔漂浮的迷你茶杯气泡与热气。
    /// @param j 画布上的 43 个关节
    /// @param alpha 整体透明度（0..=1）
    /// @param phase 热气飘升时钟（秒）
    /// @param side 水平偏移方向（-1 左，+1 右），用于避让 MEOW / 整点小圆钟
    /// @param dpr 设备像素比
    fn break_tea(&mut self, j: &[Point; 43], alpha: f32, phase: f32, side: f32, dpr: f32) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let head = j[4];
        let ear_top = j[5].1.min(j[6].1).min(head.1 - 24.0 * s);
        let r = (13.0 * s).max(8.5);
        let pad = r + 3.0 * dpr;
        let bob = (phase * 2.2).sin() * 2.2 * s;
        let cx = (head.0 + side * (22.0 * s + 6.0 * dpr)).clamp(pad, (n - pad).max(pad));
        let cy = (ear_top - r - 5.0 * dpr + bob).clamp(pad, (n - pad).max(pad));
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.4 * dpr).max(0.9),
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        if let Some(bubble) = PathBuilder::from_circle(cx, cy, r) {
            paint.set_color_rgba8(255, 253, 248, (238. * alpha).round() as u8);
            self.image
                .fill_path(&bubble, &paint, FillRule::Winding, Transform::identity(), None);
            paint.set_color_rgba8(190, 178, 160, (220. * alpha).round() as u8);
            self.image
                .stroke_path(&bubble, &paint, &stroke, Transform::identity(), None);
        }
        // 小茶杯主体、杯耳与暖色茶汤。
        let u = (1.0 * s).max(0.65);
        let mut cup = PathBuilder::new();
        cup.move_to(cx - 5.2 * u, cy - 0.5 * u);
        cup.line_to(cx + 4.4 * u, cy - 0.5 * u);
        cup.quad_to(cx + 4.0 * u, cy + 5.8 * u, cx - 0.4 * u, cy + 5.8 * u);
        cup.quad_to(cx - 4.8 * u, cy + 5.8 * u, cx - 5.2 * u, cy - 0.5 * u);
        cup.close();
        if let Some(cp) = cup.finish() {
            paint.set_color_rgba8(216, 152, 92, (240. * alpha).round() as u8);
            self.image
                .fill_path(&cp, &paint, FillRule::Winding, Transform::identity(), None);
            paint.set_color_rgba8(98, 66, 40, (230. * alpha).round() as u8);
            self.image
                .stroke_path(&cp, &paint, &stroke, Transform::identity(), None);
        }
        let mut handle = PathBuilder::new();
        handle.move_to(cx + 4.4 * u, cy + 0.6 * u);
        handle.quad_to(cx + 7.8 * u, cy + 2.2 * u, cx + 3.8 * u, cy + 4.4 * u);
        if let Some(hp) = handle.finish() {
            paint.set_color_rgba8(98, 66, 40, (225. * alpha).round() as u8);
            self.image
                .stroke_path(&hp, &paint, &stroke, Transform::identity(), None);
        }
        // 两条轻缓上升的热气弧线。
        let steam_stroke = Stroke {
            width: (1.0 * dpr).max(0.7),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        for i in 0..2 {
            let sx = cx + (i as f32 * 4.2 - 2.4) * u;
            let wave = (phase * 4.5 + i as f32 * 1.9).sin() * 1.5 * u;
            let mut st = PathBuilder::new();
            st.move_to(sx, cy - 2.4 * u);
            st.quad_to(sx + wave, cy - 5.0 * u, sx - wave * 0.6, cy - 7.8 * u);
            if let Some(sp) = st.finish() {
                paint.set_color_rgba8(186, 174, 156, (185. * alpha).round() as u8);
                self.image
                    .stroke_path(&sp, &paint, &steam_stroke, Transform::identity(), None);
            }
        }
    }

    /// 深睡鼻尖随呼吸鼓起的小鼻涕泡，或猛醒瞬间“啵”地破裂成飞散小水珠。
    /// @param j 画布像素空间下的 43 个关节
    /// @param size 鼻涕泡归一化大小（0..=1）
    /// @param pop 破裂进度（0=完整呼吸态，>0..=1=破裂飞散水珠）
    /// @param dpr 设备像素比
    fn sleep_bubble(&mut self, j: &[Point; 43], size: f32, pop: f32, dpr: f32) {
        let s = self.scale;
        if j[9].2 < -0.35 * s || size <= 0.04 {
            return;
        }
        let n = self.image.width() as f32;
        let pad = 10.0 * dpr;
        let nose = j[4].along(j[9], 18.0).along(j[8], -2.0);
        let cx = nose.0.clamp(pad, (n - pad).max(pad));
        let cy = nose.1.clamp(pad, (n - pad).max(pad));
        let r = ((2.2 + 5.8 * size) * s).max(2.2 * dpr);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.25 * dpr).max(0.8),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        if pop <= 0.001 {
            if let Some(b) = PathBuilder::from_circle(cx, cy, r) {
                paint.set_color_rgba8(190, 228, 255, 115);
                self.image
                    .fill_path(&b, &paint, FillRule::Winding, Transform::identity(), None);
                paint.set_color_rgba8(244, 250, 255, 225);
                self.image
                    .stroke_path(&b, &paint, &stroke, Transform::identity(), None);
            }
            if let Some(hl) = PathBuilder::from_circle(
                cx - r * 0.34,
                cy - r * 0.34,
                (r * 0.28).max(0.9),
            ) {
                paint.set_color_rgba8(255, 255, 255, 230);
                self.image
                    .fill_path(&hl, &paint, FillRule::Winding, Transform::identity(), None);
            }
            // 右下角柔和内反光弧，增强立体气泡通透感。
            let mut refl = PathBuilder::new();
            refl.move_to(cx + r * 0.10, cy + r * 0.62);
            refl.quad_to(cx + r * 0.55, cy + r * 0.55, cx + r * 0.62, cy + r * 0.12);
            if let Some(rp) = refl.finish() {
                let refl_stroke = Stroke {
                    width: (0.9 * dpr).max(0.65),
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                paint.set_color_rgba8(255, 255, 255, 145);
                self.image
                    .stroke_path(&rp, &paint, &refl_stroke, Transform::identity(), None);
            }
        } else {
            let fade = (1. - pop).clamp(0., 1.);
            let ring_r = r * (1.0 + 1.5 * pop);
            if let Some(ring) = PathBuilder::from_circle(cx, cy, ring_r) {
                paint.set_color_rgba8(232, 246, 255, (180. * fade).round() as u8);
                self.image
                    .stroke_path(&ring, &paint, &stroke, Transform::identity(), None);
            }
            for i in 0..5 {
                let ang = i as f32 * TAU / 5.0 + 0.3;
                let dist = r * (0.8 + 2.2 * pop);
                let dx = (cx + ang.cos() * dist).clamp(4. * dpr, (n - 4. * dpr).max(4. * dpr));
                let dy = (cy + ang.sin() * dist - 4. * pop * s)
                    .clamp(4. * dpr, (n - 4. * dpr).max(4. * dpr));
                if let Some(drop) = PathBuilder::from_circle(dx, dy, (1.7 * s * fade).max(1.0 * dpr)) {
                    paint.set_color_rgba8(180, 226, 255, (235. * fade).round() as u8);
                    self.image.fill_path(
                        &drop,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
    }

    /// 青耳小黑标志性柔嫩草绿内耳（圆润低位贴合耳根），随转头朝向淡隐。
    /// @param j 画布像素空间下的 43 个关节
    fn xiaohei_inner_ears(&mut self, j: &[Point; 43]) {
        let s = self.scale;
        let vis = smooth(j[9].2 / s.max(1e-4), -0.10, 0.22);
        if vis <= 0.02 {
            return;
        }
        let head = j[4];
        for (i, sign) in [(5, 1.0_f32), (6, -1.0_f32)] {
            let root = head
                .along(j[7], sign * 14.6)
                .along(j[8], 14.0)
                .along(j[9], 2.2);
            let tip = root.mix(j[i], 0.96);
            let base = root.mix(tip, 0.14);
            for (spread, apex_k, color, opacity) in [
                (4.6, 0.64, 0x8ed89a, vis),
                (2.8, 0.50, 0x6ec07d, vis * 0.9),
            ] {
                let b0 = base.along(j[7], -spread);
                let b1 = base.along(j[7], spread);
                let ap = root.mix(tip, apex_k).along(j[9], 0.8);
                let mid = b0.mix(b1, 0.5).along(j[8], -1.2);
                let c0 = b0.mix(ap, 0.55).along(j[7], -0.8);
                let c1 = b1.mix(ap, 0.55).along(j[7], 0.8);
                let mut tri = PathBuilder::new();
                tri.move_to(b0.0, b0.1);
                tri.quad_to(mid.0, mid.1, b1.0, b1.1);
                tri.quad_to(c1.0, c1.1, ap.0, ap.1);
                tri.quad_to(c0.0, c0.1, b0.0, b0.1);
                tri.close();
                self.fill(tri, color, opacity);
            }
        }
    }

    /// 青耳小黑腾空（弹吓、飞扑、捕猎）时在背侧展开的一对迷你黑小翅膀。
    /// @param j 画布像素空间下的 43 个关节
    /// @param flap 扑棱相位（弧度）
    /// @param alpha 显示透明度（0..=1）
    /// @param dpr 设备像素比
    fn xiaohei_wings(&mut self, j: &[Point; 43], flap: f32, alpha: f32, dpr: f32) {
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let anchor = j[1].mix(j[2], 0.55);
        let beat = flap.sin();
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (2.2 * dpr).max(1.2),
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        for side in [-1.0_f32, 1.0_f32] {
            let rx = anchor.0 + side * 6.0 * s;
            let ry = anchor.1 - 4.0 * s;
            let lift = (15.0 + 9.0 * beat) * s;
            let span = (24.0 + 5.0 * beat.cos()) * s;
            let mut wing = PathBuilder::new();
            wing.move_to(rx, ry);
            wing.quad_to(rx + side * span * 0.55, ry - lift, rx + side * span, ry - lift * 0.72);
            wing.quad_to(rx + side * span * 0.78, ry - 1.0 * s, rx + side * span * 0.56, ry - 2.0 * s);
            wing.quad_to(rx + side * span * 0.44, ry + 5.0 * s, rx + side * span * 0.24, ry + 2.0 * s);
            wing.quad_to(rx + side * span * 0.14, ry + 7.0 * s, rx, ry + 6.0 * s);
            wing.close();
            if let Some(wp) = wing.finish() {
                paint.set_color_rgba8(246, 246, 243, (240. * alpha).round() as u8);
                self.image
                    .stroke_path(&wp, &paint, &stroke, Transform::identity(), None);
                paint.set_color_rgba8(14, 16, 18, (250. * alpha).round() as u8);
                self.image
                    .fill_path(&wp, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    /// 绘制青耳小黑从尾巴尖分裂出的无五官小黑团“嘿咻”。
    /// @param blobs 最多两颗嘿咻：(dx, dy, squash, alpha, behind)
    /// @param behind_pass 为真时仅绘制绕到猫身后的后层嘿咻，为假时绘制前层
    /// @param blobs 两颗嘿咻状态：`(dx, dy, squash, progress, size, behind)`
    /// @param behind_pass 是否绘制位于猫身后的层级
    /// @param dpr 设备像素比
    fn heixiu(&mut self, blobs: &[Option<Heixiu>; 2], behind_pass: bool, dpr: f32) {
        let s = self.scale;
        let n = self.image.width() as f32;
        let pad = 12.0 * dpr;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (2.3 * dpr).max(1.3),
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        for &(dx, dy, squash, prog, size, behind) in blobs.iter().flatten() {
            let p = prog.clamp(0., 1.);
            if p <= 0.005 || behind != behind_pass {
                continue;
            }
            let alpha = (p / 0.12).clamp(0., 1.);
            let grow = if p >= 0.999 {
                1.0
            } else {
                let b = (p / 0.55).clamp(0., 1.);
                let e = b * b * (3. - 2. * b);
                let over = (std::f32::consts::PI * ((p - 0.42) / 0.36).clamp(0., 1.))
                    .sin()
                    .max(0.)
                    * 0.18;
                (0.22 + 0.78 * e + over).clamp(0.22, 1.20)
            };
            let cx = (ORIGIN.0 as f32 * dpr + dx * s).clamp(pad, (n - pad).max(pad));
            let cy = (ORIGIN.1 as f32 * dpr + dy * s).clamp(pad, (n - pad).max(pad));
            let sq = squash.clamp(0.75, 1.32);
            let sz = size.clamp(0.75, 1.35);
            let rx = (8.4 * s * sz / sq.sqrt()).max(4.4 * dpr) * grow;
            let ry = (6.6 * s * sz * sq.sqrt()).max(3.5 * dpr) * grow;

            // 1. 软投影圆盘随起跳高度自然缩放。
            let sh_scale = 0.40 + 0.60 * p;
            let sh_rx = rx * 0.85 * sh_scale;
            let sh_ry = ry * 0.55 * sh_scale;
            if let Some(sh_rect) =
                Rect::from_xywh(cx - sh_rx, cy + ry * 0.65, sh_rx * 2.0, sh_ry)
                && let Some(sh) = PathBuilder::from_oval(sh_rect)
            {
                paint.set_color_rgba8(0, 0, 0, (42. * alpha * sh_scale).round() as u8);
                self.image
                    .fill_path(&sh, &paint, FillRule::Winding, Transform::identity(), None);
            }

            // 2. MTJJ 极简纯黑软糯圆团 + 干净白边。
            if let Some(rect) = Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0)
                && let Some(body) = PathBuilder::from_oval(rect)
            {
                paint.set_color_rgba8(246, 246, 243, (245. * alpha).round() as u8);
                self.image
                    .stroke_path(&body, &paint, &stroke, Transform::identity(), None);
                paint.set_color_rgba8(8, 10, 10, (255. * alpha).round() as u8);
                self.image
                    .fill_path(&body, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    /// 绘制青耳小黑起跳瞬间从脚边散开的青白“灵质微尘”（无死板几何圆环）。
    /// @param progress 扩散进度 0..=1
    /// @param intensity 峰值强度
    /// @param dpr 设备像素比
    fn space_ring(&mut self, progress: f32, intensity: f32, dpr: f32) {
        let p = progress.clamp(0., 1.);
        let e = 1. - (1. - p).powi(3);
        let alpha = (1. - p).powf(1.35) * intensity.clamp(0., 1.);
        if alpha <= 0.02 {
            return;
        }
        let s = self.scale;
        let n = self.image.width() as f32;
        let pad = 6.0 * dpr;
        let cx = ORIGIN.0 as f32 * dpr;
        let cy = ORIGIN.1 as f32 * dpr;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        // 5 粒错落飘散的青白灵质微尘：(初始横向偏移, 初始纵向偏移, 扩散横向距离, 上浮高度, 半径比例, 相位)
        const MOTES: [(f32, f32, f32, f32, f32, f32); 5] = [
            (-18., 2., -16., 18., 1.00, 0.0),
            (19., -1., 18., 22., 0.92, 1.3),
            (-8., 5., -9., 26., 0.78, 2.5),
            (9., 4., 11., 15., 0.85, 3.7),
            (0., -3., 3., 30., 0.70, 4.9),
        ];
        for &(ox, oy, dx, lift, rk, ph) in &MOTES {
            let sway = (p * TAU * 1.4 + ph).sin() * 2.5 * s * p;
            let mx = (cx + (ox + dx * e) * s + sway).clamp(pad, (n - pad).max(pad));
            let my = (cy + (oy - lift * e) * s).clamp(pad, (n - pad).max(pad));
            let m_alpha = alpha
                * (0.72 + 0.28 * (p * TAU * 2.0 + ph).sin().abs())
                * (1. - 0.15 * (1. - rk));
            let r = (2.35 * s * rk * (1. - 0.25 * p)).max(1.25 * dpr);
            if let Some(halo) = PathBuilder::from_circle(mx, my, r * 2.15) {
                paint.set_color_rgba8(136, 240, 184, (m_alpha * 68.).round() as u8);
                self.image
                    .fill_path(&halo, &paint, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(body) = PathBuilder::from_circle(mx, my, r * 1.15) {
                paint.set_color_rgba8(164, 248, 202, (m_alpha * 180.).round() as u8);
                self.image
                    .fill_path(&body, &paint, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(core) = PathBuilder::from_circle(mx, my, (r * 0.58).max(0.75 * dpr)) {
                paint.set_color_rgba8(240, 255, 246, (m_alpha * 235.).round() as u8);
                self.image
                    .fill_path(&core, &paint, FillRule::Winding, Transform::identity(), None);
            }
            if rk >= 0.90 {
                let gl = r * 2.2;
                let mut star = PathBuilder::new();
                star.move_to(mx, (my - gl).clamp(pad, (n - pad).max(pad)));
                star.line_to(mx, (my + gl).clamp(pad, (n - pad).max(pad)));
                star.move_to((mx - gl).clamp(pad, (n - pad).max(pad)), my);
                star.line_to((mx + gl).clamp(pad, (n - pad).max(pad)), my);
                if let Some(sp) = star.finish() {
                    let st = Stroke {
                        width: (0.9 * dpr).max(0.7),
                        line_cap: LineCap::Round,
                        ..Stroke::default()
                    };
                    paint.set_color_rgba8(232, 255, 242, (m_alpha * 130.).round() as u8);
                    self.image
                        .stroke_path(&sp, &paint, &st, Transform::identity(), None);
                }
            }
        }
    }

    /// 绘制青耳小黑空间传送门；追球换位时同步渲染成对副门。
    /// @param portal 传送门参数
    /// @param dpr 设备像素比
    fn portal(&mut self, portal: Portal, dpr: f32) {
        let cx = ORIGIN.0 as f32 * dpr;
        let cy = ORIGIN.1 as f32 * dpr;
        self.draw_portal_at(
            cx,
            cy,
            portal.open,
            portal.phase,
            portal.entering,
            1.0,
            dpr,
        );
        if let Some((tx, ty)) = portal.twin {
            let n = self.image.width() as f32;
            let tcx = cx + tx * self.scale;
            let tcy = cy + ty * self.scale;
            let margin = 16.0 * dpr;
            if tcx >= margin && tcx <= n - margin && tcy >= margin && tcy <= n - margin {
                self.draw_portal_at(
                    tcx,
                    tcy,
                    portal.open,
                    portal.phase + 1.1,
                    !portal.entering,
                    0.72,
                    dpr,
                );
            }
        }
    }

    /// 在指定画布坐标处绘制前后双层立体空间传送门。
    /// @param cx 门心 X 坐标（像素）
    /// @param cy 门心 Y 坐标（像素）
    /// @param open 张开比例
    /// @param phase 涡旋相位（弧度）
    /// @param entering true 为吸入旋转，false 为涌出旋转
    /// @param size_mul 尺寸倍率（主门 1.0，副门 0.72）
    /// @param dpr 设备像素比
    #[allow(clippy::too_many_arguments)]
    fn draw_portal_at(
        &mut self,
        cx: f32,
        cy: f32,
        open: f32,
        phase: f32,
        entering: bool,
        size_mul: f32,
        dpr: f32,
    ) {
        let s = self.scale;
        let n = self.image.width() as f32;
        let pad = 2.0 * dpr;
        let rx = ((27.0 * s).max(16.0 * dpr)) * open * size_mul;
        let ry = (rx * 0.44).max(4.0 * dpr * open);
        if open <= 0.02 || rx < 1.5 * dpr {
            return;
        }
        let alpha = (open * 1.45).clamp(0., 1.);
        let arc_path = |arx: f32, ary: f32, a0: f32, a1: f32| {
            let mut pb = PathBuilder::new();
            const SEG: usize = 16;
            for k in 0..=SEG {
                let t = k as f32 / SEG as f32;
                let a = a0 + (a1 - a0) * t;
                let px = (cx + arx * a.cos()).clamp(pad, (n - pad).max(pad));
                let py = (cy + ary * a.sin()).clamp(pad, (n - pad).max(pad));
                if k == 0 {
                    pb.move_to(px, py);
                } else {
                    pb.line_to(px, py);
                }
            }
            pb.finish()
        };
        let oval_path = |orx: f32, ory: f32| {
            let x0 = (cx - orx).clamp(pad, (n - pad).max(pad));
            let y0 = (cy - ory).clamp(pad, (n - pad).max(pad));
            let w = (orx * 2.0).min((n - pad - x0).max(0.));
            let h = (ory * 2.0).min((n - pad - y0).max(0.));
            Rect::from_xywh(x0, y0, w.max(0.5), h.max(0.5)).and_then(PathBuilder::from_oval)
        };

        // Pass 1：DestinationOver 画在猫身后面，需按「由前到后」逆序叠放。
        let mut back = Paint {
            anti_alias: true,
            blend_mode: BlendMode::DestinationOver,
            ..Paint::default()
        };
        let veil_h = (20.0 * s).max(12.0 * dpr) * open * size_mul;
        let mut veil = PathBuilder::new();
        veil.move_to(
            (cx - rx * 0.86).clamp(pad, (n - pad).max(pad)),
            cy.clamp(pad, (n - pad).max(pad)),
        );
        veil.line_to(
            (cx - rx * 0.58).clamp(pad, (n - pad).max(pad)),
            (cy - veil_h).clamp(pad, (n - pad).max(pad)),
        );
        veil.line_to(
            (cx + rx * 0.58).clamp(pad, (n - pad).max(pad)),
            (cy - veil_h).clamp(pad, (n - pad).max(pad)),
        );
        veil.line_to(
            (cx + rx * 0.86).clamp(pad, (n - pad).max(pad)),
            cy.clamp(pad, (n - pad).max(pad)),
        );
        veil.close();
        if let Some(vp) = veil.finish() {
            back.set_color_rgba8(116, 246, 178, (56. * alpha).round() as u8);
            self.image
                .fill_path(&vp, &back, FillRule::Winding, Transform::identity(), None);
        }
        let dir = if entering { 1.3 } else { -1.3 };
        let vortex_st = Stroke {
            width: (1.7 * s).max(1.1 * dpr),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        for i in 0..2 {
            let base = phase * dir + i as f32 * PI;
            if let Some(p1) = arc_path(rx * 0.62, ry * 0.62, base, base + 1.65) {
                back.set_color_rgba8(98, 244, 168, (210. * alpha).round() as u8);
                self.image
                    .stroke_path(&p1, &back, &vortex_st, Transform::identity(), None);
            }
            let base_in = -phase * dir * 1.35 + i as f32 * PI + 0.7;
            if let Some(p2) = arc_path(rx * 0.34, ry * 0.34, base_in, base_in + 1.45) {
                let inner_st = Stroke {
                    width: (1.25 * s).max(0.85 * dpr),
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                back.set_color_rgba8(220, 255, 236, (185. * alpha).round() as u8);
                self.image
                    .stroke_path(&p2, &back, &inner_st, Transform::identity(), None);
            }
        }
        if let Some(back_arc) = arc_path(rx, ry, PI, TAU) {
            let core_st = Stroke {
                width: (1.6 * s).max(1.1 * dpr),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            back.set_color_rgba8(236, 255, 245, (245. * alpha).round() as u8);
            self.image
                .stroke_path(&back_arc, &back, &core_st, Transform::identity(), None);
            let rim_st = Stroke {
                width: (3.3 * s).max(2.2 * dpr),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            back.set_color_rgba8(64, 236, 148, (235. * alpha).round() as u8);
            self.image
                .stroke_path(&back_arc, &back, &rim_st, Transform::identity(), None);
        }
        if let Some(void_in) = oval_path(rx * 0.64, ry * 0.64) {
            back.set_color_rgba8(5, 16, 13, (242. * alpha).round() as u8);
            self.image
                .fill_path(&void_in, &back, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(void_out) = oval_path(rx * 0.94, ry * 0.94) {
            back.set_color_rgba8(14, 58, 42, (232. * alpha).round() as u8);
            self.image
                .fill_path(&void_out, &back, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(halo) = oval_path(rx * 1.24, ry * 1.30) {
            back.set_color_rgba8(68, 238, 152, (72. * alpha).round() as u8);
            self.image
                .fill_path(&halo, &back, FillRule::Winding, Transform::identity(), None);
        }

        // Pass 2：SourceOver 叠加在猫身下沿之前，形成前后包裹的立体门沿。
        let mut front = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        if let Some(front_arc) = arc_path(rx, ry, 0.0, PI) {
            let glow_st = Stroke {
                width: (5.2 * s).max(3.4 * dpr),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            front.set_color_rgba8(68, 238, 152, (115. * alpha).round() as u8);
            self.image
                .stroke_path(&front_arc, &front, &glow_st, Transform::identity(), None);
            let rim_st = Stroke {
                width: (2.9 * s).max(2.0 * dpr),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            front.set_color_rgba8(74, 242, 156, (240. * alpha).round() as u8);
            self.image
                .stroke_path(&front_arc, &front, &rim_st, Transform::identity(), None);
            let core_st = Stroke {
                width: (1.4 * s).max(1.0 * dpr),
                line_cap: LineCap::Round,
                ..Stroke::default()
            };
            front.set_color_rgba8(240, 255, 248, (250. * alpha).round() as u8);
            self.image
                .stroke_path(&front_arc, &front, &core_st, Transform::identity(), None);
        }
        let streak_st = Stroke {
            width: (1.25 * s).max(0.85 * dpr),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        for &t in &[-0.55_f32, 0.0, 0.55] {
            let sx = (cx + rx * t).clamp(pad, (n - pad).max(pad));
            let lip_y = cy + ry * (1.0 - t * t).max(0.).sqrt();
            let sh = ((7.5 + 3.0 * (phase * 2.1 + t * 4.0).sin().abs()) * s).max(4.5 * dpr)
                * open
                * size_mul;
            let mut pb = PathBuilder::new();
            pb.move_to(sx, lip_y.clamp(pad, (n - pad).max(pad)));
            pb.line_to(sx, (lip_y - sh).clamp(pad, (n - pad).max(pad)));
            if let Some(sp) = pb.finish() {
                front.set_color_rgba8(220, 255, 238, (175. * alpha).round() as u8);
                self.image
                    .stroke_path(&sp, &front, &streak_st, Transform::identity(), None);
            }
        }
        for i in 0..2 {
            let ang = phase * 1.6 + i as f32 * PI;
            let sx = (cx + rx * 1.02 * ang.cos()).clamp(pad, (n - pad).max(pad));
            let sy = (cy + ry * 1.02 * ang.sin()).clamp(pad, (n - pad).max(pad));
            let sr = (2.1 * s).max(1.3 * dpr) * size_mul;
            if let Some(sg) = PathBuilder::from_circle(sx, sy, sr * 2.1) {
                front.set_color_rgba8(116, 248, 178, (110. * alpha).round() as u8);
                self.image
                    .fill_path(&sg, &front, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(sc) = PathBuilder::from_circle(sx, sy, sr) {
                front.set_color_rgba8(242, 255, 248, (245. * alpha).round() as u8);
                self.image
                    .fill_path(&sc, &front, FillRule::Winding, Transform::identity(), None);
            }
        }
    }

    /// 星星和爱心共用固定宽度抗锯齿白边，按传入色值填充并同步淡出。
    fn sticker(
        &mut self,
        path: &Path,
        transform: Transform,
        size: f32,
        opacity: f32,
        fill_color: u32,
    ) {
        let alpha = (opacity * 255.).round() as u8;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color_rgba8(246, 246, 243, alpha);
        let stroke = Stroke {
            width: 2.6 / size,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.image
            .stroke_path(path, &paint, &stroke, transform, None);
        paint.set_color_rgba8(
            (fill_color >> 16) as u8,
            (fill_color >> 8) as u8,
            fill_color as u8,
            alpha,
        );
        self.image
            .fill_path(path, &paint, FillRule::Winding, transform, None);
    }

    /// 五颗星绕头顶的水平圆周旋转，按相机俯角投影，近侧稍大。
    fn stars(&mut self, head: Point, amount: f32, phase: f32, behind: bool) {
        let radius = 24. * (0.7 + 0.3 * amount);
        let mut orbit: [(f32, f32); 5] =
            std::array::from_fn(|i| (TAU * (phase + i as f32 / 5.)).sin_cos());
        orbit.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for (idx, (sin, cos)) in orbit.into_iter().enumerate() {
            if (sin < 0.) != behind {
                continue;
            }
            let x = head.0 + self.scale * radius * cos;
            let y = head.1 + self.scale * (radius * sin * SIN - (40. + 3. * sin * cos) * COS);
            let size = 4.1 * (0.85 + 0.15 * sin) * (0.4 + 0.6 * amount);
            let r = size * self.scale;
            let fill_color = if self.xiaohei && idx % 2 == 1 {
                0x7ef0b0
            } else {
                0xffcf40
            };
            self.sticker(
                &STAR_PATH,
                Transform::from_row(r, 0., 0., r, x, y),
                size,
                (amount * 1.5).min(1.),
                fill_color,
            );
        }
    }

    /// 三颗珊瑚粉爱心交替从头部两侧上浮，沿弧线轻摇并渐隐。
    fn hearts(&mut self, head: Point, amount: f32, phase: f32) {
        let fill_color = if self.xiaohei { 0xff7fa8 } else { 0xff6e8e };
        for (i, side) in [(0., 1.), (1., -1.), (2., 1.)] {
            let t = (phase + i / 3.).rem_euclid(1.);
            let alpha = smooth(t, 0., 0.15) * (1. - smooth(t, 0.7, 1.)) * amount;
            if alpha < 0.02 {
                continue;
            }
            let x = head.0 + side * self.scale * (22. + 9. * t + 2.5 * (9. * t + i).sin());
            let y = head.1 - self.scale * (14. + 32. * t);
            let size = 2.6 + 2.2 * smooth(t, 0., 0.5);
            let (sin, cos) = (0.16 * (8. * t + i).sin()).sin_cos();
            let r = size * self.scale;
            self.sticker(
                &HEART_PATH,
                Transform::from_row(r * cos, r * sin, -r * sin, r * cos, x, y),
                size,
                alpha,
                fill_color,
            );
        }
    }

    /// 以头、胸、骨盆的横向外缘为起点，向两侧传出三道抗锯齿呼噜声波。
    fn purr(&mut self, j: &[Point; 43], amount: f32, phase: f32) {
        let s = self.scale;
        let dpr = self.image.width() as f32 / SIDE as f32;
        let y = j[2].mix(j[4], 0.15).1;
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: (1.5 * s).max(1.1 * dpr),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        for i in 0..3 {
            let t = (phase * 2. + i as f32 / 3.).rem_euclid(1.);
            let alpha = smooth(t, 0., 0.25) * (1. - smooth(t, 0.55, 1.)) * amount;
            if alpha < 0.02 {
                continue;
            }
            let r = (29. + 11. * t) * s;
            let mut wave = PathBuilder::new();
            for side in [-1., 1.] {
                let x = (side * j[0].0 - 7. * s)
                    .max(side * j[2].0 - 6. * s)
                    .max(side * j[4].0)
                    * side;
                // 以正负 0.3 弧度为端点，中点通过圆周最外侧。
                let dx = side * r * 0.3_f32.cos();
                let dy = r * 0.3_f32.sin();
                wave.move_to(x + dx, y - dy);
                wave.quad_to(x + 2. * side * r - dx, y, x + dx, y + dy);
            }
            if self.xiaohei {
                paint.set_color_rgba8(126, 232, 174, (alpha * 235.).round() as u8);
            } else {
                paint.set_color_rgba8(148, 148, 148, (alpha * 245.).round() as u8);
            }
            self.image.stroke_path(
                &wave.finish().unwrap(),
                &paint,
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Clip;

    #[test]
    fn shake_effects_follow_rig_channels() {
        let mut renderer = Renderer::new(1);
        // 固定骨架，逐项改变眼睛相位、特效相位和呼噜强度，避免用动作进度替代。
        for (clip, time, channel) in [
            (Clip::Spin, 0.74, 13),
            (Clip::Spin, 0.74, 14),
            (Clip::Purr, 0.38, 14),
            (Clip::Purr, 0.38, 15),
        ] {
            let mut pose = clip.sample(time).project(-0.32);
            let before = renderer
                .draw(&pose, 1.16, false, time, (400., 400., 800.))
                .clone();
            pose.face[channel] = if channel == 15 {
                0.
            } else {
                pose.face[channel] + 0.09
            };
            let after = renderer.draw(&pose, 1.16, false, time, (400., 400., 800.));
            assert!(before.data() != after.data(), "{clip:?} channel {channel}");
        }
    }

    #[test]
    fn both_coats_render_inside_click_through_layer() {
        let mut renderer = Renderer::new(1);
        for clip in [
            Clip::Walk,
            Clip::Run,
            Clip::Left,
            Clip::Stretch,
            Clip::Roll,
            Clip::Purr,
            Clip::Spin,
            Clip::Sleep,
            Clip::Loading,
            Clip::Meow,
        ] {
            for orange in [true, false] {
                let pose = clip.sample(0.4).project(-0.78);
                let image = renderer.draw(&pose, 1.16, orange, 0.4, (400., 400., 800.));
                let mut count = 0;
                for (i, p) in image.pixels().iter().enumerate() {
                    if p.alpha() == 0 {
                        continue;
                    }
                    let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                    assert!((1..255).contains(&x) && (1..255).contains(&y), "{clip:?}");
                    if p.alpha() == 255 && p.red() == if orange { 238 } else { 5 } {
                        count += 1
                    }
                }
                assert!(count > 500, "{clip:?} {orange}");
            }
        }
    }

    #[test]
    fn opacity_scales_premultiplied_pixels_and_pupil_adds_highlight() {
        let mut renderer = Renderer::new(1);
        let mut pose = Clip::Idle.sample(0.2).project(0.);
        renderer.opacity = 1.;
        let opaque = renderer
            .draw(&pose, 1.16, false, 0., (400., 400., 800.))
            .clone();
        renderer.opacity = 0.5;
        let dimmed = renderer.draw(&pose, 1.16, false, 0., (400., 400., 800.));
        let max_alpha = dimmed.pixels().iter().map(|p| p.alpha()).max().unwrap();
        assert!(max_alpha > 0 && max_alpha <= 128, "max_alpha={max_alpha}");
        for (a, b) in opaque.pixels().iter().zip(dimmed.pixels()) {
            assert!(b.red() <= b.alpha() && b.green() <= b.alpha() && b.blue() <= b.alpha());
            if a.alpha() == 255 {
                assert!((b.alpha() as i32 - 128).abs() <= 1);
            }
        }

        renderer.opacity = 1.;
        pose.pupil = 1.;
        let highlighted = renderer.draw(&pose, 1.16, false, 0., (400., 400., 800.));
        assert_ne!(opaque.data(), highlighted.data());
    }

    #[test]
    fn paw_pads_and_props_render_inside_canvas() {
        let mut renderer = Renderer::new(1);
        for (clip, phase, yaw) in [(Clip::Left, 0.18, -0.6), (Clip::Stretch, 0.35, -0.6)] {
            let mut pose = clip.sample(phase).project(yaw);
            let without = renderer
                .draw(&pose, 1.16, false, 0., (400., 400., 800.))
                .clone();
            pose.pads = true;
            let with = renderer.draw(&pose, 1.16, false, 0., (400., 400., 800.));
            assert!(without.data() != with.data(), "{clip:?}");
            let pink = with
                .pixels()
                .iter()
                .filter(|p| {
                    p.alpha() > 180
                        && p.red() > 200
                        && p.blue() > 140
                        && p.red() > p.green().saturating_add(30)
                })
                .count();
            assert!(pink > 0, "expected visible pink paw pad pixels on {clip:?}");
        }

        for prop in [
            Prop::Butterfly {
                x: 20.,
                y: -60.,
                wing: 1.2,
                alpha: 1.,
            },
            Prop::Sneeze { progress: 0.4 },
            Prop::Anger { progress: 0.3 },
            Prop::Drool {
                phase: 0.45,
                alpha: 1.,
                puddle: 0.5,
            },
            Prop::Spook {
                phase: 0.3,
                alpha: 1.,
            },
        ] {
            let mut p = Clip::Idle.sample(0.1).project(0.);
            p.prop = Some(prop);
            let before = renderer
                .draw(
                    &Clip::Idle.sample(0.1).project(0.),
                    1.16,
                    false,
                    0.,
                    (400., 400., 800.),
                )
                .clone();
            let after = renderer.draw(&p, 1.16, false, 0., (400., 400., 800.));
            assert_ne!(before.data(), after.data(), "{prop:?}");
        }

        // 口水潭应随 puddle 增大明显覆盖更多浅蓝像素，且始终在 256×256 画布内。
        let blue_count = |r: &mut Renderer, puddle: f32| {
            let mut p = Clip::Idle.sample(0.1).project(0.);
            p.prop = Some(Prop::Drool {
                phase: 0.9,
                alpha: 1.,
                puddle,
            });
            let img = r.draw(&p, 1.16, false, 0., (400., 400., 800.));
            let mut count = 0usize;
            for (i, px) in img.pixels().iter().enumerate() {
                if px.alpha() == 0 {
                    continue;
                }
                let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                assert!((1..255).contains(&x) && (1..255).contains(&y));
                if px.blue() > px.red().saturating_add(40) && px.alpha() > 80 {
                    count += 1;
                }
            }
            count
        };
        let small = blue_count(&mut renderer, 0.15);
        let large = blue_count(&mut renderer, 0.9);
        assert!(
            large > small * 2,
            "larger puddle should render more water pixels: small={small} large={large}"
        );

        // 校验白边叠加在口水潭上方时保持合法预乘像素，避免暗边伪影。
        let mut p = Clip::Idle.sample(0.1).project(0.);
        p.prop = Some(Prop::Drool {
            phase: 0.9,
            alpha: 1.,
            puddle: 1.5,
        });
        let img = renderer.draw(&p, 1.16, false, 0., (400., 400., 800.));
        for px in img.pixels() {
            assert!(px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha());
        }
    }

    #[test]
    fn dig_mound_and_coat_render_valid_pixels_inside_canvas() {
        let mut renderer = Renderer::new(1);
        let base = renderer
            .draw(
                &Clip::Idle.sample(0.1).project(0.),
                1.16,
                false,
                0.,
                (400., 400., 800.),
            )
            .clone();
        let mut p = Clip::Idle.sample(0.1).project(0.);
        p.scroll_dig = Some((1.4, 1.0, 0.85));
        p.dig_mound = Some((1.2, 1.0));
        p.dig_coat = Some((0.85, 0.7));
        let img = renderer.draw(&p, 1.16, false, 0., (400., 400., 800.));
        assert_ne!(base.data(), img.data());
        for (i, px) in img.pixels().iter().enumerate() {
            assert!(px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha());
            if px.alpha() > 0 {
                let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                assert!((1..255).contains(&x) && (1..255).contains(&y));
            }
        }
        let count_mound = |r: &mut Renderer, mound: f32| {
            let mut pm = Clip::Idle.sample(0.1).project(0.);
            pm.dig_mound = Some((mound, 1.0));
            let rendered = r.draw(&pm, 1.16, false, 0., (400., 400., 800.));
            let mut filled = 0usize;
            for (i, px) in rendered.pixels().iter().enumerate() {
                assert!(
                    px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha()
                );
                if px.alpha() > 0 {
                    let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                    assert!((1..255).contains(&x) && (1..255).contains(&y));
                    filled += 1;
                }
            }
            filled
        };
        let small = count_mound(&mut renderer, 0.4);
        let huge = count_mound(&mut renderer, 20.0);
        assert!(
            huge > small,
            "unbounded dirt mound should grow larger inside canvas bounds: small={small} huge={huge}"
        );
    }

    #[test]
    fn companion_props_render_valid_pixels_inside_canvas() {
        let mut renderer = Renderer::new(1);
        let base_pose = Clip::Idle.sample(0.1).project(0.);
        let base = renderer
            .draw(&base_pose, 1.16, false, 0., (400., 400., 800.))
            .clone();
        let mut p = base_pose;
        p.paw_prints[0] = Some(PawPrint {
            dx: -24.,
            dy: 10.,
            yaw: 0.4,
            alpha: 0.8,
            strength: 1.0,
            kind: PawPrintKind::Wet,
        });
        p.paw_prints[1] = Some(PawPrint {
            dx: -42.,
            dy: 14.,
            yaw: 0.4,
            alpha: 0.65,
            strength: 0.65,
            kind: PawPrintKind::Dirt,
        });
        p.carry_note = Some((0.8, 0.4, true));
        p.break_tea = Some((0.95, 1.2));
        let img = renderer.draw(&p, 1.16, false, 0., (400., 400., 800.));
        assert_ne!(base.data(), img.data());
        for (i, px) in img.pixels().iter().enumerate() {
            assert!(px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha());
            if px.alpha() > 0 {
                let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                assert!((1..255).contains(&x) && (1..255).contains(&y));
            }
        }
        // 深夜微光萤火虫在 0.55 与 0.78 缩放下均产出合法画布内像素。
        for sc in [0.55, 0.78] {
            let mut fp = base_pose;
            fp.prop = Some(Prop::Firefly {
                x: 24.,
                y: -58.,
                glow: 1.2,
                alpha: 0.95,
            });
            let fi = renderer.draw(&fp, sc, false, 0., (400., 400., 800.));
            for (i, px) in fi.pixels().iter().enumerate() {
                assert!(
                    px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha()
                );
                if px.alpha() > 0 {
                    let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                    assert!((1..255).contains(&x) && (1..255).contains(&y));
                }
            }
        }
        // 腾空高度升高时地面阴影应明显收缩变淡。
        let mut air_pose = base_pose;
        air_pose.shape[2] = 24.0;
        let air_img = renderer.draw(&air_pose, 1.16, false, 0., (400., 400., 800.));
        assert_ne!(base.data(), air_img.data());
        // 桌面通知感叹号与整点小圆钟在 0.55 / 0.78 / 1.16 缩放下均产出合法画布内像素，
        // 且小尺寸下感叹号位于猫耳尖上方不重合。
        for sc in [0.55, 0.78, 1.16] {
            let base_sc = renderer
                .draw(&base_pose, sc, false, 0., (400., 400., 800.))
                .data()
                .to_vec();
            let ear_top_y = (ORIGIN.1 as f32
                + base_pose.joints[5]
                    .1
                    .min(base_pose.joints[6].1)
                    .min(base_pose.joints[4].1 - 24.0)
                    * sc as f32) as usize;
            for (alert, chime) in [
                (Some((0.95, 0.2)), None),
                (None, Some((0.95, 0.25, 3))),
            ] {
                let mut ep = base_pose;
                ep.notify_alert = alert;
                ep.hour_chime = chime;
                let ei = renderer.draw(&ep, sc, false, 0., (400., 400., 800.));
                let mut max_diff_y = 0usize;
                let mut diff_count = 0usize;
                for (i, px) in ei.pixels().iter().enumerate() {
                    assert!(
                        px.red() <= px.alpha()
                            && px.green() <= px.alpha()
                            && px.blue() <= px.alpha()
                    );
                    if px.alpha() > 0 {
                        let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                        assert!((1..255).contains(&x) && (1..255).contains(&y));
                    }
                    let base_off = i * 4;
                    if ei.data()[base_off..base_off + 4] != base_sc[base_off..base_off + 4] {
                        diff_count += 1;
                        max_diff_y = max_diff_y.max(i / SIDE as usize);
                    }
                }
                assert!(diff_count > 0, "effect should render visible pixels at scale={sc}");
                if alert.is_some() {
                    assert!(
                        max_diff_y < ear_top_y,
                        "notify_alert must stay above ear tips at scale={sc}: max_diff_y={max_diff_y} ear_top_y={ear_top_y}"
                    );
                }
            }
        }
        // 深睡小鼻涕泡与猛醒破裂水珠均在画布内产出合法预乘像素。
        for bubble in [(0.8, 0.0), (0.8, 0.45)] {
            let mut bp = Clip::Sleep.sample(0.2).project(0.);
            bp.sleep_bubble = Some(bubble);
            let bi = renderer.draw(&bp, 1.16, false, 0., (400., 400., 800.));
            for (i, px) in bi.pixels().iter().enumerate() {
                assert!(
                    px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha()
                );
                if px.alpha() > 0 {
                    let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                    assert!((1..255).contains(&x) && (1..255).contains(&y));
                }
            }
        }
    }

    #[test]
    fn xiaohei_coat_eyes_ears_tongue_heixiu_and_wings_render_valid_pixels() {
        let mut r_plain = Renderer::new(1);
        let mut r_xh = Renderer::new(1);
        r_xh.set_xiaohei(true);
        let mut frame = Clip::Idle.frame(0.1);
        frame.face[0] = 1.0;
        frame.face[10] = 0.85;
        let base_pose = frame.solve().project(0.);
        let plain = r_plain.draw(&base_pose, 0.78, false, 0., (400., 400., 800.));

        let mut xh_frame = frame;
        xh_frame.tail_scale = 1.38;
        let mut xh_pose = xh_frame.solve().project(0.);
        xh_pose.heixiu[0] = Some((-36., 2., 1.05, 1.0, 0.92, false));
        xh_pose.heixiu[1] = Some((38., -4., 0.92, 0.9, 0.92, true));
        xh_pose.xiaohei_wings = Some((0.8, 1.0));
        let xh_img = r_xh.draw(&xh_pose, 0.78, false, 0., (400., 400., 800.));
        let xh_base = xh_img.data().to_vec();
        assert_ne!(plain.data(), xh_base.as_slice(), "xiaohei must visually differ from black coat");
        for (i, px) in xh_img.pixels().iter().enumerate() {
            assert!(px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha());
            if px.alpha() > 0 {
                let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                assert!((1..255).contains(&x) && (1..255).contains(&y));
            }
        }

        // 验证薄荷青空间环与三种 MTJJ 简笔表情像素合法且可见差异明显。
        for (label, mood, space_ring) in [
            ("deadpan", XiaoheiMood::Deadpan, None),
            ("dot_eyes", XiaoheiMood::DotEyes, None),
            ("blush", XiaoheiMood::Blush, None),
            ("space_ring", XiaoheiMood::Normal, Some((0.35, 1.0))),
        ] {
            let mut p = xh_pose;
            p.xiaohei_mood = mood;
            p.space_ring = space_ring;
            let img = r_xh.draw(&p, 0.78, false, 0., (400., 400., 800.));
            assert_ne!(
                img.data(),
                xh_base.as_slice(),
                "xiaohei variant {label} should visually differ from normal"
            );
            for (i, px) in img.pixels().iter().enumerate() {
                assert!(
                    px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha(),
                    "{label}: invalid premultiplied pixel at {i}"
                );
                if px.alpha() > 0 {
                    let (x, y) = (i % SIDE as usize, i / SIDE as usize);
                    assert!(
                        (1..255).contains(&x) && (1..255).contains(&y),
                        "{label}: pixel out of safe bounds at ({x}, {y})"
                    );
                }
            }
        }

        // 验证体积守恒渲染：单只偏大嘿咻（size=1.20）像素面积大于双分身单只（size=0.92）。
        let mut p_solo = base_pose;
        p_solo.heixiu[0] = Some((-48., 4., 1.0, 1.0, 1.20, false));
        let solo_opaque = r_xh
            .draw(&p_solo, 0.78, false, 0., (400., 400., 800.))
            .pixels()
            .iter()
            .filter(|px| px.alpha() > 200)
            .count();
        let mut p_small = base_pose;
        p_small.heixiu[0] = Some((-48., 4., 1.0, 1.0, 0.92, false));
        let small_img = r_xh.draw(&p_small, 0.78, false, 0., (400., 400., 800.));
        let small_opaque = small_img
            .pixels()
            .iter()
            .filter(|px| px.alpha() > 200)
            .count();
        assert!(
            solo_opaque > small_opaque,
            "volume-conserving solo heixiu should render larger: solo={solo_opaque} small={small_opaque}"
        );
        for px in small_img.pixels() {
            assert!(px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha());
        }
    }

    #[test]
    fn treasure_prop_renders_bone_and_orb_inside_canvas() {
        let base_pose = Clip::Sit.frame(0.2).solve().project(0.);
        for sc in [0.55_f64, 0.78_f64] {
            let mut r = Renderer::new(2);
            let base = r.draw(&base_pose, sc, false, 0., (400., 400., 800.)).data().to_vec();
            let mut bone_pose = base_pose;
            bone_pose.prop = Some(Prop::Treasure {
                progress: 0.45,
                yaw: 0.5,
                orb: false,
            });
            let bone = r.draw(&bone_pose, sc, false, 0., (400., 400., 800.)).data().to_vec();
            assert_ne!(base, bone, "bone treasure should render visibly at scale {sc}");

            let mut orb_pose = base_pose;
            orb_pose.prop = Some(Prop::Treasure {
                progress: 0.45,
                yaw: 0.5,
                orb: true,
            });
            let orb_img = r.draw(&orb_pose, sc, false, 0., (400., 400., 800.));
            assert_ne!(base.as_slice(), orb_img.data(), "orb treasure should render visibly at scale {sc}");
            assert_ne!(bone.as_slice(), orb_img.data(), "orb and bone should differ visually at scale {sc}");
            let side = orb_img.width() as usize;
            for (i, px) in orb_img.pixels().iter().enumerate() {
                assert!(
                    px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha(),
                    "invalid premultiplied pixel at {i}"
                );
                if px.alpha() > 0 {
                    let (x, y) = (i % side, i / side);
                    assert!(
                        (1..side - 1).contains(&x) && (1..side - 1).contains(&y),
                        "treasure pixel out of bounds at ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn spatial_portal_renders_vivid_primary_and_twin_when_cat_faded() {
        let mut r = Renderer::new(2);
        r.set_xiaohei(true);
        r.opacity = 0.08;
        let mut pose = Clip::Idle.frame(0.1).solve().project(0.);
        pose.portal = Some(Portal {
            open: 1.0,
            phase: 0.8,
            entering: true,
            twin: Some((55.0, -8.0)),
        });
        let img = r.draw(&pose, 0.55, false, 0., (400., 400., 800.));
        let side = img.width() as usize;
        let dpr = 2.0_f32;
        let pri = (ORIGIN.0 as f32 * dpr, ORIGIN.1 as f32 * dpr);
        let twin = (pri.0 + 55.0 * 0.55 * dpr, pri.1 - 8.0 * 0.55 * dpr);
        let mut pri_vivid = 0usize;
        let mut twin_vivid = 0usize;
        for (i, px) in img.pixels().iter().enumerate() {
            assert!(
                px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha(),
                "invalid premultiplied pixel at {i}: {:?}",
                px
            );
            if px.alpha() > 180 {
                let (x, y) = ((i % side) as f32, (i / side) as f32);
                if (x - pri.0).hypot(y - pri.1) < 38.0 {
                    pri_vivid += 1;
                }
                if (x - twin.0).hypot(y - twin.1) < 32.0 {
                    twin_vivid += 1;
                }
            }
        }
        assert!(
            pri_vivid > 80 && twin_vivid > 40,
            "portal should render vividly even when cat faded: pri={pri_vivid} twin={twin_vivid}"
        );
    }

    #[test]
    fn power_spark_renders_valid_pixels_inside_canvas() {
        for xiaohei in [false, true] {
            let mut r = Renderer::new(2);
            r.set_xiaohei(xiaohei);
            let base_pose = Clip::Sit.frame(0.2).solve().project(0.);
            let base = r.draw(&base_pose, 0.55, false, 0., (400., 400., 800.)).data().to_vec();
            let mut spark_pose = base_pose;
            spark_pose.power_spark = Some(0.35);
            let img = r.draw(&spark_pose, 0.55, false, 0., (400., 400., 800.));
            assert_ne!(base.as_slice(), img.data(), "power spark should render visibly (xiaohei={xiaohei})");
            let side = img.width() as usize;
            for (i, px) in img.pixels().iter().enumerate() {
                assert!(
                    px.red() <= px.alpha() && px.green() <= px.alpha() && px.blue() <= px.alpha(),
                    "invalid premultiplied pixel at {i}"
                );
                if px.alpha() > 0 {
                    let (x, y) = (i % side, i / side);
                    assert!(
                        (1..side - 1).contains(&x) && (1..side - 1).contains(&y),
                        "power spark pixel out of bounds at ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn dirty_rect_clear_matches_full_clear_exactly() {
        let mut r = Renderer::new(2);
        r.set_xiaohei(true);
        let mut fx_pose = Clip::Idle.frame(0.1).solve().project(0.);
        fx_pose.portal = Some(Portal {
            open: 1.0,
            phase: 0.7,
            entering: true,
            twin: Some((55.0, -8.0)),
        });
        fx_pose.heixiu = [Some((42.0, -10.0, 1.0, 1.0, 1.0, false)), None];
        let _ = r.draw(&fx_pose, 0.55, false, 0., (400., 400., 800.));
        assert!(r.clear_rect.is_none(), "wide effect frame must force full clear next");

        let idle_pose = Clip::Idle.frame(0.1).solve().project(0.);
        let _ = r.draw(&idle_pose, 0.55, false, 0., (400., 400., 800.));
        assert!(r.clear_rect.is_some(), "simple frame should record dirty clear rect");

        let sit_pose = Clip::Sit.frame(0.2).solve().project(0.);
        let got = r.draw(&sit_pose, 0.55, false, 0., (400., 400., 800.)).data().to_vec();

        let mut fresh = Renderer::new(2);
        fresh.set_xiaohei(true);
        let want = fresh.draw(&sit_pose, 0.55, false, 0., (400., 400., 800.)).data();
        assert_eq!(got.as_slice(), want, "dirty-rect clear must match fresh full clear pixel-for-pixel");
    }
}
