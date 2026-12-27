//! 将眼、嘴、额头纹样贴合到头部椭球，转身时只保留朝向相机的部分。
use super::*;

fn normal(p: Point) -> Point {
    let n = (p.0 * p.0 + p.1 * p.1 + p.2 * p.2).sqrt().max(1e-6);
    Point(p.0 / n, p.1 / n, p.2 / n)
}

fn project(j: &[Point; 43], p: Point) -> Point {
    j[4].along(j[7], p.0).along(j[8], p.1).along(j[9], p.2)
}

/// 单位方向与头部椭球的交点和法线。
fn skull(p: Point) -> (Point, Point) {
    let u = normal(Point(p.0 / 26., p.1 / 20., p.2 / 21.5));
    (
        Point(u.0 * 26., u.1 * 20., u.2 * 21.5),
        normal(Point(u.0 / 26., u.1 / 20., u.2 / 21.5)),
    )
}

/// 在球面切平面排布五官后，再将每个轮廓点投回头部。
fn decal(j: &[Point; 43], az: f32, el: f32, s: f32) -> impl Fn(f32, f32) -> (Point, f32) + '_ {
    let (p, n) = skull(Point(az.sin() * el.cos(), el.sin(), az.cos() * el.cos()));
    let x = normal(Point(n.2, 0., -n.0));
    let y = Point(n.1 * x.2, n.2 * x.0 - n.0 * x.2, -n.1 * x.0);
    move |u, v| {
        let (a, b) = skull(p.along(x, u).along(y, v));
        (
            project(j, a),
            (j[7].2 * b.0 + j[8].2 * b.1 + j[9].2 * b.2) / (s * 0.8),
        )
    }
}

impl Renderer {
    fn visible(&self, p: Point) -> bool {
        let n = self.image.width() as usize;
        let (x, y) = (p.0 as usize, p.1 as usize);
        if x >= n || y >= n {
            return false;
        }
        let px = self.pixels[y * n + x];
        px.part == HEAD || (px.distance < 0. && px.depth < p.2 + 0.5 * self.scale)
    }

