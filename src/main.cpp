#include "bridge.h"
#include "input.h"
#include "overlay.h"

#include <QAction>
#include <QApplication>
#include <QDebug>
#include <QDateTime>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDir>
#include <QFile>
#include <QEvent>
#include <QGuiApplication>
#include <QIcon>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLockFile>
#include <QMenu>
#include <QPointer>
#include <QScreen>
#include <QSettings>
#include <QStandardPaths>
#include <QSystemTrayIcon>
#include <QTimer>
#include <QUrl>
#include <QtWebEngineQuick/qtwebenginequickglobal.h>

#ifdef HAVE_LAYERSHELL
#include <LayerShellQt/Window>
#endif

#include <csignal>
#include <functional>

// --------------------------------------------------------------------------
// With the layer-shell Qt integration every window, popup menus included,
// becomes a layer surface and LayerShellQt's default anchors are all four
// edges (= full output). Anchor the tray menu top-left and place it with
// margins = its Qt global position inside the output.
// --------------------------------------------------------------------------
namespace {
struct MenuLayer : QObject {
    using QObject::QObject;
    bool eventFilter(QObject *o, QEvent *e) override
    {
#ifdef HAVE_LAYERSHELL
        if ((e->type() == QEvent::Show || e->type() == QEvent::Move || e->type() == QEvent::ScreenChangeInternal))
            if (auto *m = qobject_cast<QMenu *>(o); m && m->windowHandle())
                if (QObject *ls = LayerShellQt::Window::get(m->windowHandle())) {
                    const QScreen *s = m->windowHandle()->screen();
                    const QPoint p = m->pos() - (s ? s->geometry().topLeft() : QPoint());
                    ls->setProperty("scope", "catcursor-menu");
                    ls->setProperty("anchors", 5); // top | left
                    ls->setProperty("exclusionZone", 0);
                    ls->setProperty("layer", 3);
                    ls->setProperty("keyboardInteractivity", 2);
                    ls->setProperty("margins", QVariant::fromValue(QMargins(p.x(), p.y(), 0, 0)));
                }
#endif
        Q_UNUSED(o);
        Q_UNUSED(e);
        return false;
    }
};
} // namespace

static volatile std::sig_atomic_t g_quitRequested = 0;

static void onTermSignal(int)
{
    g_quitRequested = 1;
}

class Cat : public QObject
{
    Q_OBJECT
public:
    explicit Cat(bool layerShell, QObject *parent = nullptr)
        : QObject(parent)
        , layerShell_(layerShell)
        , settings_(QStringLiteral("catcursor"), QStringLiteral("catcursor"))
    {
        coat_ = settings_.value(QStringLiteral("coat"), QStringLiteral("black")).toString();
        scale_ = settings_.value(QStringLiteral("scale"), 0.78).toDouble();
        lowPower_ = settings_.value(QStringLiteral("lowPower"), false).toBool()
                    || QCoreApplication::arguments().contains(QStringLiteral("--low-power"));
        hideCursor_ = settings_.value(QStringLiteral("hideCursor"), true).toBool();
    }

    void start()
    {
        buildTray();

        monitor_ = new PointerMonitor(this);
        connect(monitor_, &PointerMonitor::moved, this, &Cat::onMoved);
        connect(monitor_, &PointerMonitor::button, this, &Cat::onButton);
        connect(monitor_, &PointerMonitor::wheel, this, &Cat::onWheel);
        monitor_->start();

        // Hide the system cursor while the cat is showing its own red dot.
        flagPath_ = QDir(QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation))
                        .filePath(QStringLiteral("catcursor-hide-cursor"));
        hideTimer_.setInterval(500);
        connect(&hideTimer_, &QTimer::timeout, this, &Cat::syncCursorHide);
        hideTimer_.start();
        syncCursorHide();

        connect(qGuiApp, &QGuiApplication::screenRemoved, this, [this](QScreen *s) {
            if (auto *o = overlays_.take(s)) {
                if (o == cur_) {
                    cur_ = nullptr;
                    curScreen_ = nullptr;
                }
                o->deleteLater();
            }
        });
        connect(qApp, &QCoreApplication::aboutToQuit, this, [this] {
            if (monitor_)
                monitor_->stop();
            if (!flagPath_.isEmpty())
                QFile::remove(flagPath_);
            if (tray_)
                tray_->hide();
        });
    }

