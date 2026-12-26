#include "overlay.h"

#include <QDebug>
#include <QGuiApplication>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QRegion>

#ifdef HAVE_LAYERSHELL
#include <LayerShellQt/Window>
#endif

// Wayland: QWindow::mask is the input region, and an empty mask means "no
// mask" (= everything clickable), so "nothing clickable" is a 1x1 region
// outside the surface, which the compositor clips to empty.
static void applyClickThrough(QWindow *window)
{
    if (QGuiApplication::platformName() == QLatin1String("wayland"))
        window->setMask(QRegion(-16, -16, 1, 1));
}

Overlay::Overlay(QScreen *screen, const QUrl &pageUrl, bool layerShell, QObject *parent)
    : QObject(parent)
    , screen_(screen)
    , layerShell_(layerShell)
{
    const QSize screenSize = screen->geometry().size();
    viewSize_ = qMin(700, qMin(screenSize.width(), screenSize.height()));

    bridge_ = new Bridge(this);

    auto *engine = new QQmlEngine(this);
    auto *component = new QQmlComponent(engine, QUrl(QStringLiteral("qrc:/qml/Overlay.qml")), this);
    if (component->isError()) {
        qWarning().noquote() << "catcursor: overlay component:" << component->errorString();
        return;
    }
    window_ = qobject_cast<QQuickWindow *>(component->createWithInitialProperties({
        {QStringLiteral("pageUrl"), pageUrl},
    }));
    if (!window_) {
        qWarning().noquote() << "catcursor: cannot create overlay window:" << component->errorString();
        return;
    }

    // The QML WebChannel only accepts QML items in registeredObjects, so the
    // C++ bridge object is registered explicitly on the channel.
    if (QObject *channel = window_->findChild<QObject *>(QStringLiteral("channel"))) {
        const bool ok = QMetaObject::invokeMethod(channel, "registerObject",
                                                  Q_ARG(QString, QStringLiteral("bridge")),
                                                  Q_ARG(QObject *, bridge_));
        if (!ok)
            qWarning("catcursor: cannot register bridge on web channel");
    } else {
        qWarning("catcursor: web channel missing");
    }

    window_->setFlags(Qt::FramelessWindowHint | Qt::WindowTransparentForInput | Qt::WindowDoesNotAcceptFocus);
    window_->setTitle(QStringLiteral("catcursor"));
    window_->resize(viewSize_, viewSize_);

#ifdef HAVE_LAYERSHELL
    if (layerShell_) {
        if (auto *ls = LayerShellQt::Window::get(window_)) {
            ls->setScope(QStringLiteral("catcursor"));
            ls->setAnchors(LayerShellQt::Window::Anchors(LayerShellQt::Window::AnchorTop
                                                         | LayerShellQt::Window::AnchorLeft));
            // -1: KWin places layer surfaces of the Overlay layer relative to
            // the *work area* (output minus panel struts) when the exclusive
            // zone is >= 0, which shifted every window by the panel height
            // (e.g. 6,43 on this desktop). -1 means "ignore exclusive zones":
            // margins are then relative to the output's top-left corner.
            ls->setExclusiveZone(-1);
            ls->setLayer(LayerShellQt::Window::LayerOverlay);
            ls->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
            ls->setActivateOnShow(false);
            ls->setScreen(screen_);
            ls->setMargins(QMargins(0, 0, 0, 0));
        }
    }
#endif
    if (!layerShell_) {
        window_->setScreen(screen_);
        window_->setPosition(screen_->geometry().topLeft());
    }
    applyClickThrough(window_);
    connect(window_, &QWindow::visibleChanged, this, [this](bool visible) {
        if (visible && window_)
            applyClickThrough(window_);
    });

    connect(bridge_, &Bridge::ready, this, [this] {
        ready_ = true;
        qInfo("catcursor: overlay %p page ready", static_cast<void *>(window_));
        emit ready();
    });
    connect(bridge_, &Bridge::drawn, this, [this] {
        qInfo("catcursor: overlay %p first frame drawn", static_cast<void *>(window_));
    });
    connect(bridge_, &Bridge::fps, this, [this](const QString &t) {
        if (qEnvironmentVariableIsSet("CATCURSOR_DEBUG"))
            qInfo().noquote() << "catcursor: page fps" << t;
        emit fps(t);
    });
    connect(bridge_, &Bridge::failed, this, [this](const QString &e) {
        qWarning().noquote() << "catcursor: page error:" << e;
        emit failed(e);
    });
    connect(bridge_, &Bridge::viewport, this, [this](int x, int y) {
        place(window_, QRect(x, y, viewSize_, viewSize_));
    });

    window_->show();
}

