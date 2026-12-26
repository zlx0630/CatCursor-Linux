//! 以屏幕空间胶囊体连接骨骼，按像素深度决定四肢、尾巴和头部的遮挡。
use crate::rig::{COS, Point, Pose, Prop, SIN};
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
    /// 猫图层的整体不透明度，范围 0 到 1。
    /// 仅在所有绘制完成后应用一次，避免重叠处变深。
    pub opacity: f32,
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
            opacity: 1.,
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
                let out_a = (255. * alpha + old * (1. - alpha)).round().min(255.);
                for (channel, shift) in [16, 8, 0].into_iter().enumerate() {
                    let a = ((WHITE >> shift) & 255) as f32;
                    let mut b = ((color >> shift) & 255) as f32;
                    if p.stripe > 0. {
                        b += (((STRIPE >> shift) & 255) as f32 - b) * p.stripe;
                    }
                    let src = (a + (b - a) * mix) * alpha;
                    dst[channel] = (src + dst[channel] as f32 * (1. - alpha))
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
        if let Some(Prop::Drool {
            phase,
            alpha,
            puddle,
        }) = pose.prop
        {
            self.drool_puddle(&j, phase, alpha, puddle, dpr);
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
        if pose.pads {
            self.paw_pads(&j, dpr);
        }

        // 3. 五官随头部局部坐标转动，背向相机或被前景挡住时不可见。
        self.face(&j, &pose.face, pose.shape[10], pose.pupil);
        self.effects(&j, &pose.face, pose.face[14]);
        if let Some(prop) = pose.prop {
            self.prop(&j, prop, dpr);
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
            for c in self.image.data_mut() {
                *c = ((*c as u16 * alpha + 128) >> 8) as u8;
            }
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
}
