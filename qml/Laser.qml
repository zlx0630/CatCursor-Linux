import QtQuick
import QtQuick.Window

// The red laser dot: its own tiny click-through window that follows the
// pointer exactly. Same concentric rings as the upstream Laser view
// (NSView on macOS / WinForms on Windows).
Window {
    id: root

    width: 48
    height: 48
    color: "transparent"
    flags: Qt.FramelessWindowHint | Qt.WindowTransparentForInput | Qt.WindowDoesNotAcceptFocus

    Canvas {
        anchors.fill: parent
        onVisibleChanged: if (visible) requestPaint()
        onPaint: {
            var g = getContext("2d")
            g.clearRect(0, 0, 48, 48)
            var cx = 24, cy = 24
            var grad = g.createRadialGradient(cx, cy, 0, cx, cy, 12)
            grad.addColorStop(0, "rgba(255,11,20,0.8)")
            grad.addColorStop(1, "rgba(255,11,20,0)")
            g.fillStyle = grad
            g.beginPath()
            g.arc(cx, cy, 12, 0, Math.PI * 2)
            g.fill()
            g.fillStyle = "#ffffff"
            g.beginPath()
            g.arc(cx, cy, 5, 0, Math.PI * 2)
            g.fill()
            g.fillStyle = "rgb(255,11,20)"
            g.beginPath()
            g.arc(cx, cy, 3.5, 0, Math.PI * 2)
            g.fill()
            g.fillStyle = "rgba(255,255,255,0.85)"
            g.beginPath()
            g.arc(cx, cy, 1, 0, Math.PI * 2)
            g.fill()
        }
        Component.onCompleted: requestPaint()
    }
}
