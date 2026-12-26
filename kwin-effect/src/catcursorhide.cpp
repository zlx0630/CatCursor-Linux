// SPDX-License-Identifier: MIT
#include "catcursorhide.h"

#include "effect/effecthandler.h"

#include <QDateTime>
#include <QDir>
#include <QFileInfo>
#include <QLoggingCategory>

Q_LOGGING_CATEGORY(lcCatCursorHide, "kwin.effect.catcursor-hide", QtInfoMsg)

namespace KWin
{

// How old the heartbeat file may be before we consider CatCursor gone.
static constexpr qint64 kFreshMs = 2000;

CatCursorHideEffect::CatCursorHideEffect()
{
    m_flagPath = qEnvironmentVariable("XDG_RUNTIME_DIR", QDir::tempPath())
        + QLatin1String("/catcursor-hide-cursor");
    m_timer.setInterval(100);
    connect(&m_timer, &QTimer::timeout, this, &CatCursorHideEffect::poll);
    m_timer.start();
    poll();
}

CatCursorHideEffect::~CatCursorHideEffect()
{
    if (m_hidden) {
        effects->showCursor();
        m_hidden = false;
    }
}

bool CatCursorHideEffect::isActive() const
{
    return false;
}

void CatCursorHideEffect::reconfigure(ReconfigureFlags flags)
{
    Q_UNUSED(flags)
}

void CatCursorHideEffect::poll()
{
    const QFileInfo info(m_flagPath);
    const bool fresh = info.exists()
        && QDateTime::currentMSecsSinceEpoch() - info.lastModified().toMSecsSinceEpoch() < kFreshMs;
    if (fresh == m_hidden) {
        return;
    }
    if (fresh) {
        effects->hideCursor();
        m_hidden = true;
        qCInfo(lcCatCursorHide) << "cursor hidden (CatCursor is running)";
    } else {
        effects->showCursor();
        m_hidden = false;
        qCInfo(lcCatCursorHide) << "cursor shown (CatCursor is not running)";
    }
}

} // namespace KWin
