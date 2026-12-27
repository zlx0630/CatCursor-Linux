//! 锁屏只复用桌面的动作和光栅化模块，不链接桌面输入、托盘或通信代码。
pub mod chase;
pub mod cursor;
pub mod details;
pub mod easter;
pub mod gait;
pub mod gesture;
pub mod hunt;
pub mod interact;
pub mod layers;
pub mod motion;
pub mod paint;
pub mod pet;
pub mod rest;
pub mod rig;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

// C++ 端按这两种固定布局复制图片。桌面改变画布尺寸时须一并更新，禁止越界读取。
const _: () = assert!(paint::SIDE == 256 && cursor::SIDE == 48 && cursor::HOTSPOT == 24.);

/// 单次锁屏在当前输出上的动画状态。换屏、隐藏或解锁后立即丢弃。
pub struct Scene {
    cat: motion::Cat,
    dot: cursor::Cursor,
    renderer: paint::Renderer,
    /// 桌面设置中的猫咪缩放比例。
    scale: f32,
    /// 锁屏时沿用桌面配置的猫咪毛色。
    orange: bool,
    /// 上次提交给动作引擎的屏内坐标，静止时不重复触发追赶。
    target: (f32, f32),
    /// 上一帧的单调时间，单位秒。
    last: f64,
}

/// 两张预乘 RGBA 图片由场景持有，调用方在下一次推进或释放前复制。
#[repr(C)]
pub struct Frame {
    /// 小猫和黑点分别按屏内原点及实际指针热点定位。
    cat: *const u8,
    dot: *const u8,
    /// 小猫画布左上角相对屏幕的逻辑坐标。
    left: i32,
    top: i32,
    /// 仅控制动画计算频率，黑点位置由合成器独立更新。
    fps: u32,
}

/// 以本屏的鼠标位置创建独立场景。初始化失败时保留系统指针。
/// @param x 当前屏幕内的逻辑横坐标
/// @param y 当前屏幕内的逻辑纵坐标
/// @param scale 桌面小猫缩放倍率
/// @param dpr 画布像素倍率
/// @param orange 是否使用橘猫配色
/// @param xiaohei 是否使用青耳小黑配色
/// @return 归调用者独占的场景句柄，失败返回空指针
#[unsafe(no_mangle)]
pub extern "C" fn lock_cat_new(
    x: f32,
    y: f32,
    scale: f32,
    dpr: u32,
    orange: bool,
    xiaohei: bool,
) -> *mut Scene {
    if !(1..=2).contains(&dpr) || ![0.55, 0.65, 0.78, 1.16].contains(&scale) {
        return ptr::null_mut();
    }
    catch_unwind(|| {
        let mut cat = motion::Cat::new(x, y, scale);
        cat.set_lock_mode();
        cat.set_xiaohei(xiaohei);
        let mut dot = cursor::Cursor::new(dpr);
        dot.set_xiaohei(xiaohei);
        let mut renderer = paint::Renderer::new(dpr);
        renderer.set_xiaohei(xiaohei);
        Box::into_raw(Box::new(Scene {
            cat,
            dot,
            renderer,
            scale,
            orange,
            target: (x, y),
            last: 0.,
        }))
    })
    .unwrap_or(ptr::null_mut())
}

