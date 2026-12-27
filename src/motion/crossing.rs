//! 跨屏复用追逐中的骨架、脚步和动作时钟，只换算屏幕坐标。
use super::{Cat, Hunt};

impl Cat {
    /// 平移与当前姿势有关的位置，防止跨屏误触发抚摸、摇晃或点击后瞬移。
    /// @param dx 原屏相对新屏的水平偏移，单位为逻辑像素
    /// @param dy 原屏相对新屏的垂直偏移，单位为逻辑像素
    pub fn rebase(&mut self, dx: f32, dy: f32) {
        // 1. 同步上帧头部位置及各动作参照点，保持全局位置连续。
        self.chase.rebase(dx, dy);
        for point in [
            &mut self.last_head,
            &mut self.target,
            &mut self.anchor,
            &mut self.click_anchor,
        ] {
            point.0 += dx;
            point.1 += dy;
        }
        self.center.x += dx;
        self.center.y += dy;
        for (px, py, _, _, _) in &mut self.paw_trail {
            *px += dx;
            *py += dy;
        }
        if let Some((lx, ly)) = &mut self.last_print_pos {
            *lx += dx;
            *ly += dy;
        }

        // 2. 结束旧屏的固定扑点，按当前已收起的留白接续追逐。
        let keep = 1. - self.hunt.approach();
        self.clearance.0 *= keep;
        self.clearance.1 *= keep;
        self.hunt = Hunt::default();
        self.gesture.reset();
        self.play = Default::default();
    }
}
