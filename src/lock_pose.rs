//! 锁屏时猫咪等黑点停稳再捂眼，沿用坐姿的呼吸、尾巴和四肢关节求解。
use crate::rig::{Frame, Point, smooth};

/// 让猫咪先坐稳、收下巴，再轮流挪开一只爪子偷看。
/// @param frame 尚未求解关节的坐姿，动作随原有起跑过渡自然退出
/// @param idle 最近一次移动后累计的静止秒数
/// @param yaw 追赶和刹停转身后的实际显示朝向，单位弧度
pub(super) fn cover_eyes(frame: &mut Frame, idle: f32, yaw: f32) {
    let time = idle - 1.5;
    if time <= 0. {
        return;
    }

    // 1. 两次偷看之间停一会儿，左右换爪。先松爪再眨眼，闭眼后才重新盖好。
    let cycle = (time - 1.9).max(0.) % 8.7;
    let (side, t) = if cycle < 4. {
        (1., cycle)
    } else {
        (-1., cycle - 4.)
    };
    let peek = smooth(t / 0.24) * (1. - smooth((t - 0.83) / 0.24));
    let blink = smooth((t - 0.46) / 0.07) * (1. - smooth((t - 0.53) / 0.10));
    let eye = smooth((t - 0.12) / 0.13) * (1. - blink) * (1. - smooth((t - 0.73) / 0.12));
    frame.face[0] += (0.86 * eye - frame.face[0]) * smooth((time - 0.23) / 0.17);

    // 2. 坐直时把重心移到后腿，再让下巴贴近爪尖。轻微侧倾和呼吸会带动两爪一起动。
    let settle = smooth(time / 0.45);
    let nod = smooth((time - 0.12) / 0.42);
    let lean = side * peek;
    let breath = (time * 2.4).sin();
    frame.yaw -= yaw * settle;
    frame.chest.2 -= 2.3 * settle;
    frame.chest.1 += (1.8 + 0.5 * breath) * settle;
    frame.head = frame
        .head
        .mix(Point(1.2 * lean, 51. + 0.8 * breath + 1.3 * peek, 10.), nod);
    frame.angles = frame.angles.mix(
        Point(0.035 * lean, -0.19 - 0.035 * peek, -0.105 * lean),
        nod,
    );

    // 3. 双爪略错开，先向外绕过下巴再收向眼睛，肘部由原骨架按肩爪距离弯曲。
    let face = frame.chest.mix(frame.head, 0.85);
    for i in 0..2 {
        let sign = if i == 0 { 1. } else { -1. };
        let open = if sign == side { peek } else { 0. };
        let lift = smooth((time - 0.10 - i as f32 * 0.065) / 0.42);
        let arc = 4. * lift * (1. - lift);
        let target = Point(
            face.0 + 0.9 * lean + sign * (8.3 + 4. * open),
            face.1 + 2.8 + 0.7 * peek - 15. * open - sign * lean,
            face.2 + 19. + 2. * open,
        );
        frame.paws[i] = frame.paws[i]
            .mix(target, lift)
            .along(Point(5. * sign, 0., 10.), arc);
        frame.curl[i] += (0.13 - frame.curl[i]) * lift;
        frame.ears[2 * i] += 0.12 * nod - 0.23 * open;
    }
}
