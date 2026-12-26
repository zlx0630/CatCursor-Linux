// KWin effect: hide the hardware cursor while CatCursor (the desktop cat) is
// showing its own laser dot, give it back as soon as CatCursor pauses, exits
// or crashes, and stream pointer coordinates event-driven (no polling) so the
// red dot tracks the hand as tightly as the hardware cursor does.
//
// Hiding protocol: CatCursor touches $XDG_RUNTIME_DIR/catcursor-hide-cursor
// about twice a second while it wants the system cursor hidden. The effect
// only hides while that file is fresh (< 2 s), so a crashed CatCursor restores
// the cursor by itself.
//
// Position protocol: wherever the KWin cursor moves (Cursor::posChanged), a
// D-Bus signal /catcursor org.catcursor.PointerBridge.Pos (double x, double y,
// logical global coordinates) is emitted; a 500 ms heartbeat repeats the
// current position so a freshly started app gets its initial position at once.
//
// SPDX-License-Identifier: MIT
#pragma once

#include <effect/effect.h>

#include <QPointF>
#include <QTimer>

namespace KWin
{

class CatCursorHideEffect : public Effect
{
    Q_OBJECT
public:
    CatCursorHideEffect();
    ~CatCursorHideEffect() override;

    void reconfigure(ReconfigureFlags flags) override;
    bool isActive() const override;

private:
    void poll();
    void sendPos(const QPointF &pos);
    void sendShape(const QString &shape);

    QString m_flagPath;
    QTimer m_timer;
    bool m_hidden = false;
    QPointF m_lastSentPos = QPointF(-1e9, -1e9);
    QString m_lastSentShape;
    qint64 m_lastSendMs = 0;
};

} // namespace KWin