Overlay::~Overlay()
{
    for (QQuickWindow *w : {window_, laserWindow_}) {
        if (w) {
            w->hide();
            w->deleteLater();
        }
    }
}

void Overlay::place(QQuickWindow *window, const QRect &rect)
{
    if (!window)
        return;
    if (qEnvironmentVariableIsSet("CATCURSOR_DEBUG")) {
        qInfo().noquote() << "catcursor: place" << window->title() << rect << "size" << window->size()
                          << "geom" << window->geometry() << "dpr" << window->devicePixelRatio();
    }
#ifdef HAVE_LAYERSHELL
    if (layerShell_) {
        if (auto *ls = LayerShellQt::Window::get(window)) {
            ls->setMargins(QMargins(rect.x(), rect.y(), 0, 0));
            if (window->size() != rect.size())
                window->resize(rect.size());
            // Margin changes are double-buffered layer-shell state: without a
            // surface commit (a frame) the compositor never sees the new spot.
            window->requestUpdate();
            return;
        }
    }
#endif
    window->setGeometry(rect);
}

void Overlay::send(const QString &json)
{
    if (bridge_)
        emit bridge_->command(json);
}

void Overlay::stopCat()
{
    send(QStringLiteral("[\"stop\"]"));
}

void Overlay::setLowPower(bool on)
{
    send(QStringLiteral("[\"lowpower\",%1]").arg(on ? QStringLiteral("true") : QStringLiteral("false")));
}

void Overlay::setLaser(const QPointF &pos, bool visible)
{
    if (!laserWindow_) {
        // Created lazily so an idle app has only the page window.
        auto *engine = new QQmlEngine(this);
        auto *component = new QQmlComponent(engine, QUrl(QStringLiteral("qrc:/qml/Laser.qml")), this);
        laserWindow_ = qobject_cast<QQuickWindow *>(component->create());
        if (!laserWindow_) {
            qWarning().noquote() << "catcursor: cannot create laser window:" << component->errorString();
            return;
        }
        laserWindow_->setFlags(Qt::FramelessWindowHint | Qt::WindowTransparentForInput
                               | Qt::WindowDoesNotAcceptFocus);
        laserWindow_->setTitle(QStringLiteral("catcursor-laser"));
#ifdef HAVE_LAYERSHELL
        if (layerShell_) {
            if (auto *ls = LayerShellQt::Window::get(laserWindow_)) {
                ls->setScope(QStringLiteral("catcursor-laser"));
                ls->setAnchors(LayerShellQt::Window::Anchors(LayerShellQt::Window::AnchorTop
                                                         | LayerShellQt::Window::AnchorLeft));
                ls->setExclusiveZone(-1); // full-output coordinates, see constructor
                ls->setLayer(LayerShellQt::Window::LayerOverlay);
                ls->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityNone);
                ls->setActivateOnShow(false);
                ls->setScreen(screen_);
            }
        }
#endif
        if (!layerShell_)
            laserWindow_->setScreen(screen_);
        applyClickThrough(laserWindow_);
        connect(laserWindow_, &QWindow::visibleChanged, this, [this](bool visible) {
            if (visible && laserWindow_)
                applyClickThrough(laserWindow_);
        });
    }

    if (visible) {
        const QRect r(qRound(pos.x()) - 24, qRound(pos.y()) - 24, 48, 48);
        if (r != laserRect_) {
            laserRect_ = r;
            place(laserWindow_, r);
        }
        if (!laserWindow_->isVisible())
            laserWindow_->show();
    } else if (laserWindow_->isVisible()) {
        laserWindow_->hide();
    }
}
