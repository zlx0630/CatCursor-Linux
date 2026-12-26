// KWin effect: hide the hardware cursor while CatCursor (the desktop cat) is
// showing its own laser dot, and give it back as soon as CatCursor pauses,
// exits or crashes.
//
// Protocol: CatCursor touches $XDG_RUNTIME_DIR/catcursor-hide-cursor about
// twice a second while it wants the system cursor hidden. The effect only
// hides while that file is fresh (< 2 s), so a crashed CatCursor restores the
// cursor by itself.
//
// SPDX-License-Identifier: MIT
#pragma once

#include <effect/effect.h>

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

    QString m_flagPath;
    QTimer m_timer;
    bool m_hidden = false;
};

} // namespace KWin
