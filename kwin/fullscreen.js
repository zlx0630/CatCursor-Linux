var bus = __BUS__, name = "catcursor-fullscreen";
var currentWin = null, lastFs = null, dead = false;
var ackTimer = new QTimer();
ackTimer.singleShot = true;
ackTimer.interval = 5000;
function cleanup() {
  if (dead) return;
  dead = true;
  ackTimer.stop();
  try { workspace.windowActivated.disconnect(bind); } catch (_) {}
  if (workspace.windowRemoved) {
    try { workspace.windowRemoved.disconnect(onRemoved); } catch (_) {}
  }
  if (currentWin && currentWin.fullScreenChanged) {
    try { currentWin.fullScreenChanged.disconnect(report); } catch (_) {}
  }
  callDBus("org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting", "unloadScript", name);
}
ackTimer.timeout.connect(cleanup);
function report() {
  if (dead) return;
  var fs = !!(workspace.activeWindow && workspace.activeWindow.fullScreen);
  if (fs === lastFs) return;
  lastFs = fs;
  ackTimer.restart();
  callDBus(bus, "/Pointer", "org.catcursor.Pointer", "Fullscreen", fs, function () {
    ackTimer.stop();
  });
}
function bind(win) {
  if (dead) return;
  if (currentWin && currentWin.fullScreenChanged) {
    try { currentWin.fullScreenChanged.disconnect(report); } catch (_) {}
  }
  currentWin = win || null;
  if (currentWin && currentWin.fullScreenChanged) {
    currentWin.fullScreenChanged.connect(report);
  }
  report();
}
function onRemoved(w) {
  if (w === currentWin) bind(workspace.activeWindow);
}
workspace.windowActivated.connect(bind);
if (workspace.windowRemoved) {
  workspace.windowRemoved.connect(onRemoved);
}
bind(workspace.activeWindow);