private slots:
    void onMoved(const QPointF &globalPos)
    {
        lastGlobal_ = globalPos;
        if (paused_)
            return;
        QScreen *s = QGuiApplication::screenAt(globalPos.toPoint());
        if (!s)
            s = QGuiApplication::primaryScreen();
        if (!s)
            return;
        if (s != curScreen_) {
            if (cur_)
                cur_->stopCat(); // upstream: stopCat() when the pointer enters another screen
            curScreen_ = s;
            cur_ = ensureOverlay(s);
            lastLocal_ = QPointF(-1e9, -1e9);
            dragging_ = false;
            hasOrigin_ = false;
        }
        if (!cur_ || !cur_->isReady())
            return; // flushed by onOverlayReady()
        updateState(globalPos - QPointF(s->geometry().topLeft()));
    }

    void onButton(const QString &name, bool down)
    {
        if (name == QLatin1String("left")) {
            leftDown_ = down;
            if (down)
                pendingAction_ = QStringLiteral("left");
        } else if (down) {
            pendingAction_ = name == QLatin1String("right") ? QStringLiteral("right") : QStringLiteral("both");
        } else {
            return;
        }
        flush();
    }

    void onWheel(int dx, int dy)
    {
        // evdev wheel spin -> ~100 px scroll delta like the macOS trackpad path
        pendingAction_ = QStringLiteral("scroll");
        pendingDx_ += dx * -100;
        pendingDy_ += dy * -100;
        flush();
    }

