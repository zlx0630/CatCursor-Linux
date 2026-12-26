// 仅导出原版的局部姿态。脚掌落点、视线、惯性和关节由 Rust 在每帧合成后求解。
const fs = require('node:fs');
const path = require('node:path');
require('../web/cat.js');

/**
 * 前十六项与 Clip 对应，最后两项保留侧身挥爪，用于随朝向连续插值
 */
const names = ['idle','walk','run','sit','lieDown','sleep','wake','pawLeft','pawRight',
               'pawBoth','stretch','roll','spinFall','purr360','loading','meow','pawLeft','pawRight'];
const data = [];

/**
 * 将指定动作的采样写入资源，保留循环接缝及非循环动作末帧。
 * 挥爪时先撤销支撑腿的反向旋转，在运行时按实际朝向重新对齐。
 */
function exportClip(name, side) {
    // 1. 走跑周期是原版 72 段触地判定的整数倍，拍击采样须包含 0.4 的命中帧。
    const clip = CatClips.clips[name];
    const count = {walk:288,run:288,pawLeft:100,pawRight:100,pawBoth:100,
        spinFall:900,purr360:600,wake:400}[name] || Math.ceil(clip.duration * 120);
    data.push(count, clip.duration);
    for (let i = 0; i <= count; i++) {
        const t = clip.loop && i === count ? 0 : i / count;
        const yaw = {pawLeft: Math.PI / 4, pawRight: -Math.PI / 4}[name] || 0;
        const p = name === 'stretch' ? CatClips.stretchAt(t, 17 * 1.45) : clip.pose(t, side ? Math.PI : yaw);
        const legs = [p.legFL,p.legFR,p.legBL,p.legBR];
        if (name === 'pawLeft' || name === 'pawRight') {
            const s = Math.sin(p.root.yaw), c = Math.cos(p.root.yaw);
            for (const leg of legs) {
                if (leg === (name === 'pawLeft' ? p.legFL : p.legFR)) continue;
                [leg.x,leg.z] = [leg.x*c+leg.z*s,leg.z*c-leg.x*s];
            }
        }
        // 2. 写入与 Frame 一致的局部位置、角度、弯曲程度和特效参数。
        const xyz = v => [v.x,v.y,v.z];
        const channels = [
            ...xyz(p.root),p.root.yaw,p.root.pitch,p.root.roll,p.root.pivotY,p.root.squash,
            ...xyz(p.pelvis),p.pelvis.roll,...xyz(p.chest),p.chest.roll,
            ...xyz(p.head),p.head.yaw,p.head.pitch,p.head.roll,
            p.earL.pitch,p.earL.splay,p.earR.pitch,p.earR.splay,
            ...legs.flatMap(xyz),...legs.map(v=>v.curl),
            p.tail.lift,p.tail.side,p.tail.curlUp,p.tail.curlSide,p.tail.wave,p.tail.phase,p.tail.ground,
            p.eyes.open,p.eyes.happy,p.eyes.dizzy,p.eyes.lookX,p.eyes.lookY,
            p.fx.zzz,p.fx.hearts,p.fx.stars,p.fx.impactL,p.fx.impactR,p.mouth.open,p.spinner.alpha,
            p.fx.meow,p.eyes.phase,p.fx.phase,p.fx.purr,p.shadow.alpha,p.shadow.scale,p.spinner.phase,p.fx.loud,
        ];
        if (channels.length !== 69 || !channels.every(Number.isFinite)) throw Error('动作数据无效 ' + name);
        data.push(...channels);
    }
}
names.forEach((name,i) => exportClip(name, i >= 16));
const buf = Buffer.alloc(data.length * 4);
data.forEach((v,i) => buf.writeFloatLE(v,i*4));
fs.writeFileSync(path.join(__dirname,'../assets/cat.rig'),buf);
