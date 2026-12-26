// SPDX-License-Identifier: MIT
#include "catcursorhide.h"

#include "cursor.h"
#include "cursorsource.h"
#include "effect/effecthandler.h"

#include <QDateTime>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDir>
#include <QFileInfo>
#include <QLoggingCategory>

Q_LOGGING_CATEGORY(lcCatCursorHide, "kwin.effect.catcursor-hide", QtInfoMsg)

namespace KWin
{

// How old the heartbeat file may be before we consider CatCursor gone.
static constexpr qint64 kFreshMs = 2000;
// Position heartbeat so an already-loaded effect still hands the app its
// initial pointer position without waiting for the first mouse move.
static constexpr qint64 kPosHeartbeatMs = 500;

static QString cursorShapeName(Cursor *mouse)
{
    if (!mouse) {
        return QStringLiteral("default");
    }
    if (const auto *shapeSource = qobject_cast<const ShapeCursorSource *>(mouse->source())) {
        const QByteArray name = shapeSource->shape();
        if (!name.isEmpty()) {
            return QString::fromLatin1(name);
        }
    }
    return QStringLiteral("default");
}

CatCursorHideEffect::CatCursorHideEffect()
{
    m_flagPath = qEnvironmentVariable("XDG_RUNTIME_DIR", QDir::tempPath())
        + QLatin1String("/catcursor-hide-cursor");
    m_timer.setInterval(100);
    connect(&m_timer, &QTimer::timeout, this, &CatCursorHideEffect::poll);
    m_timer.start();
    poll();

    Cursor *mouse = Cursors::self()->mouse();
    qCInfo(lcCatCursorHide) << "effect loaded (cursor hide + pointer position/shape stream)";
    if (mouse) {
        // Event-driven position stream: fires the moment KWin moves the cursor.
        connect(mouse, &Cursor::posChanged, this, [this](const QPointF &pos) {
            sendPos(pos);
        });
        connect(mouse, &Cursor::cursorChanged, this, [this, mouse]() {
            const QString shape = cursorShapeName(mouse);
            if (shape != m_lastSentShape) {
                sendShape(shape);
            }
        });
        sendPos(mouse->pos());
        sendShape(cursorShapeName(mouse));
    }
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

void CatCursorHideEffect::sendPos(const QPointF &pos)
{
    m_lastSentPos = pos;
    m_lastSendMs = QDateTime::currentMSecsSinceEpoch();
    QDBusMessage sig = QDBusMessage::createSignal(QStringLiteral("/catcursor"),
                                                  QStringLiteral("org.catcursor.PointerBridge"),
                                                  QStringLiteral("Pos"));
    sig << pos.x() << pos.y();
    if (!QDBusConnection::sessionBus().send(sig)) {
        static bool warned = false;
        if (!warned) {
            warned = true;
            qCInfo(lcCatCursorHide) << "cannot send pointer position on session bus";
        }
    }
}

void CatCursorHideEffect::sendShape(const QString &shape)
{
    m_lastSentShape = shape;
    QDBusMessage sig = QDBusMessage::createSignal(QStringLiteral("/catcursor"),
                                                  QStringLiteral("org.catcursor.PointerBridge"),
                                                  QStringLiteral("Shape"));
    sig << shape;
    QDBusConnection::sessionBus().send(sig);
}

void CatCursorHideEffect::poll()
{
    const QFileInfo info(m_flagPath);
    const bool fresh = info.exists()
        && QDateTime::currentMSecsSinceEpoch() - info.lastModified().toMSecsSinceEpoch() < kFreshMs;
    if (fresh != m_hidden) {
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

    if (Cursor *mouse = Cursors::self()->mouse()) {
        const QPointF p = mouse->pos();
        const QString shape = cursorShapeName(mouse);
        const qint64 now = QDateTime::currentMSecsSinceEpoch();
        const bool heartbeat = now - m_lastSendMs >= kPosHeartbeatMs;
        if (p != m_lastSentPos || heartbeat) {
            sendPos(p);
        }
        if (shape != m_lastSentShape || heartbeat) {
            sendShape(shape);
        }
    }
}

} // namespace KWin