    /// 限制表情在头部可见范围，保留横向转头时瞳孔和眼皮的透视。
    /// @param j 画布上的关节和头部坐标轴
    /// @param f 骨架表情通道
    /// @param spinner 等待指示器的周期相位
    /// @param pupil 瞳孔相对放大程度，零时使用原始轮廓
    /// @param mood 青耳小黑专属简笔表情态
    pub(super) fn face(
        &mut self,
        j: &[Point; 43],
        f: &[f32; 16],
        spinner: f32,
        pupil: f32,
        mood: XiaoheiMood,
    ) {
        // 1. 眼皮闭合、眯眼或转晕时，让原动作接管眼睛。
        let s = self.scale;
        let small = 1. - ((s - 0.50) / 0.25).clamp(0., 1.);
        if self.orange {
            self.markings(j, f[11]);
        }
        let (open, happy, dizzy) = (f[0].clamp(0., 1.25), f[1].clamp(0., 1.), f[2]);
        let light = if pupil > 0. && dizzy < 0.05 {
            smooth(open, 0.55, 0.9) * (1. - smooth(happy, 0., 0.35))
        } else {
            0.
        };
        // 2. 虹膜向内增厚时缩小瞳孔，保持眼睛外缘不变。
        let iris = (1. - pupil) * light * 1.45;
        for sign in [1., -1.] {
            let at = decal(
                j,
                sign * if self.xiaohei { 0.49 } else { 0.485 } + f[3].clamp(-1., 1.) * 0.09,
                if self.xiaohei { 0.08 } else { 0.12 } + f[4].clamp(-1., 1.) * 0.09,
                s,
            );
            let alpha = smooth(at(0., 0.).1, 0.08, 0.26);
            if alpha <= 0. {
                continue;
            }
            let lid = happy.max(1. - smooth(open, 0.3, 0.55)) > 0.5 || dizzy > 0.5;
            let color = if self.xiaohei {
                if dizzy > 0.5 { 0x5ae288 } else { 0xe8fff0 }
            } else if !self.orange {
                AMBER
            } else if lid {
                DARK
            } else {
                0xfff3d6
            };
            let mut upper = if open > 0.12 {
                0.3 + 0.7 * (open - 0.12) / 0.88
            } else {
                -0.5 + 0.8 * open / 0.12
            };
            let mut lower = -0.5 - 0.5 * (open / 0.3).min(1.);
            if open > 1. {
                upper = open;
                lower = -open;
            }
            upper += (0.62 - upper) * happy;
            lower += (0.62 - lower) * happy;
            let offset = 1.2 * (1. - open.min(1.)) * (1. - happy) - 2. * happy;
            let slant = 0.16
                * smooth(open, 0., 0.3)
                * (1. - smooth(open, 0.45, 0.95))
                * (1. - happy)
                * sign;
            let count = if dizzy > 0.5 { 31 } else { 26 };
            let mut pts = [Point::default(); 31];
            let mut total = 0.;
            let mut len = 0;
            for i in 0..count {
                let (a, b) = if dizzy > 0.5 {
                    let t = i as f32 / 30.;
                    let (v, u) = (TAU * t * 2.15 + f[13] * sign).sin_cos();
                    let r = 6.1 * (0.06 + 0.94 * t);
                    (r * u * sign, r * v)
                } else {
                    let (v, u) = (TAU * i as f32 / 26.).sin_cos();
                    let (rx, ry) = if self.xiaohei {
                        (8.4, 7.3)
                    } else {
                        let r = 5.6 * (1. - 0.5 * dizzy) - iris * 0.5;
                        (r, r)
                    };
                    (
                        u * rx * (1. + 0.04 * happy.max(1. - open)),
                        offset + ry * v * if v > 0. { upper - slant * u } else { -lower },
                    )
                };
                let (p, facing) = at(a, b);
                if facing > 0.06 && self.visible(p) {
                    pts[len] = p;
                    total += facing;
                    len += 1;
                }
            }
            if len < 2 {
                continue;
            }
            if self.xiaohei && !lid {
                if mood == XiaoheiMood::DotEyes {
                    // MTJJ 豆豆白眼：纯白小圆点贴合曲面，简洁呆萌。
                    let gx = f[3].clamp(-1., 1.) * 0.65;
                    let gy = f[4].clamp(-1., 1.) * 0.45;
                    let (dc, df) = at(gx, offset + gy);
                    if df > 0.14 && self.visible(dc) {
                        let mut dot = PathBuilder::new();
                        dot.push_circle(dc.0, dc.1, (3.2 * s).max(2.15 + 0.35 * small));
                        self.fill(dot, 0xfafcfa, alpha);
                    }
                    continue;
                }
                if mood == XiaoheiMood::Deadpan {
                    // 经典「— —」死鱼眼：平顶半月白眼 + 黑色平直上眼睑线 + 柔绿外缘微光。
                    let mut dpts = [Point::default(); 26];
                    let mut dlen = 0;
                    for i in 0..26 {
                        let (v, u) = (TAU * i as f32 / 26.).sin_cos();
                        let yv = v.min(0.15);
                        let (p, facing) = at(u * 8.4, offset + 7.0 * yv);
                        if facing > 0.06 && self.visible(p) {
                            dpts[dlen] = p;
                            dlen += 1;
                        }
                    }
                    if dlen >= 3 {
                        let mut sclera = PathBuilder::new();
                        sclera.move_to(dpts[0].0, dpts[0].1);
                        for pt in &dpts[1..dlen] {
                            sclera.line_to(pt.0, pt.1);
                        }
                        sclera.close();
                        self.fill(sclera, 0xfafcfa, alpha);
                    }
                    let gx = f[3].clamp(-1., 1.) * 1.4;
                    let pr = 3.8 + 0.7 * pupil.clamp(0., 1.);
                    let mut pup_pts = [Point::default(); 16];
                    let mut plen = 0;
                    for i in 0..16 {
                        let (v, u) = (TAU * i as f32 / 16.).sin_cos();
                        let py = (offset - 1.4 + v * pr).min(offset + 7.0 * 0.15);
                        let (p, facing) = at(gx + u * pr, py);
                        if facing > 0.08 && self.visible(p) {
                            pup_pts[plen] = p;
                            plen += 1;
                        }
                    }
                    if plen >= 3 {
                        let mut pup = PathBuilder::new();
                        pup.move_to(pup_pts[0].0, pup_pts[0].1);
                        for pt in &pup_pts[1..plen] {
                            pup.line_to(pt.0, pt.1);
                        }
                        pup.close();
                        self.fill(pup, 0x070808, alpha);
                    }
                    let (rc, rf) = at(gx, offset - 3.6);
                    if rf > 0.16 && self.visible(rc) {
                        let mut refl = PathBuilder::new();
                        refl.push_circle(rc.0, rc.1, (1.35 * s).max(0.75));
                        self.fill(refl, 0x66d48a, alpha * 0.45);
                    }
                    let (h1, h1f) = at(gx - pr * 0.35, offset - 0.6);
                    if h1f > 0.18 && self.visible(h1) {
                        let mut spot = PathBuilder::new();
                        spot.push_circle(h1.0, h1.1, (1.1 * s).max(0.7));
                        self.fill(spot, 0xffffff, alpha);
                    }
                    let mut lid_pts = [Point::default(); 6];
                    let mut llen = 0;
                    for i in 0..6 {
                        let u = -9.2 + 18.4 * (i as f32 / 5.);
                        let (p, facing) = at(u, offset + 7.0 * 0.16);
                        if facing > 0.08 && self.visible(p) {
                            lid_pts[llen] = p;
                            llen += 1;
                        }
                    }
                    if llen >= 2 {
                        self.stroke(
                            &lid_pts[..llen],
                            0xe8fff0,
                            (3.4 * s).max(2.3 + 0.5 * small),
                            false,
                            alpha * 0.65,
                        );
                        self.stroke(
                            &lid_pts[..llen],
                            0x070808,
                            (2.3 * s).max(1.6 + 0.4 * small),
                            false,
                            alpha,
                        );
                    }
                    continue;
                }
                // 正宗罗小黑大白眼 + 曲面透视大黑瞳 + 微弱薄荷反光 + 单主高光，彻底杜绝绿钮扣眼。
                let mut sclera = PathBuilder::new();
                sclera.move_to(pts[0].0, pts[0].1);
                for pt in &pts[1..len] {
                    sclera.line_to(pt.0, pt.1);
                }
                sclera.close();
                self.fill(sclera, 0xfafcfa, alpha);

                let gx = f[3].clamp(-1., 1.) * 1.6;
                let gy = f[4].clamp(-1., 1.) * 1.1;
                let pr = 4.4 + 0.95 * pupil.clamp(0., 1.);
                let mut pup_pts = [Point::default(); 18];
                let mut plen = 0;
                for i in 0..18 {
                    let (v, u) = (TAU * i as f32 / 18.).sin_cos();
                    let (p, facing) = at(gx + u * pr, offset + gy + v * pr);
                    if facing > 0.08 && self.visible(p) {
                        pup_pts[plen] = p;
                        plen += 1;
                    }
                }
                if plen >= 3 {
                    let mut pup = PathBuilder::new();
                    pup.move_to(pup_pts[0].0, pup_pts[0].1);
                    for pt in &pup_pts[1..plen] {
                        pup.line_to(pt.0, pt.1);
                    }
                    pup.close();
                    self.fill(pup, 0x070808, alpha);
                }
                // 瞳孔下方极克制的柔薄荷反光与左上角清晰白高光。
                let (rc, rf) = at(gx, offset + gy - pr * 0.56);
                if rf > 0.16 && self.visible(rc) {
                    let mut refl = PathBuilder::new();
                    refl.push_circle(rc.0, rc.1, (1.55 * s).max(0.8));
                    self.fill(refl, 0x66d48a, alpha * 0.45);
                }
                let (h1, h1f) = at(gx - pr * 0.38, offset + gy + pr * 0.42);
                if h1f > 0.18 && self.visible(h1) {
                    let mut spot = PathBuilder::new();
                    spot.push_circle(h1.0, h1.1, (1.45 * s).max(0.85));
                    self.fill(spot, 0xffffff, alpha);
                }
                continue;
            }
            let width = (1.5 + iris) * s * if dizzy > 0.5 { 0.92 } else { 1. + 0.12 * happy };
            let weight = 0.45 + 0.55 * (total * 1.15 / len as f32).min(1.);
            self.stroke(
                &pts[..len],
                color,
                (width * weight).max(0.95),
                dizzy <= 0.5,
                alpha,
            );
            // 3. 高光跟随瞳孔的曲面投影，小尺寸下保证至少 1px 可见。
            if light > 0. {
                let (p, facing) = at(-1.5, 1.5);
                if facing > 0.25 && self.visible(p) {
                    let mut spot = PathBuilder::new();
                    spot.push_circle(p.0, p.1, (2.0 * s).max(1.05));
                    self.fill(spot, 0xffffff, alpha * light * smooth(facing, 0.25, 0.57));
                }
                if pupil > 0.45 {
                    let (q, q_facing) = at(1.6, -1.3);
                    if q_facing > 0.25 && self.visible(q) {
                        let mut glint = PathBuilder::new();
                        glint.push_circle(q.0, q.1, (0.9 * s).max(0.55));
                        self.fill(
                            glint,
                            0xffffff,
                            alpha * light * 0.75 * smooth(q_facing, 0.25, 0.57),
                        );
                    }
                }
            }
        }
        if self.xiaohei && dizzy <= 0.5 {
            if mood == XiaoheiMood::DotEyes && f[10] <= 0.03 {
                // 豆豆眼配套迷你「ω」猫嘴。
                let at = decal(j, 0., -0.25, s);
                let alpha = smooth(at(0., 0.).1, 0.08, 0.26);
                if alpha > 0. {
                    for arc_sign in [-1.0_f32, 1.0_f32] {
                        let mut pts = [Point::default(); 7];
                        let mut len = 0;
                        for i in 0..7 {
                            let u_norm = i as f32 / 6.;
                            let x = arc_sign * 4.6 * u_norm;
                            let y = -2.3 * (std::f32::consts::PI * u_norm).sin();
                            let (p, facing) = at(x, y);
                            if facing > 0.08 && self.visible(p) {
                                pts[len] = p;
                                len += 1;
                            }
                        }
                        if len >= 2 {
                            self.stroke(
                                &pts[..len],
                                0xe8fff0,
                                (1.5 * s).max(1.25 + 0.3 * small),
                                false,
                                alpha,
                            );
                        }
                    }
                }
            }
            if mood == XiaoheiMood::Blush {
                // 摸头/蹭手/呼噜时的粉嫩「///」斜杠腮红。
                for sign in [1., -1.] {
                    let at = decal(j, sign * 0.62, -0.15, s);
                    let alpha = smooth(at(0., 0.).1, 0.08, 0.26);
                    if alpha <= 0. {
                        continue;
                    }
                    for k in -1..=1 {
                        let ox = k as f32 * 3.4;
                        let (p0, f0) = at(ox - 1.1, -2.1);
                        let (p1, f1) = at(ox + 1.1, 2.1);
                        if f0 > 0.10 && f1 > 0.10 && self.visible(p0) && self.visible(p1) {
                            self.stroke(
                                &[p0, p1],
                                0xff9ab0,
                                (1.45 * s).max(1.15 + 0.3 * small),
                                false,
                                alpha * 0.88,
                            );
                        }
                    }
                }
            }
        }
        if f[10] > 0.03 {
            self.mouth(j, f[10].min(1.15));
        }
        if f[11] > 0.01 {
            self.spinner(j, f[11], spinner);
        }
    }

