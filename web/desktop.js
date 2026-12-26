'use strict';
// Linux adaptation of the upstream desktop.js (CatCursor, MIT).
// Same control logic, with two changes:
//  - the WebEngineView is a small window that follows the cat instead of
//    covering the whole output, so every canvas position is reported relative
//    to the current viewport and the world size comes from native code;
//  - the red laser dot moved to a native QML layer (a Wayland client cannot
//    hide the hardware pointer, and the dot must stay exactly on the pointer).
const canvas = document.querySelector('canvas');
const ctx = canvas.getContext('2d');
const ratio = devicePixelRatio;
canvas.width = canvas.height = 300 * ratio;
ctx.scale(ratio, ratio);

let cat, last, lastMove, frame, reported;
let frameCount = 0, started = 0, worst = 0, drawMs = 0;
let limited = false, nextDraw = 0, asleep = false;
let WORLD_W = 0, WORLD_H = 0;
let viewX = -1, viewY = -1;

function setWorld(w, h) {
    WORLD_W = w;
    WORLD_H = h;
    if (cat) cat.setBounds(w, h);
}
window.setWorld = setWorld;

function setLowPower(enabled) {
    limited = enabled;
    nextDraw = frameCount = started = worst = 0;
}

// The native window is a fixed square (min(700, output)) that follows the cat;
// its top-left corner is reported whenever it has to move. Everything else is
// drawn relative to that corner.
function viewSize() {
    return Math.min(700, WORLD_W, WORLD_H);
}
function reportView(rects) {
    const pad = 60;
    const vs = viewSize();
    let x0 = 1e9, y0 = 1e9;
    for (const r of rects) {
        x0 = Math.min(x0, r[0] - pad);
        y0 = Math.min(y0, r[1] - pad);
    }
    const vx = Math.max(0, Math.min(WORLD_W - vs, Math.floor(x0)));
    const vy = Math.max(0, Math.min(WORLD_H - vs, Math.floor(y0)));
    if (vx !== viewX || vy !== viewY) {
        viewX = vx;
        viewY = vy;
        post('view ' + vx + ' ' + vy);
    }
}

function tick(now) {
    // The low-power toggle caps at 60 fps; a sleeping cat (eyes shut, Zzz
    // showing) only breathes, so it is drawn at 12 fps to keep the CPU quiet.
    const interval = limited ? 1000 / 60 : asleep ? 1000 / 12 : 0;
    if (interval) {
        if (now + 2 < nextDraw) {
            frame = requestAnimationFrame(tick);
            return;
        }
        if (!nextDraw || now - nextDraw > interval) nextDraw = now;
        nextDraw += interval;
    } else {
        nextDraw = 0;
    }
    if (!started) started = now;
    if (now > started + 500) {
        frameCount++;
        worst = Math.max(worst, now - last);
        if (now > started + 3500) {
            post("fps " + (1000 * frameCount / (now - started - 500)).toFixed(1) + " worstMs " + worst.toFixed(1) +
                 " drawMs " + (drawMs / Math.max(1, frameCount)).toFixed(2));
            started = frameCount = worst = drawMs = 0;
        }
    }
    const t0 = performance.now();
    const dt = Math.min(.05, Math.max(.001, (now - last) / 1000));
    last = now;
    const p = cat.update(dt, now);
    asleep = p.pose.fx.zzz > 0.05 && p.pose.eyes.open < 0.05 && !held;
    // Keep the original world coordinates for the rig, but repaint only the cat.
    const x = Math.round(p.x) - 150, y = Math.round(p.y) - 190;
    const rects = [[x, y, 300, 300]];
    if (yarn && !ballCanvas.hidden)
        rects.push([Math.round(yarn.b.x) - 150, Math.round(yarn.b.z * sin) - 150, 300, 300]);
    reportView(rects);
    canvas.style.transform = 'translate3d(' + (x - viewX) + 'px,' + (y - viewY) + 'px,0)';
    ctx.clearRect(0, 0, 300, 300);
    ctx.save();
    ctx.translate(-x, -y);
    CatRig.draw(ctx, p.pose, { x: p.x, y: p.y, scale: p.scale, view: [0, 0, WORLD_W, WORLD_H] });
    ctx.restore();
    drawYarn(p, dt, now);
    drawMs += performance.now() - t0;
    if (!reported) {
        reported = true;
        post('drawn');
    }
    frame = requestAnimationFrame(tick);
}

