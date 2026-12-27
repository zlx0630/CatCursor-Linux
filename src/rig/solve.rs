//! CatRig.solve 的三维求解。所有动作和落爪修正完成后再生成膝盖、脚尖、耳朵与尾巴。
use super::{Frame, Point, Pose, XiaoheiMood, smooth};

const UP: Point = Point(0., 1., 0.);
const DOWN: Point = Point(0., -1., 0.);
const FORWARD: Point = Point(0., 0., 1.);

impl Point {
    fn minus(self, other: Point) -> Point {
        self.along(other, -1.)
    }
    fn scale(self, s: f32) -> Point {
        Point(self.0 * s, self.1 * s, self.2 * s)
    }
    fn dot(self, b: Point) -> f32 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    fn cross(self, b: Point) -> Point {
        Point(
            self.1 * b.2 - self.2 * b.1,
            self.2 * b.0 - self.0 * b.2,
            self.0 * b.1 - self.1 * b.0,
        )
    }
    fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn unit(self, fallback: Point) -> Point {
        let len = self.len();
        if len > 1e-6 {
            self.scale(len.recip())
        } else {
            fallback
        }
    }
    fn reject(self, axis: Point) -> Point {
        self.along(axis, -self.dot(axis))
    }
}

/// 预计算旋转，依次应用侧倾、俯仰和偏航。
fn rotation(Point(yaw, pitch, roll): Point) -> impl Fn(Point) -> Point {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let (sr, cr) = roll.sin_cos();
    move |Point(x, y, z)| {
        let (x, y) = (x * cr - y * sr, x * sr + y * cr);
        let (y, z) = (y * cp - z * sp, y * sp + z * cp);
        Point(x * cy + z * sy, y, z * cy - x * sy)
    }
}

/// 两段腿骨按目标距离等比伸展，过远时限制在原骨长的 1.7 倍内。
fn bend(hip: Point, target: Point, front: bool, pole: Point) -> (Point, Point) {
    let (mut upper, mut lower) = if front { (10.5, 10.5) } else { (11.5, 11.) };
    let delta = target.minus(hip);
    let reach = (upper + lower) * 0.985;
    let axis = delta.unit(DOWN);
    let len = delta.len().min(reach * 1.7);
    let stretch = (len / reach).max(1.);
    upper *= stretch;
    lower *= stretch;
    let d = len.max((upper - lower).abs() + 0.5);
    let mut side = pole.reject(axis);
    if side.len() < 0.05 {
        side = UP.reject(axis);
    }
    let along = ((upper * upper - lower * lower + d * d) / (2. * d)).clamp(-upper, upper);
    let height = (upper * upper - along * along).max(0.).sqrt();
    (
        hip.along(axis, along).along(side.unit(UP), height),
        hip.along(axis, len),
    )
}