    /// 张嘴时绘制口腔、舌头和两颗小尖牙。
    fn mouth(&mut self, j: &[Point; 43], open: f32) {
        let at = decal(j, 0., -0.3, self.scale);
        let alpha = smooth(at(0., 0.).1, 0.06, 0.24);
        if alpha == 0. {
            return;
        }
        let w = 2.8 + 5.2 * open.min(1.).sqrt();
        let h = 12.5 * open;
        let y = 3.2 - 1.6 * open;
        for part in 0..if open > 0.35 { 4 } else { 2 } {
            let mut path = PathBuilder::new();
            let mut len = 0;
            for i in 0..if part < 2 { 22 } else { 3 } {
                let (v, u) = (TAU * i as f32 / 22.).sin_cos();
                let (x, y) = match part {
                    0 => (
                        u * w * (1. - 0.1 * v.min(0.).powi(2)),
                        y + v * if v > 0. { 2.2 * open } else { h },
                    ),
                    1 => (
                        u * w * 0.62,
                        y - 0.72 * h + v * h * if v > 0. { 0.26 } else { 0.2 },
                    ),
                    _ => (
                        if part == 2 { w } else { -w } * [0.74, 0.34, 0.52][i],
                        3.2 + open * [-0.5, 0.3, -4.2][i],
                    ),
                };
                let (p, facing) = at(x, y);
                if facing < 0.06 || !self.visible(p) {
                    continue;
                }
                if len == 0 {
                    path.move_to(p.0, p.1)
                } else {
                    path.line_to(p.0, p.1)
                }
                len += 1;
            }
            if len >= 3 {
                path.close();
                let color = match part {
                    0 if self.xiaohei => 0x1e4a63,
                    0 if self.orange => 0x6b1420,
                    0 => 0xa32a38,
                    1 if self.xiaohei => 0x63c8ff,
                    1 => 0xf2878c,
                    _ => 0xffffff,
                };
                self.fill(path, color, alpha);
            }
        }
    }