function input(x, y, coat, scale, action, dx, dy) {
    const now = performance.now();
    CatRig.coat = coat;
    if (!cat) {
        cat = CatController.create({ x, y, scale });
        cat.setBounds(WORLD_W || innerWidth, WORLD_H || innerHeight);
        last = now - 16;
        frame = requestAnimationFrame(tick);
    }
    cat.setScale(scale);
    if (!lastMove || x !== lastMove.x || y !== lastMove.y) {
        cat.pointerMove(x, y, now);
        lastMove = { x, y };
    }
    if (action === 'drag' && !held) beginYarn(x, y, scale);
    if (action === 'drop' && held) releaseYarn(now);
    if (action === 'drag' || action === 'drop') return;
    if (action === 'scroll') cat.scroll(dx, dy, now);
    else if (action) cat.press(action, x, y, now);
}

function stopCat() {
    nextDraw = frameCount = started = worst = 0;
    cancelAnimationFrame(frame);
    frame = null;
    held = false;
    yarn = cat = lastMove = null;
    ballCanvas.hidden = true;
    viewX = viewY = -1;
    ctx.clearRect(0, 0, 300, 300);
}

window.onerror = message => post(String(message));
post('ready');

// Separate layer lets the released ball travel independently of the cat.
const ballCanvas = canvas.cloneNode();
document.body.append(ballCanvas);
const brush = ballCanvas.getContext('2d');
brush.scale(ratio, ratio);
const sin = Math.sin(CatRig.ELEVATION), cos = Math.cos(CatRig.ELEVATION);
let yarn, held = false, released, gripTime, grabbed;

function beginYarn(x, y, scale) {
    yarn = createYarn();
    yarn.bounds(0, WORLD_W, 0, WORLD_H, scale, true);
    const b = yarn.b;
    b.x = x;
    b.z = (y + b.r * cos) / sin;
    for (const [i, t] of b.tail.entries()) {
        t.x = x + i * b.r * .2;
        t.z = b.z + Math.sin(i * .62) * b.r * .42;
    }
    held = true;
    gripTime = 0;
    grabbed = cat.grab({ height: b.r * 1.45 / scale, dy: b.r * cos });
}

function releaseYarn(now) {
    cat.drop();
    held = false;
    released = now;
    const b = yarn.b;
    const speed = Math.hypot(b.vx, b.vz);
    const factor = speed < 60 ? 0 : Math.min(1, 1100 / speed);
    b.vx *= factor;
    b.vz *= factor;
}

function drawYarn(p, dt, now) {
    if (!yarn) return;
    const b = yarn.b;
    if (held) {
        if (!grabbed) grabbed = cat.grab({ height: b.r * 1.45 / p.scale, dy: b.r * cos });
        gripTime += dt;
        const g = p.grip?.g || 0, angle = p.pose.root.yaw;
        const x = p.hotspot.x, y = p.hotspot.y + b.r * cos;
        const tx = x + g * ((p.grip?.x || 0) + Math.sin(angle) * b.r * .85 - x);
        const ty = y + g * ((p.grip?.y || 0) + Math.cos(angle) * b.r * .85 * sin - y);
        const blend = Math.max(1 - Math.exp(-dt / .035), Math.min(1, gripTime / .3));
        yarn.carry(b.x + (tx - b.x) * blend, b.z + (ty / sin - b.z) * blend, dt);
    } else if (now - released >= 900) {
        ballCanvas.hidden = true;
        yarn = null;
        return;
    }
    yarn.step(dt, held);
    const x = Math.round(b.x) - 150, y = Math.round(b.z * sin) - 150;
    ballCanvas.hidden = false;
    ballCanvas.style.opacity = held ? 1 : Math.min(1, (900 - now + released) / 500);
    ballCanvas.style.transform = 'translate3d(' + (x - viewX) + 'px,' + (y - viewY) + 'px,0)';
    brush.clearRect(0, 0, 300, 300);
    brush.save();
    brush.translate(-x, -y);
    yarn.draw(brush);
    brush.restore();
}