impl Scene {
    /// 复用桌面追赶、停步和绘制过程，两张图始终可以独立移动。
    /// @param target 本帧指针的屏内逻辑坐标
    /// @param size 屏幕的逻辑宽高
    /// @param now 自本场景创建起的单调秒数
    /// @return 两层位置、像素和下一帧速率
    fn advance(&mut self, target: (f32, f32), size: (f32, f32), now: f64) -> Frame {
        // 1. 合并高频移动，只有目标发生变化才唤醒小猫。
        let dt = (now - self.last).clamp(0.001, 0.1);
        self.last = now;
        if target != self.target {
            self.target = target;
            self.cat.moved(target.0, target.1, false, now);
            self.dot.moved(target.0.into(), target.1.into(), now);
        }

        // 2. 按桌面同一时间步推进动作，黑点不跟随猫咪的惯性位移。
        let pose = self.cat.advance(dt, now, size.0, size.1, self.scale, false);
        let (x, y) = self.cat.position(self.scale);
        self.renderer.opacity = self.cat.opacity;
        let cat = self.renderer.draw(
            &pose,
            self.scale.into(),
            self.orange,
            self.cat.layers.voice_time(),
            (x, y, size.0),
        );
        let changed = self.dot.update(
            dt as f32,
            self.orange,
            self.cat.stalking(),
            self.cat.affectionate(),
        );

        // 3. 静止后复用黑点纹理，允许待机动画降帧。
        Frame {
            cat: cat.data().as_ptr(),
            dot: if changed || now == 0. {
                self.dot.pixmap().data().as_ptr()
            } else {
                ptr::null()
            },
            left: x.round() as i32 - paint::ORIGIN.0,
            top: y.round() as i32 - paint::ORIGIN.1,
            fps: if self.dot.animating() {
                60
            } else {
                self.cat.fps(60, true)
            },
        }
    }
}

/// 生成锁屏画面。失败后调用方须销毁该场景并保留系统指针。
/// @param scene 本次锁屏创建的独占句柄
/// @param x 指针横坐标
/// @param y 指针纵坐标
/// @param width 屏幕逻辑宽度
/// @param height 屏幕逻辑高度
/// @param now 从零开始的单调秒数
/// @param out 用于接收本帧的调用方缓冲区
/// @return 是否生成有效帧
///
/// # Safety
/// scene 必须由 lock_cat_new 创建且未释放，out 必须指向独立可写的 Frame 空间。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lock_cat_step(
    scene: *mut Scene,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    now: f64,
    out: *mut Frame,
) -> bool {
    if scene.is_null() || out.is_null() {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| unsafe {
        out.write((*scene).advance((x, y), (width, height), now));
    }))
    .is_ok()
}