    /// 等待指示器位于额头，八个辐条随头部曲面透视缩短。
    fn spinner(&mut self, j: &[Point; 43], amount: f32, phase: f32) {
        let at = decal(j, 0., 0.99, self.scale);
        let base = if self.orange {
            [190., 92., 20.]
        } else {
            [62.; 3]
        };
        for i in 0..8 {
            let t = i as f32 / 8.;
            let (sin, cos) = (TAU * t).sin_cos();
            let ray = |r: f32, v: f32| at(-sin * r - cos * v, cos * r - sin * v);
            let (p, facing) = ray(7.4, 0.);
            let alpha =
                amount * smooth(facing, 0.16, 0.42) * smooth(j[9].2 / self.scale, -0.5, -0.15);
            if alpha < 0.02 || !self.visible(p) {
                continue;
            }
            let k = smooth((phase - t).rem_euclid(1.), 0.12, 0.98);
            let [r, g, b] = base.map(|v| (255. + (v - 255.) * k).round() as u32);
            let mut path = PathBuilder::new();
            for m in 0..14 {
                let sign = if m < 7 { 1. } else { -1. };
                let (v, u) = ((m % 7) as f32 * TAU / 12. - TAU / 4.).sin_cos();
                let p = ray(7.4 + sign * (0.95 + 1.75 * u), 1.75 * v * sign).0;
                if m == 0 {
                    path.move_to(p.0, p.1)
                } else {
                    path.line_to(p.0, p.1)
                }
            }
            path.close();
            self.fill(path, r << 16 | g << 8 | b, alpha);
        }
    }

