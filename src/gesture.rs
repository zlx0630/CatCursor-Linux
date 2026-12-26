//! 移植 CatCursor (MIT) 的 CatController.Shake，输入为逻辑像素和单调秒。
//! 每次折返才回看最近 24 段行程，高回报率鼠标不需要缓存每一个采样点。

use crate::rig::Clip;

#[derive(Default, Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
    /// 保持原版毫秒时标，折返后再换算成秒比较速度和持续时间。
    t: f64,
}

impl Point {
    fn distance(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

struct Stroke {
    start: Point,
    end: Point,
    len: f64,
    duration: f64,
    path: f64,
    /// 路径和首尾连线围成的有向面积的两倍，屏幕坐标下顺时针为正。
    area: f64,
}

impl Stroke {
    fn center_distance(&self, other: &Self) -> f64 {
        (self.start.x + self.end.x - other.start.x - other.end.x)
            .hypot(self.start.y + self.end.y - other.start.y - other.end.y)
            * 0.5
    }

    /// 弦长与实际路径相近才算直摇，对很短的行程额外容忍几个像素的误差。
    fn straight(&self) -> bool {
        let allowance = if self.len < 32. { 4.5 } else { 1.5 };
        self.len >= 7. && self.duration <= 0.6 && self.path <= 1.27 * self.len + allowance
    }

    fn reverses(&self, older: &Self) -> bool {
        let dot = (self.end.x - self.start.x) * (older.end.x - older.start.x)
            + (self.end.y - self.start.y) * (older.end.y - older.start.y);
        dot <= -0.78 * self.len * older.len && self.start.t - older.end.t <= 60.
    }
}

/// 两次连续折返的平均中心和较长行程，单位为屏幕逻辑像素。
#[derive(Clone, Copy, Default)]
pub struct Center {
    pub x: f32,
    pub y: f32,
    pub length: f32,
}

#[derive(Default)]
pub struct Gesture {
    last: Option<Point>,
    start: Point,
    tip: Point,
    path: f64,
    area: f64,
    /// 确认折返前的试探移动不计入已完成行程。
    tip_path: f64,
    tip_area: f64,
    strokes: Vec<Stroke>,
    /// 反向摇动时追踪行程中点，停止折返 350 毫秒后失效。
    pub center: Option<(Center, f64)>,
}

impl Gesture {
    /// 暂停、切屏或拖动时丢弃未完成的手势。
    pub fn reset(&mut self) {
        self.last = None;
        self.center = None;
        self.strokes.clear();
    }

    /// 按坐标原始顺序更新行程，只有折返被确认时才返回动作。
    pub fn moved(&mut self, x: f32, y: f32, now: f64) -> Option<Clip> {
        let now = now * 1000.;
        let point = Point {
            x: x.into(),
            y: y.into(),
            t: now,
        };
        let Some(last) = self.last else {
            self.begin(point, point);
            return None;
        };
        let step = point.distance(last);
        if step > 150. && now - last.t > 70. {
            self.reset();
            self.begin(point, point);
            return None;
        }

        // 1. 过滤微小位移。尚无明确方向时，驻留时间不计入行程耗时。
        let len = self.tip.distance(self.start);
        if step < 2.5 {
            if len < 4. {
                self.start.t = now;
            }
            return None;
        }

        // 2. 相对整段的起点与最远端判断方向，不会将平滑转弯拆成许多短线段。
        self.last = Some(point);
        self.path += step;
        self.area += (last.x - self.start.x) * (point.y - self.start.y)
            - (last.y - self.start.y) * (point.x - self.start.x);
        let projection = (point.x - self.tip.x) * (self.tip.x - self.start.x)
            + (point.y - self.tip.y) * (self.tip.y - self.start.y);
        if len < 4. || projection >= 0. {
            self.tip = point;
            self.tip_path = self.path;
            self.tip_area = self.area;
            return None;
        }
        if -projection / len < 5_f64.max(0.1 * len) {
            return None;
        }

        // 3. 从折返点反向开始下一段。按新到旧保存，方便匹配最近的连续行程。
        if self.strokes.len() == 24 {
            self.strokes.pop();
        }
        self.strokes.insert(
            0,
            Stroke {
                start: self.start,
                end: self.tip,
                len,
                duration: ((self.tip.t - self.start.t) / 1000.).max(0.004),
                path: self.tip_path,
                area: self.tip_area,
            },
        );
        self.begin(self.tip, point);
        self.recognize(now)
    }

    fn begin(&mut self, start: Point, tip: Point) {
        self.last = Some(tip);
        self.start = start;
        self.tip = tip;
        self.path = start.distance(tip);
        self.tip_path = self.path;
        self.area = 0.;
        self.tip_area = 0.;
    }

    /// 先匹配原版重摇和轻摇，再用弧线识别连续快速转圈。
    fn recognize(&mut self, now: f64) -> Option<Clip> {
        self.center = None;
        if now - self.strokes[0].end.t >= 420. {
            return None;
        }
        let mut n = 0;
        for stroke in &self.strokes {
            if !stroke.straight() || n > 0 && !self.strokes[n - 1].reverses(stroke) {
                break;
            }
            n += 1;
        }
        let chain = &self.strokes[..n];
        if let [a, b, ..] = chain {
            let center = Center {
                x: ((a.start.x + a.end.x + b.start.x + b.end.x) * 0.25) as f32,
                y: ((a.start.y + a.end.y + b.start.y + b.end.y) * 0.25) as f32,
                length: a.len.max(b.len) as f32,
            };
            self.center = Some((center, now / 1000. + 0.35));
        }
        if n >= 4 && hard(&chain[..4]) {
            return Some(Clip::Spin);
        }
        if n >= 3 && self.soft(chain, now) {
            return Some(Clip::Purr);
        }
        if self.strokes.len() >= 4 && circle(&self.strokes[..4]) {
            return Some(Clip::Spin);
        }
        None
    }

    /// 轻摇必须连续、速度平稳。最近两段或正在折返的一段突然加速时等待重摇。
    fn soft(&self, chain: &[Stroke], now: f64) -> bool {
        let eligible = |s: &Stroke| now - s.start.t < 2600. && s.len <= 200. && s.duration >= 0.06;
        let n = chain.iter().take_while(|s| eligible(s)).count();
        if n < 3 || chain[n..].iter().any(eligible) {
            return false;
        }
        let (len, time) = totals(&chain[..n]);
        let (recent, recent_time) = totals(&chain[..2]);
        let speed = len / time;
        let current = self.tip.distance(self.start);
        let current_speed = current / ((self.tip.t - self.start.t) / 1000.).max(0.03);
        now - chain[n - 1].start.t >= 450.
            && time / n as f64 <= 0.36
            && (40.0..1100.0).contains(&speed)
            && recent / recent_time < 1100.
            && evenness(&chain[..3]) >= 0.3
            && chain[0].center_distance(&chain[2]) < 1.1 * len / n as f64
            && recent / recent_time <= 1.5 * (len - recent) / (time - recent_time)
            && !(current > 0.6 * chain[0].len && current_speed > 1.5 * 1.25 * speed)
    }
}

fn totals(chain: &[Stroke]) -> (f64, f64) {
    chain
        .iter()
        .fold((0., 0.), |(len, time), s| (len + s.len, time + s.duration))
}

fn evenness(chain: &[Stroke]) -> f64 {
    let (min, max) = chain.iter().fold((f64::INFINITY, 0_f64), |(min, max), s| {
        (min.min(s.len), max.max(s.len))
    });
    min / max
}

/// 原版重摇要求一秒内完成四段，且每段都达到最低速度。
fn hard(chain: &[Stroke]) -> bool {
    let (len, time) = totals(chain);
    time <= 1.
        && len / 4. >= 55.
        && len / time >= 1100.
        && chain.iter().all(|s| s.len / s.duration >= 420.)
        && evenness(chain) >= 0.25
}

/// 半圆的弧长与弦长比为 π/2，双倍面积与弦长平方比为 π/4。
/// 给手绘椭圆留出长短轴差异，仍要求四段同向、中心稳定，排除单次转弯和沿原路折返。
fn circle(arcs: &[Stroke]) -> bool {
    let (_, time) = totals(arcs);
    let path = arcs.iter().map(|s| s.path).sum::<f64>();
    if time > 1. || path / time < 1100. || evenness(arcs) < 0.7 {
        return false;
    }
    let mut sweep = 0.;
    for arc in arcs {
        if arc.len < 55.
            || arc.area * arcs[0].area <= 0.
            || arc.path / arc.duration < 420.
            || !(1.22..=2.0).contains(&(arc.path / arc.len))
            || arc.center_distance(&arcs[0]) > 0.25 * arc.len
        {
            return false;
        }
        sweep += arc.area / arc.len.powi(2);
    }
    (0.45..=1.1).contains(&(sweep.abs() / 4.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn first(hz: usize, x: f64, y: f64, frequency: f64) -> Option<(Clip, usize)> {
        let mut gesture = Gesture::default();
        (0..=2 * hz).find_map(|i| {
            let t = i as f64 / hz as f64;
            let (s, c) = (TAU * t * frequency).sin_cos();
            gesture
                .moved((1280. + c * x) as f32, (800. + s * y) as f32, t)
                .map(|clip| (clip, i))
        })
    }

    #[test]
    fn matches_upstream_reversal_timing() {
        for (hz, fast, soft) in [(60, 43, 49), (240, 169, 194)] {
            assert_eq!(first(hz, 120., 48., 3.), Some((Clip::Spin, fast)));
            assert_eq!(first(hz, 35., 0., 2.), Some((Clip::Purr, soft)));
        }
    }

    #[test]
    fn fast_circles_both_directions() {
        for hz in [60, 240] {
            for y in [-120., 120., 90., -90.] {
                let (clip, i) = first(hz, 120., y, 3.).unwrap();
                assert_eq!(clip, Clip::Spin);
                assert!(i >= hz * 2 / 3);
            }
        }
    }

    #[test]
    fn rejects_drift_slow_circles_and_retraced_arcs() {
        for hz in [60, 240] {
            assert_eq!(first(hz, 120., 120., 0.8), None);
            let mut gesture = Gesture::default();
            let mut semicircle = Gesture::default();
            for i in 0..2 * hz {
                let t = i as f64 / hz as f64;
                let (s, c) = (TAU * t * 3.).sin_cos();
                assert!(
                    semicircle
                        .moved((120. * c) as f32, (120. * s.abs()) as f32, t)
                        .is_none()
                );
                assert!(
                    gesture
                        .moved((500. * t) as f32, (100. * (8. * t).sin()) as f32, t)
                        .is_none()
                );
            }
            gesture.reset();
            assert!(gesture.moved(0., 0., 3.).is_none());
        }
    }
}
