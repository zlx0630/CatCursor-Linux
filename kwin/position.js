var bus = __BUS__, name = "catcursor-pointer";
var last = "", lastSend = 0, lastAck = Date.now();
var timer = new QTimer();
timer.interval = 16;
timer.timeout.connect(function () {
  var now = Date.now();
  if (now - lastAck > 5000) {
    timer.stop();
    callDBus("org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting", "unloadScript", name);
    return;
  }
  var p = workspace.cursorPos;
  var k = Math.round(p.x) + "," + Math.round(p.y);
  if (k === last && now - lastSend < 1000) return;
  last = k;
  lastSend = now;
  callDBus(bus, "/Pointer", "org.catcursor.Pointer", "Pos", Math.round(p.x), Math.round(p.y),
           function () { lastAck = Date.now(); });
});
timer.start();