    /// 头顶、后脑和脸颊条纹使用椭球经纬线，转身后不会留在脸正面。
    fn markings(&mut self, j: &[Point; 43], spinner: f32) {
        let mut band = |a: f32, b: f32, c: f32, d: f32, w: f32, opacity: f32| {
            let point = |t: f32| {
                let (sa, ca) = (a + (c - a) * t).sin_cos();
                let (sb, cb) = (b + (d - b) * t).sin_cos();
                let p = Point(26. * sa, 20. * ca * sb, 21.5 * ca * cb);
                let n = normal(Point(sa / 26., ca * sb / 20., ca * cb / 21.5));
                (
                    project(j, p),
                    normal(j[7].along(j[7], n.0 - 1.).along(j[8], n.1).along(j[9], n.2)),
                )
            };
            let mut path = PathBuilder::new();
            let mut other = [Point::default(); 13];
            let mut count = 0;
            for i in 0..=12 {
                let t = i as f32 / 12.;
                let (p, n) = point(t);
                if n.2 < -0.12 || !self.visible(p) {
                    continue;
                }
                let q = point(t + 0.03).0;
                let (x, y, z) = (q.0 - p.0, q.1 - p.1, q.2 - p.2);
                let dir = normal(Point(
                    y * n.2 - z * n.1,
                    z * n.0 - x * n.2,
                    x * n.1 - y * n.0,
                ));
                let r = w * self.scale * (4. * t * (1. - t)).powf(0.6);
                let u = p.along(dir, r);
                if count == 0 {
                    path.move_to(u.0, u.1)
                } else {
                    path.line_to(u.0, u.1)
                }
                other[count] = p.along(dir, -r);
                count += 1;
            }
            if count < 3 {
                return;
            }
            for p in other[..count].iter().rev() {
                path.line_to(p.0, p.1)
            }
            path.close();
            self.fill(path, STRIPE, opacity);
        };
        for side in [-1., 1.] {
            band(side * 0.98, 0.02, side * 1.5, -0.25, 1.25, 1.);
            band(side * 0.94, -0.42, side * 1.42, -0.95, 1.2, 1.);
            band(side * 0.36, 1.85, side * 0.42, 2.75, 1.5, 1.);
            band(side * 0.27, 0.68, side * 0.3, 1.5, 1.5, 1. - spinner);
        }
        band(0., 1.75, 0., 2.95, 1.7, 1.);
        band(0., 0.62, 0., 1.6, 1.7, 1. - spinner);
    }
}