/// 释放本轮锁屏在当前屏幕上的全部动作状态。
/// @param scene 调用方移交的句柄，空指针无需处理
///
/// # Safety
/// 非空句柄必须来自 lock_cat_new，且只能释放一次。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lock_cat_free(scene: *mut Scene) {
    if !scene.is_null() {
        unsafe { drop(Box::from_raw(scene)) };
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    #[test]
    fn seated_cat_covers_both_eyes_then_peeks_and_lowers_its_paws_on_motion() {
        let scene = lock_cat_new(450., 350., 0.78, 1, false, false);
        assert!(!scene.is_null());
        let mut scene = unsafe { Box::from_raw(scene) };
        let cat = &mut scene.cat;
        let mut last_height = 0.;
        for step in 0..=560 {
            let now = step as f64 / 60.;
            if step == 540 {
                cat.moved(451., 350., false, now);
            }
            let pose = cat.advance(1. / 60., now, 1500., 900., 0.78, false);
            // 1. 屏幕上两只前爪到头部中心的高度差能区分落地、捂眼和单侧偷看。
            let [a, b] = [13, 18].map(|i| pose.joints[i].1 - pose.joints[4].1);
            match step {
                84 => assert!(a > 30. && b > 30.),
                150 | 320 | 539 => assert!(a.abs() < 4. && b.abs() < 4. && pose.face[0] < 0.1),
                225 => assert!(a > 10. && b.abs() < 4. && pose.face[0] > 0.5),
                235 => assert!(a > 10. && b.abs() < 4. && pose.face[0] < 0.15),
                465 => assert!(b > 10. && a.abs() < 4. && pose.face[0] > 0.5),
                // 2. 黑点仅移动一像素也要退出捂眼，第一帧保留惯性，随后双爪着地。
                540 => assert!(a.abs() < 10. && b.abs() < 10.),
                560 => assert!(a > 20. && b > 20.),
                _ => {}
            }
            if (90..=140).contains(&step) {
                assert!((a - last_height).abs() < 7.);
            }
            last_height = a;
        }
    }

    #[test]
    fn covering_after_an_upward_chase_faces_forward_and_clears_the_dot() {
        let mut cat = motion::Cat::new(700., 640., 0.78);
        cat.set_lock_mode();
        // 从向上跑的背影转回正面时，沿用刹停后的可见方向，不能把爪子转到背后。
        for step in 0..=150 {
            let time = step as f64 / 30.;
            if (30..=60).contains(&step) {
                cat.moved(700., 640. - (step - 30) as f32 * 12., false, time);
            }
            let pose = cat.advance(1. / 30., time, 1500., 900., 0.78, false);
            if step == 150 {
                let head = pose.joints[4];
                let (x, y) = cat.position(0.78);
                assert!((x - 700.).hypot(y - 280.) > 24.);
                for i in [13, 18] {
                    let paw = pose.joints[i];
                    assert!(paw.2 - head.2 > 15. && (paw.1 - head.1).abs() < 4.);
                }
            }
        }
    }

    #[test]
    fn chase_runs_after_the_pointer_stops() {
        let scene = lock_cat_new(180., 250., 0.55, 1, false, false);
        assert!(!scene.is_null());
        // 1. 让小猫在原处站稳，随后快速把黑点移到右侧。
        let mut scene = unsafe { Box::from_raw(scene) };
        let mut pos = Vec::new();
        let size = (1500., 900.);
        for step in 0..240 {
            let x = 180. + (step as f32 - 60.).clamp(0., 20.) * 30.;
            let frame = scene.advance((x, 250.), size, step as f64 / 60.);
            if step == 0 {
                assert!(!frame.dot.is_null());
            }
            assert!(!frame.cat.is_null());
            pos.push(frame.left + paint::ORIGIN.0);
        }
        // 2. 停下时两者仍有距离，停止接收移动后小猫继续追近。
        assert!(pos[80] < 780);
        assert!(pos[85] > pos[80] && pos[81] > pos[80]);
        assert!((pos[210] - 780).abs() < 100);
    }

    #[test]
    fn lock_scene_supports_xiaohei_coat_and_medium_small_scale() {
        let plain_ptr = lock_cat_new(300., 260., 0.65, 1, false, false);
        let xiaohei_ptr = lock_cat_new(300., 260., 0.65, 1, false, true);
        assert!(!plain_ptr.is_null() && !xiaohei_ptr.is_null());
        let mut plain = unsafe { Box::from_raw(plain_ptr) };
        let mut xiaohei = unsafe { Box::from_raw(xiaohei_ptr) };
        let p_frame = plain.advance((300., 260.), (1200., 800.), 0.);
        let x_frame = xiaohei.advance((300., 260.), (1200., 800.), 0.);
        let len = (paint::SIDE * paint::SIDE * 4) as usize;
        let p_bytes = unsafe { std::slice::from_raw_parts(p_frame.cat, len) };
        let x_bytes = unsafe { std::slice::from_raw_parts(x_frame.cat, len) };
        assert_ne!(
            p_bytes, x_bytes,
            "lock screen xiaohei scene should visually differ from black coat"
        );
    }

    #[test]
    fn invalid_renderer_cannot_replace_the_pointer() {
        assert!(lock_cat_new(10., 10., 0.55, 0, false, false).is_null());
        assert!(lock_cat_new(10., 10., f32::NAN, 1, false, false).is_null());
        unsafe {
            assert!(!lock_cat_step(
                ptr::null_mut(),
                0.,
                0.,
                0.,
                0.,
                0.,
                ptr::null_mut()
            ));
            lock_cat_free(ptr::null_mut());
        }
    }
}
