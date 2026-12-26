//! 以屏幕空间胶囊体连接骨骼，按像素深度决定四肢、尾巴和头部的遮挡。
use crate::rig::{COS, Point, Pose, SIN};
use std::f32::consts::TAU;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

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

/// 按原版平滑曲线进入或退出特效，避免相位回绕时闪烁。
fn smooth(t: f32, start: f32, end: f32) -> f32 {
    let u = ((t - start) / (end - start)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

pub struct Renderer {
    image: Pixmap,
    /// 距离和深度复用同一片小画布，静止时不创建新图层。
    pixels: Vec<Pixel>,
    scale: f32,
    orange: bool,
    bounds: [usize; 4],
}

impl Renderer {
    pub fn new(dpr: u32) -> Self {
        let side = SIDE * dpr;
        Self {
            image: Pixmap::new(side, side).unwrap(),
            pixels: vec![EMPTY; (side * side) as usize],
            scale: 1.,
            orange: false,
            bounds: [0; 4],
        }
    }

    /// 在两关节间插值半径，描边只取整体轮廓，避免每个骨节都出现一圈白边。
    fn bone(&mut self, part: u8, a: Point, b: Point, r: f32, end: f32, striped: bool) {
        let s = self.scale;
        let n = self.image.width() as usize;
        let margin = r.max(end) + 5. * s + 1.;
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
        let axes = [(j[7], 26.), (j[8], 20.), (j[9], 21.5)];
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
        let margin = 5. * self.scale + 1.;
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
        let scale = pose.shape[9];
        let mut paint = Paint::default();
        paint.set_color_rgba8(0, 0, 0, (5.4 * pose.shape[8]) as u8);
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

    /// 合成预乘透明像素，异色的细边只出现在不同肢体的交界处。
    fn shade(&mut self) {
        let n = self.image.width() as usize;
        let [left, top, right, bottom] = self.bounds;
        let data = self.image.data_mut();
        let fur = if self.orange { 0xee8e35 } else { 0x050505 };
        let rim = if self.orange { 0xb4520f } else { 0x414141 };
        let outline = 3.1 * self.scale;
        for y in top..bottom {
            for x in left..right {
                let i = y * n + x;
                let p = self.pixels[i];
                let alpha = (outline - p.distance + 0.5).clamp(0., 1.);
                if alpha == 0. {
                    continue;
                }
                let edge = p.part != 0
                    && p.part != HEAD
                    && p.part != 5
                    && (p.depth - self.pixels[i.saturating_sub(n)].depth).abs() > 6. * self.scale
                    && (self.pixels[i.saturating_sub(1)].part != p.part
                        || self.pixels[i.saturating_sub(n)].part != p.part)
                    && p.distance < -1.;
                let color = if edge { rim } else { fur };
                let mix = (0.5 - p.distance).clamp(0., 1.);
                let dst = &mut data[4 * i..4 * i + 4];
                let old = dst[3] as f32;
                for (channel, shift) in [16, 8, 0].into_iter().enumerate() {
                    let a = ((WHITE >> shift) & 255) as f32;
                    let mut b = ((color >> shift) & 255) as f32;
                    if p.stripe > 0. {
                        b += (((STRIPE >> shift) & 255) as f32 - b) * p.stripe;
                    }
                    dst[channel] = ((a + (b - a) * mix) * alpha) as u8;
                }
                dst[3] = (255. * alpha + old * (1. - alpha)) as u8;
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
        self.image.data_mut().fill(0);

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
            let tip = j[i];
            let middle = root.mix(tip, 0.53);
            self.bone(HEAD, root, middle, 9.3 * s, 6. * s, false);
            self.bone(HEAD, middle, tip.mix(root, 0.05), 6. * s, 1.9 * s, false);
        }
        // 星星后半圈和呼噜声波在身体后方，先绘制以保留尾巴和耳朵的遮挡。
        if pose.face[7] > 0.01 {
            self.stars(head, pose.face[7], pose.face[14], true);
        }
        if pose.face[15] > 0.01 {
            self.purr(&j, pose.face[15], pose.face[14]);
        }
        self.shade();
        if self.orange {
            self.bands(&j, spine, radii, up);
        }

        // 3. 五官随头部局部坐标转动，背向相机或被前景挡住时不可见。
        self.face(&j, &pose.face, pose.shape[10]);
        self.effects(&j, &pose.face, pose.face[14]);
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
        &self.image
    }

    /// 用圆角折线画眼睛、斑纹和动作特效。
    fn line(&mut self, points: &[Point], color: u32, width: f32, closed: bool) {
        self.stroke(points, color, width, closed, 1.);
    }

    fn fill(&mut self, path: PathBuilder, color: u32, opacity: f32) {
        let Some(path) = path.finish() else { return };
        let mut paint = Paint::default();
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
        let mut paint = Paint::default();
        paint.set_color_rgba8(
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
            (opacity * 255.) as u8,
        );
        if closed && self.orange && color == 0xfff3d6 {
            let mut fill = Paint::default();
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
            self.fill(path, 0xffffff, 1.);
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
            self.line(&path[..points.len()], ink, weight, index == 2);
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
            for (color, width) in [(WHITE, 5.), (ink, 2.2)] {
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
    fn effects(&mut self, j: &[Point; 43], f: &[f32; 16], phase: f32) {
        let s = self.scale;
        let h = j[4];
        let point = |x: f32, y: f32| Point(h.0 + x * s, h.1 + y * s, 0.);
        if f[5] > 0.01 {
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
                self.stroke(&p, WHITE, s * (width + 2.6), false, alpha);
                self.stroke(&p, 0x3a3a3a, s * width, false, alpha);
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

    /// 星星和爱心共用固定宽度白边，填色和描边同步淡出。
    fn sticker(&mut self, path: &Path, transform: Transform, size: f32, opacity: f32) {
        let alpha = (opacity * 255.).round() as u8;
        let mut paint = Paint::default();
        paint.set_color_rgba8(246, 246, 243, alpha);
        let stroke = Stroke {
            width: 2.6 / size,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.image
            .stroke_path(path, &paint, &stroke, transform, None);
        paint.set_color_rgba8(234, 183, 60, alpha);
        self.image
            .fill_path(path, &paint, FillRule::Winding, transform, None);
    }

    /// 五颗星绕头顶的水平圆周旋转，按相机俯角投影，近侧稍大。
    fn stars(&mut self, head: Point, amount: f32, phase: f32, behind: bool) {
        let mut star = PathBuilder::new();
        star.move_to(0., -1.);
        for i in 1..10 {
            let (sin, cos) = (TAU * i as f32 / 10.).sin_cos();
            let r = if i % 2 == 0 { 1. } else { 0.52 };
            star.line_to(r * sin, -r * cos);
        }
        star.close();
        let star = star.finish().unwrap();
        let radius = 24. * (0.7 + 0.3 * amount);
        let mut orbit: [(f32, f32); 5] =
            std::array::from_fn(|i| (TAU * (phase + i as f32 / 5.)).sin_cos());
        orbit.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for (sin, cos) in orbit {
            if (sin < 0.) != behind {
                continue;
            }
            let x = head.0 + self.scale * radius * cos;
            let y = head.1 + self.scale * (radius * sin * SIN - (40. + 3. * sin * cos) * COS);
            let size = 4.1 * (0.85 + 0.15 * sin) * (0.4 + 0.6 * amount);
            let r = size * self.scale;
            self.sticker(
                &star,
                Transform::from_row(r, 0., 0., r, x, y),
                size,
                (amount * 1.5).min(1.),
            );
        }
    }

    /// 三颗心交替从头部两侧上浮，沿弧线轻摇并渐隐。
    fn hearts(&mut self, head: Point, amount: f32, phase: f32) {
        let mut heart = PathBuilder::new();
        heart.move_to(0., 1.);
        heart.cubic_to(-1.5, -0.05, -1.15, -1.15, -0.5, -1.05);
        heart.cubic_to(-0.2, -1., 0., -0.75, 0., -0.5);
        heart.cubic_to(0., -0.75, 0.2, -1., 0.5, -1.05);
        heart.cubic_to(1.15, -1.15, 1.5, -0.05, 0., 1.);
        heart.close();
        let heart = heart.finish().unwrap();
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
                &heart,
                Transform::from_row(r * cos, r * sin, -r * sin, r * cos, x, y),
                size,
                alpha,
            );
        }
    }

    /// 以头、胸、骨盆的横向外缘为起点，向两侧传出三道呼噜声波。
    fn purr(&mut self, j: &[Point; 43], amount: f32, phase: f32) {
        let s = self.scale;
        let y = j[2].mix(j[4], 0.15).1;
        let mut paint = Paint::default();
        let stroke = Stroke {
            width: 1.5 * s,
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
            paint.set_color_rgba8(141, 141, 141, (alpha * 255.).round() as u8);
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

/// 黑色指针保留细白边以适应深色桌面，圆心与点击位置重合。
/// @param dpr 屏幕像素倍率
/// @return 以逻辑坐标 (24, 24) 为中心的透明图层
pub fn laser(dpr: u32) -> Pixmap {
    let mut image = Pixmap::new(48 * dpr, 48 * dpr).unwrap();
    let mut paint = Paint::default();
    for (r, color) in [(4.75, 255), (3.5, 0)] {
        paint.set_color_rgba8(color, color, color, 255);
        image.fill_path(
            &PathBuilder::from_circle(24., 24., r).unwrap(),
            &paint,
            FillRule::Winding,
            Transform::from_scale(dpr as f32, dpr as f32),
            None,
        );
    }
    image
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
}