impl Frame {
    /// 按姿态计算躯干、头部坐标轴和四肢骨架，保留三维深度供遮挡判断。
    pub fn solve(&self) -> Pose {
        // 1. 身体压缩时保持体积，翻滚时自动抬高躯干，避免穿过地面。
        let dir = rotation(Point(self.yaw, self.pitch, self.roll));
        let sq = self.squash.clamp(0.4, 2.);
        let k = sq.sqrt().recip();
        let vec = |p: Point| dir(Point(p.0 * k, p.1 * sq, p.2 * k));
        let local =
            |p: Point| dir(Point(p.0 * k, p.1 * sq - self.pivot, p.2 * k)).along(UP, self.pivot);
        let lift = (8. - local(self.pelvis).1.min(local(self.chest).1)).max(0.);
        let pt = |p: Point| local(p).along(self.root, 1.).along(UP, lift);
        let spine = self.chest.minus(self.pelvis);
        let length = spine.len();
        let axis = spine.unit(FORWARD);
        let up = smooth((axis.1 - 0.05) / 0.8);
        let front = Point(spine.0, 0., spine.2.max(-6.) + 9. + 6. * up).unit(FORWARD);
        let side = Point(front.2, 0., -front.0);
        let back = UP.mix(front.scale(-1.), up).reject(axis).unit(UP);
        let arch = (1.5 + (28. - length) * 0.35).clamp(-2., 7.);
        let mut joints = [Point::default(); 43];
        joints[0] = pt(self.pelvis);
        joints[1] = pt(self.pelvis.mix(self.chest, 0.5).along(back, arch * 0.5));
        joints[2] = pt(self.chest);

        // 2. 椭球形头部按实际旋转后的最低点限高，耳尖绕各自耳根摆动。
        let head = rotation(self.angles);
        let [x, y, z] = [Point(1., 0., 0.), UP, FORWARD].map(|a| vec(head(a.scale(0.8))));
        let mut center = pt(self.chest.mix(self.head, 0.85));
        center.1 = center
            .1
            .max(self.root.1 + Point(26. * x.1, 20. * y.1, 21.5 * z.1).len());
        joints[3] = pt(self.chest.along(axis, 6.)).mix(center, 0.45);
        joints[4] = center;
        for (i, sign) in [1., -1.].into_iter().enumerate() {
            let (sp, cp) = (-self.ears[i * 2]).sin_cos();
            let (sr, cr) = (-self.ears[i * 2 + 1]).sin_cos();
            let h = 28. * cp + 0.5 * sp;
            joints[5 + i] = center
                .along(x, sign * (15. + 0.5 * cr - h * sr))
                .along(y, 13. + 0.5 * sr + h * cr)
                .along(z, -2. + 28. * sp - 0.5 * cp);
        }
        joints[7..10].copy_from_slice(&[x, y, z]);

        // 3. 根据前后腿的弯曲方向解膝关节，再按抬爪高度和弯爪程度旋转脚尖。
        for (i, foot) in self.paws.iter().copied().enumerate() {
            let fore = i < 2;
            let sign = if i % 2 == 0 { 1. } else { -1. };
            let (base, width, drop, offset, roll) = if fore {
                (self.chest, 8.6, 5. + up, 1. + 9.5 * up, self.chest_roll)
            } else {
                (
                    self.pelvis,
                    9.2 + 2. * up,
                    5. - 4. * up,
                    2.5 * up,
                    self.pelvis_roll,
                )
            };
            let (s, c) = roll.sin_cos();
            let hip = base
                .along(UP, sign * width * s - drop * c)
                .along(side, sign * width * c + drop * s)
                .along(front, offset);
            let target = foot.along(UP, 4.6);
            let aim = target.minus(hip).unit(DOWN);
            let bend_sign = if fore { -1. } else { 1. };
            let pole = aim
                .cross(side)
                .scale(bend_sign)
                .along(
                    if fore { UP } else { front },
                    0.7 * bend_sign * aim.dot(side).powi(2),
                )
                .along(side, 0.28 * sign);
            let (knee, paw) = bend(hip, target, fore, pole);
            let flat = Point(0.1 * sign, 0., 1.).along(front, 0.6).unit(FORWARD);
            let lifted = paw
                .minus(knee)
                .unit(DOWN)
                .along(front, if fore { 0.9 } else { 0. })
                .unit(FORWARD);
            let toes = flat
                .mix(lifted, smooth((foot.1 - 4.) / 12.) * 0.85)
                .unit(flat)
                .mix(Point(0., -1., -0.25), self.curl[i].clamp(0., 1.) * 0.8)
                .unit(flat);
            let pad = paw.along(toes, 1.8).along(DOWN, 0.2);
            joints[10 + i * 5..15 + i * 5]
                .copy_from_slice(&[hip, knee, paw, pad, pad.along(toes, 6.5)].map(pt));
        }
        // 4. 从骨盆沿脊柱反向延伸尾巴，保留身体比例和特效的绘制参数。
        let base = self
            .pelvis
            .along(axis, -9. - up)
            .along(front, -3. - 7. * up)
            .along(back, 3. * (1. - up));
        self.tail_points(&mut joints[30..], pt(base), front, dir);
        Pose {
            joints,
            face: self.face,
            pupil: self.pupil,
            pads: false,
            prop: None,
            scroll_dig: None,
            dig_mound: None,
            dig_coat: None,
            night_moon: false,
            shake_lines: None,
            question: None,
            yaw: self.yaw,
            run_dust: None,
            paw_prints: [None; 12],
            carry_note: None,
            break_tea: None,
            notify_alert: None,
            hour_chime: None,
            sleep_bubble: None,
            heixiu: [None; 2],
            xiaohei_wings: None,
            xiaohei_mood: XiaoheiMood::Normal,
            space_ring: None,
            portal: None,
            power_spark: None,
            shape: [
                up,
                length,
                self.root.1,
                self.roll,
                self.ears[0],
                self.ears[1],
                self.ears[2],
                self.ears[3],
                self.shadow[0],
                self.shadow[1],
                self.spinner,
                self.loud,
            ],
        }
    }