private:
    Overlay *ensureOverlay(QScreen *screen)
    {
        if (auto *o = overlays_.value(screen))
            return o;
        auto *o = new Overlay(screen, QUrl(QStringLiteral("qrc:/web/index.html")), layerShell_, this);
        if (!o->window()) {
            delete o;
            return nullptr;
        }
        overlays_.insert(screen, o);
        connect(o, &Overlay::ready, this, [this, o] { onOverlayReady(o); });
        connect(o, &Overlay::failed, this, [this](const QString &e) {
            fpsText_ = e;
            updateTooltip();
        });
        connect(o, &Overlay::fps, this, [this](const QString &t) {
            fpsText_ = t;
            updateTooltip();
        });
        if (lowPower_)
            o->setLowPower(true);
        return o;
    }

    void onOverlayReady(Overlay *o)
    {
        if (o != cur_ || !curScreen_)
            return;
        const QSize world = curScreen_->geometry().size();
        // The page view is only a small viewport that follows the cat, so it
        // needs the output's logical size as its world bounds.
        o->send(QStringLiteral("[\"world\",%1,%2]").arg(world.width()).arg(world.height()));
        lastLocal_ = QPointF(-1e9, -1e9);
        if (lastGlobal_.x() > -1e8 && curScreen_)
            updateState(lastGlobal_ - QPointF(curScreen_->geometry().topLeft()));
    }

    void flush()
    {
        if (paused_ || !cur_ || !cur_->isReady() || !curScreen_)
            return;
        if (lastGlobal_.x() < -1e8)
            return;
        updateState(lastGlobal_ - QPointF(curScreen_->geometry().topLeft()));
    }

    void updateState(const QPointF &local)
    {
        const bool wasDragging = dragging_;
        if (leftDown_) {
            if (hasOrigin_) {
                if (QLineF(local, pressOrigin_).length() >= 3.0)
                    dragging_ = true;
            } else {
                hasOrigin_ = true;
                pressOrigin_ = local;
            }
        } else {
            dragging_ = false;
            hasOrigin_ = false;
        }
        QString action;
        if (dragging_)
            action = QStringLiteral("drag");
        else if (wasDragging)
            action = QStringLiteral("drop");
        else
            action = pendingAction_;

        if (local == lastLocal_ && action.isEmpty() && dragging_ == wasDragging)
            return;
        lastLocal_ = local;
        sendInput(local, action, pendingDx_, pendingDy_);
        pendingAction_.clear();
        pendingDx_ = pendingDy_ = 0;
    }

    void sendInput(const QPointF &local, const QString &action, int dx, int dy)
    {
        if (!cur_ || !cur_->isReady())
            return;
        const QJsonArray a{QStringLiteral("input"), qRound(local.x()), qRound(local.y()),
                           coat_, scale_, action, dx, dy};
        cur_->send(QString::fromUtf8(QJsonDocument(a).toJson(QJsonDocument::Compact)));
        // The upstream laser dot is part of the native shell; it hides while
        // dragging the yarn ball, exactly like the macOS panel does.
        cur_->setLaser(local, !dragging_);
    }

    // ---------------------------------------------------------- tray ------
    void buildTray()
    {
        if (!QSystemTrayIcon::isSystemTrayAvailable()) {
            qWarning("catcursor: no system tray available");
            return;
        }
        qInfo("catcursor: system tray icon registered");
        tray_ = new QSystemTrayIcon(QIcon(QStringLiteral(":/icons/AppIcon.png")), this);
        tray_->setToolTip(QStringLiteral("猫猫光标"));
        connect(tray_, &QSystemTrayIcon::activated, this, [this](QSystemTrayIcon::ActivationReason r) {
            if (r == QSystemTrayIcon::Trigger)
                rebuildMenu();
        });
        rebuildMenu();
        tray_->show();
    }

    void rebuildMenu()
    {
        auto fresh = std::make_unique<QMenu>();
        auto add = [&](const QString &text, bool checkable, bool checked, std::function<void()> fn) {
            QAction *a = fresh->addAction(text);
            a->setCheckable(checkable);
            if (checkable)
                a->setChecked(checked);
            connect(a, &QAction::triggered, this, [fn] { fn(); });
            return a;
        };
        add(paused_ ? QStringLiteral("恢复猫猫光标") : QStringLiteral("暂停猫猫光标"), false, false,
            [this] { togglePause(); });
        add(QStringLiteral("低占用模式（60 帧）"), true, lowPower_, [this] { toggleLowPower(); });
        add(QStringLiteral("只剩红点（隐藏系统箭头）"), true, hideCursor_, [this] { toggleHideCursor(); });
        fresh->addSeparator();
        add(QStringLiteral("黑猫"), true, coat_ == QLatin1String("black"), [this] { setCoat(QStringLiteral("black")); });
        add(QStringLiteral("橘猫"), true, coat_ == QLatin1String("orange"), [this] { setCoat(QStringLiteral("orange")); });
        fresh->addSeparator();
        add(QStringLiteral("小"), true, qFuzzyCompare(scale_, 0.55), [this] { setScale(0.55); });
        add(QStringLiteral("中"), true, qFuzzyCompare(scale_, 0.78), [this] { setScale(0.78); });
        add(QStringLiteral("大"), true, qFuzzyCompare(scale_, 1.16), [this] { setScale(1.16); });
        fresh->addSeparator();
        add(QStringLiteral("退出猫猫光标"), false, false, [this] { qApp->quit(); });

        static auto *layer = new MenuLayer(qApp);
        fresh->installEventFilter(layer);
        for (QMenu *q : fresh->findChildren<QMenu *>())
            q->installEventFilter(layer);

        if (tray_)
            tray_->setContextMenu(fresh.get());
        menu_ = std::move(fresh);
    }

    void updateTooltip()
    {
        if (tray_)
            tray_->setToolTip(fpsText_.isEmpty() ? QStringLiteral("猫猫光标")
                                                 : QStringLiteral("猫猫光标 · ") + fpsText_);
    }

    void togglePause()
    {
        paused_ = !paused_;
        if (paused_) {
            if (cur_) {
                cur_->stopCat();
                cur_->setLaser(QPointF(), false);
            }
        } else {
            lastLocal_ = QPointF(-1e9, -1e9);
            if (lastGlobal_.x() > -1e8)
                onMoved(lastGlobal_);
        }
        rebuildMenu();
    }

    // The KWin effect plugin (`kwin-effect/`) hides the hardware pointer while
    // the heartbeat file is fresh (<= 2 s), so a crash of this process brings
    // the cursor back by itself. The effect is loaded on demand over KWin's
    // Effects D-Bus interface, nothing has to be enabled in kwinrc.
    bool ensureKwinEffect()
    {
        if (kwinEffectReady_)
            return true;
        auto bus = QDBusConnection::sessionBus();
        auto isLoaded = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"), QStringLiteral("/Effects"),
                                                       QStringLiteral("org.kde.kwin.Effects"),
                                                       QStringLiteral("isEffectLoaded"));
        isLoaded << QStringLiteral("kwin_effect_catcursor_hide");
        const QDBusMessage loadedReply = bus.call(isLoaded, QDBus::Block, 1000);
        bool loaded = loadedReply.type() == QDBusMessage::ReplyMessage && loadedReply.arguments().value(0).toBool();
        if (!loaded) {
            auto load = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"), QStringLiteral("/Effects"),
                                                       QStringLiteral("org.kde.kwin.Effects"),
                                                       QStringLiteral("loadEffect"));
            load << QStringLiteral("kwin_effect_catcursor_hide");
            const QDBusMessage loadReply = bus.call(load, QDBus::Block, 1000);
            loaded = loadReply.type() == QDBusMessage::ReplyMessage && loadReply.arguments().value(0).toBool();
        }
        if (loaded) {
            kwinEffectReady_ = true;
            qInfo("catcursor: KWin cursor-hide effect active");
        } else if (!kwinEffectWarned_) {
            kwinEffectWarned_ = true;
            qWarning("catcursor: KWin cursor-hide effect unavailable, system cursor stays visible "
                     "(build/install kwin-effect/ plugin)");
        }
        return loaded;
    }

    void syncCursorHide()
    {
        if (g_quitRequested) {
            g_quitRequested = 0;
            qApp->quit();
            return;
        }
        const bool want = hideCursor_ && !paused_;
        if (want) {
            QFile f(flagPath_);
            if (f.open(QIODevice::WriteOnly | QIODevice::Truncate))
                f.close();
            ensureKwinEffect();
        } else if (QFile::exists(flagPath_)) {
            QFile::remove(flagPath_);
        }
    }

    void toggleHideCursor()
    {
        hideCursor_ = !hideCursor_;
        settings_.setValue(QStringLiteral("hideCursor"), hideCursor_);
        syncCursorHide();
        rebuildMenu();
    }

    void toggleLowPower()
    {
        lowPower_ = !lowPower_;
        settings_.setValue(QStringLiteral("lowPower"), lowPower_);
        for (Overlay *o : std::as_const(overlays_))
            o->setLowPower(lowPower_);
        rebuildMenu();
    }

    void setCoat(const QString &coat)
    {
        coat_ = coat;
        settings_.setValue(QStringLiteral("coat"), coat_);
        refreshCat();
        rebuildMenu();
    }

    void setScale(double scale)
    {
        scale_ = scale;
        settings_.setValue(QStringLiteral("scale"), scale_);
        refreshCat();
        rebuildMenu();
    }

    // Color/size travel with every input call; force one more call.
    void refreshCat()
    {
        lastLocal_ = QPointF(-1e9, -1e9);
        if (!paused_ && lastGlobal_.x() > -1e8 && curScreen_ && cur_ && cur_->isReady())
            updateState(lastGlobal_ - QPointF(curScreen_->geometry().topLeft()));
    }

    bool layerShell_ = false;
    QSettings settings_;
    PointerMonitor *monitor_ = nullptr;
    QSystemTrayIcon *tray_ = nullptr;
    std::unique_ptr<QMenu> menu_;
    QString fpsText_;

    QHash<QScreen *, Overlay *> overlays_;
    QScreen *curScreen_ = nullptr;
    Overlay *cur_ = nullptr;

    QPointF lastGlobal_{-1e9, -1e9};
    QPointF lastLocal_{-1e9, -1e9};
    bool leftDown_ = false;
    bool dragging_ = false;
    bool hasOrigin_ = false;
    QPointF pressOrigin_;
    QString pendingAction_;
    int pendingDx_ = 0;
    int pendingDy_ = 0;
    bool paused_ = false;

    bool hideCursor_ = false;
    QString flagPath_;
    QTimer hideTimer_;
    bool kwinEffectReady_ = false;
    bool kwinEffectWarned_ = false;

    QString coat_;
    double scale_ = 0.78;
    bool lowPower_ = false;
};

int main(int argc, char **argv)
{
    const bool waylandSession = qEnvironmentVariable("XDG_SESSION_TYPE") == QLatin1String("wayland")
                                || qEnvironmentVariableIsSet("WAYLAND_DISPLAY");
    bool layerShell = false;
    if (waylandSession && qgetenv("QT_QPA_PLATFORM").isEmpty()
        && !qEnvironmentVariableIntValue("CATCURSOR_NO_LAYERSHELL")) {
        // Every window becomes a layer surface on the overlay layer (above
        // normal and fullscreen windows). Must be set before QGuiApplication.
        qputenv("QT_WAYLAND_SHELL_INTEGRATION", "layer-shell");
        layerShell = true;
    }

    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts); // required by QtWebEngine
    // Software compositing in Chromium keeps the Qt main thread cheap; on
    // NVIDIA/Wayland the in-process Vulkan fallback otherwise costs ~15 % more
    // CPU. Users can still override with QTWEBENGINE_CHROMIUM_FLAGS.
    if (!qEnvironmentVariableIsSet("QTWEBENGINE_CHROMIUM_FLAGS"))
        qputenv("QTWEBENGINE_CHROMIUM_FLAGS", "--disable-gpu");
    QtWebEngineQuick::initialize();
    QApplication app(argc, argv);
    QGuiApplication::setApplicationName(QStringLiteral("catcursor"));
    QGuiApplication::setOrganizationName(QStringLiteral("catcursor"));
    QGuiApplication::setApplicationDisplayName(QStringLiteral("猫猫光标"));
    QGuiApplication::setDesktopFileName(QStringLiteral("io.github.catcursor"));
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/icons/AppIcon.png")));
    QGuiApplication::setQuitOnLastWindowClosed(false);

    std::signal(SIGTERM, onTermSignal);
    std::signal(SIGINT, onTermSignal);
    std::signal(SIGHUP, onTermSignal);

    QLockFile lock(QDir(QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation))
                       .filePath(QStringLiteral("catcursor.lock")));
    lock.setStaleLockTime(0);
    if (!lock.tryLock(100)) {
        qWarning("catcursor: already running");
        return 0;
    }

    qInfo("catcursor: starting on %s (layer-shell %d)", qPrintable(QGuiApplication::platformName()), int(layerShell));
    Cat cat(layerShell);
    cat.start();
    return app.exec();
}

#include "main.moc"