    /// 从尾根逐节传递朝向、曲率和摆动，触地时沿地面延伸并保持节长。
    fn tail_points(
        &self,
        out: &mut [Point],
        base: Point,
        front: Point,
        dir: impl Fn(Point) -> Point,
    ) {
        let [lift, side, up, curl, wave, phase, ground] = self.tail;
        let ground = ground.clamp(0., 1.);
        let turn = rotation(Point(-side, 0., 0.));
        let (s, c) = lift.sin_cos();
        let mut tangent = dir(turn(front.scale(-c).along(UP, s)));
        let mut normal = dir(turn(front.scale(s).along(UP, c)));
        let mut flat = dir(turn(front.scale(-1.)));
        flat.1 = 0.;
        flat = if flat.len() > 0.05 {
            flat.unit(FORWARD)
        } else {
            FORWARD
        };
        let mut bend = 0.;
        let (sn, cs) = (up / 12.).sin_cos();
        let seg_scale = if self.tail_scale > 0. {
            self.tail_scale
        } else {
            1.0
        };
        let len = 52. * seg_scale / 12.;
        out[0] = base.along(UP, (self.root.1 + 4.5 - base.1).max(0.) * ground);
        for i in 1..=12 {
            let t = i as f32 / 12.;
            let swing = wave * (phase - 3.6 * t).sin() * (0.15 + 0.85 * t);
            let delta = (curl / 12. + swing - bend).clamp(-1.2, 1.2);
            bend = swing;
            let next = tangent
                .along(normal.cross(tangent), -delta.tan())
                .unit(FORWARD);
            tangent = next.scale(cs).along(normal, sn).unit(FORWARD);
            normal = normal
                .along(next, -sn / cs.max(0.2))
                .unit(FORWARD)
                .reject(tangent)
                .unit(FORWARD);
            let prev = out[i - 1];
            let mut p = prev.along(tangent, len);
            let floor = self.root.1 + 4.5 - 2.8 * t.powf(0.9);
            if ground > 0. && p.1 < floor {
                let height = (floor - p.1) * ground;
                let dy = (p.1 + height - prev.1).clamp(-len, len);
                let mut d = tangent.along(flat, (0.45 - tangent.dot(flat)).max(0.));
                d.1 = 0.;
                let hit = prev
                    .along(d.unit(flat), (len * len - dy * dy).max(0.05).sqrt())
                    .along(UP, dy);
                let adjusted = normal
                    .along(UP, 3. * (height / len).min(ground))
                    .reject(hit.minus(prev).unit(FORWARD))
                    .unit(UP);
                p = p.mix(hit, ground);
                tangent = p.minus(prev).unit(FORWARD);
                normal = normal.mix(adjusted, ground).reject(tangent).unit(normal);
            }
            let d = Point(tangent.0, 0., tangent.2);
            flat = d.along(flat, 1. - d.len()).unit(flat);
            out[i] = p;
        }
    }
}
