#include "input.h"

#include <QCoreApplication>
#include <QCursor>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDebug>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QStandardPaths>

#include <algorithm>
#include <cerrno>
#include <chrono>
#include <vector>
#include <fcntl.h>
#include <linux/input.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <unistd.h>

// ---------------------------------------------------------------- evdev ----

static bool testBit(const uchar *bits, int n)
{
    return bits[n / 8] & (1 << (n % 8));
}

static bool hasBit(int fd, int ev, int bit)
{
    uchar buf[KEY_MAX / 8 + 1] = {};
    if (ioctl(fd, EVIOCGBIT(ev, sizeof buf), buf) < 0)
        return false;
    return testBit(buf, bit);
}

EvdevWorker::EvdevWorker(QObject *parent)
    : QThread(parent)
{
    if (pipe2(wake_, O_CLOEXEC) != 0)
        wake_[0] = wake_[1] = -1;
}

EvdevWorker::~EvdevWorker()
{
    for (int fd : wake_)
        if (fd >= 0)
            ::close(fd);
}

void EvdevWorker::quitSoon()
{
    requestInterruption();
    if (wake_[1] >= 0) {
        const char c = 0;
        (void)!::write(wake_[1], &c, 1);
    }
}

bool EvdevWorker::tryOpen(const QString &path, Dev *out)
{
    const QByteArray p = path.toLocal8Bit();
    const int fd = ::open(p.constData(), O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0)
        return false;

    const bool pointerButtons = hasBit(fd, EV_KEY, BTN_LEFT) || hasBit(fd, EV_KEY, BTN_RIGHT)
                                || hasBit(fd, EV_KEY, BTN_MIDDLE);
    const bool motion = hasBit(fd, EV_REL, REL_X) || hasBit(fd, EV_ABS, ABS_X)
                        || hasBit(fd, EV_ABS, ABS_MT_POSITION_X);
    if (!pointerButtons || !motion) {
        ::close(fd);
        return false;
    }
    out->path = path;
    out->fd = fd;
    return true;
}

void EvdevWorker::scan()
{
    QSet<QString> present;
    const QFileInfoList entries = QDir(QStringLiteral("/dev/input")).entryInfoList(
        {QStringLiteral("event*")}, QDir::System | QDir::Files);
    for (const QFileInfo &e : entries) {
        const QString p = e.absoluteFilePath();
        present.insert(p);
        if (rejected_.contains(p) || std::any_of(devs_.begin(), devs_.end(), [&](const Dev &d) { return d.path == p; }))
            continue;
        Dev d;
        if (tryOpen(p, &d)) {
            devs_.append(d);
            qInfo().noquote() << "catcursor: input device" << p;
        } else {
            rejected_.insert(p); // also skips unreadable devices (permission)
        }
    }
    rejected_.intersect(present);
}

void EvdevWorker::handle(Dev &d, const input_event &ev)
{
    Q_UNUSED(d);
    if (ev.type == EV_KEY) {
        const char *name = nullptr;
        if (ev.code == BTN_LEFT)
            name = "left";
        else if (ev.code == BTN_RIGHT)
            name = "right";
        else if (ev.code == BTN_MIDDLE)
            name = "middle";
        if (name)
            emit button(QString::fromLatin1(name), ev.value != 0);
    } else if (ev.type == EV_REL) {
        if (ev.code == REL_WHEEL)
            emit wheel(0, int(ev.value));
        else if (ev.code == REL_HWHEEL)
            emit wheel(int(ev.value), 0);
    }
}

void EvdevWorker::run()
{
    scan();
    if (devs_.isEmpty())
        qWarning("catcursor: no readable /dev/input/event* mouse devices; clicks and wheel will not animate "
                 "(add the udev rule dist/70-catcursor-input.rules or join the 'input' group)");

    auto lastScan = std::chrono::steady_clock::now();
    while (!isInterruptionRequested()) {
        std::vector<pollfd> p;
        p.push_back({wake_[0], POLLIN, 0});
        for (const Dev &d : devs_)
            p.push_back({d.fd, POLLIN, 0});
        ::poll(p.data(), p.size(), 3000);

        QList<int> dead;
        for (size_t i = 1; i < p.size(); ++i) {
            Dev &d = devs_[int(i) - 1];
            if (p[i].revents & POLLIN) {
                input_event buf[64];
                for (;;) {
                    const ssize_t n = ::read(d.fd, buf, sizeof buf);
                    if (n < 0) {
                        if (errno != EAGAIN)
                            dead.append(int(i) - 1);
                        break;
                    }
                    if (n == 0)
                        break;
                    for (ssize_t k = 0; k < n / ssize_t(sizeof(input_event)); ++k)
                        handle(d, buf[k]);
                }
            }
            if ((p[i].revents & (POLLERR | POLLHUP | POLLNVAL)) && !dead.contains(int(i) - 1))
                dead.append(int(i) - 1);
        }
        std::sort(dead.rbegin(), dead.rend());
        for (int i : dead) {
            ::close(devs_[i].fd);
            devs_.removeAt(i);
        }
        if (std::chrono::steady_clock::now() - lastScan > std::chrono::seconds(3)) {
            scan();
            lastScan = std::chrono::steady_clock::now();
        }
    }
    for (const Dev &d : devs_)
        ::close(d.fd);
}

// ------------------------------------------------------------- pointer ----

// The script polls KWin's scriptable cursor position (workspace.cursorPos) and
// pushes changes to our own unique D-Bus name. It unloads itself ~5 s after the
// app stops acknowledging, so a crashed app leaves no script behind.
static const char kPositionScript[] = R"JS(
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
)JS";

PointerMonitor::PointerMonitor(QObject *parent)
    : QObject(parent)
{
}

PointerMonitor::~PointerMonitor()
{
    stop();
}

void PointerMonitor::start()
{
    if (started_)
        return;
    started_ = true;

    evdev_ = new EvdevWorker(this);
    connect(evdev_, &EvdevWorker::button, this, &PointerMonitor::button, Qt::QueuedConnection);
    connect(evdev_, &EvdevWorker::wheel, this, &PointerMonitor::wheel, Qt::QueuedConnection);
    evdev_->start();

    const QString platform = QGuiApplication::platformName();
    if (platform == QLatin1String("xcb")) {
        // X11: the pointer position is a normal global query.
        x11Timer_.setInterval(8);
        connect(&x11Timer_, &QTimer::timeout, this, [this] {
            const QPointF p = QCursor::pos();
            if (p == lastX11_)
                return;
            lastX11_ = p;
            emit moved(p);
        });
        x11Timer_.start();
    } else if (platform == QLatin1String("wayland")) {
        const QString desktop = qEnvironmentVariable("XDG_CURRENT_DESKTOP");
        if (desktop.contains(QLatin1String("KDE"), Qt::CaseInsensitive)) {
            // The KWin effect plugin (when installed) pushes pointer positions
            // event-driven on Cursor::posChanged; the script below is only the
            // fallback and is unloaded as soon as the first push arrives.
            const bool hooked = QDBusConnection::sessionBus().connect(
                QString(), QStringLiteral("/catcursor"), QStringLiteral("org.catcursor.PointerBridge"),
                QStringLiteral("Pos"), this, SLOT(onEffectPos(double,double)));
            if (!hooked)
                qWarning("catcursor: cannot subscribe to KWin effect pointer signal");
            startKWinScript();
        } else {
            qWarning("catcursor: Wayland without KDE/KWin (no workspace.cursorPos); pointer position unavailable");
        }
    } else {
        qWarning().noquote() << "catcursor: unsupported Qt platform" << platform;
    }
}

void PointerMonitor::stop()
{
    x11Timer_.stop();
    if (evdev_) {
        evdev_->quitSoon();
        evdev_->wait(2000);
        delete evdev_;
        evdev_ = nullptr;
    }
    stopKWinScript();
}

void PointerMonitor::stopKWinScript()
{
    if (!kwinActive_)
        return;
    auto msg = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"), QStringLiteral("/Scripting"),
                                              QStringLiteral("org.kde.kwin.Scripting"),
                                              QStringLiteral("unloadScript"));
    msg << kwinScriptName_;
    QDBusConnection::sessionBus().call(msg, QDBus::NoBlock);
    kwinActive_ = false;
}

void PointerMonitor::Pos(int x, int y)
{
    emit moved(QPointF(x, y));
}

void PointerMonitor::onEffectPos(double x, double y)
{
    if (!effectBridge_) {
        effectBridge_ = true;
        stopKWinScript();
        qInfo("catcursor: pointer position stream via KWin effect (event-driven)");
    }
    emit moved(QPointF(x, y));
}

void PointerMonitor::Button(const QString &name, bool down)
{
    emit button(name, down);
}

void PointerMonitor::Wheel(int dx, int dy)
{
    emit wheel(dx, dy);
}

void PointerMonitor::startKWinScript()
{
    auto bus = QDBusConnection::sessionBus();
    serviceName_ = QStringLiteral("org.catcursor.CatCursor.P%1").arg(QCoreApplication::applicationPid());
    if (!bus.isConnected() || !bus.registerService(serviceName_)
        || !bus.registerObject(QStringLiteral("/Pointer"), this, QDBusConnection::ExportAllSlots)) {
        qWarning("catcursor: cannot own session D-Bus service for pointer bridge");
        return;
    }

    kwinScriptName_ = QStringLiteral("catcursor-pointer");
    QFile src(QStringLiteral(":/kwin/position.js"));
    if (!src.open(QIODevice::ReadOnly)) {
        qWarning("catcursor: kwin/position.js resource missing");
        return;
    }
    QString js = QString::fromUtf8(src.readAll());
    js.replace(QStringLiteral("__BUS__"), QStringLiteral("\"%1\"").arg(serviceName_));

    const QString dir = qEnvironmentVariable("XDG_RUNTIME_DIR", QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation));
    const QString path = QDir(dir).filePath(QStringLiteral("catcursor-pointer.js"));
    QFile out(path);
    if (!out.open(QIODevice::WriteOnly | QIODevice::Truncate) || out.write(js.toUtf8()) < 0) {
        qWarning("catcursor: cannot write KWin script");
        return;
    }
    out.close();

    // A previous instance's script may still be loaded under the same name;
    // KWin refuses loadScript in that case.
    auto unload = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"), QStringLiteral("/Scripting"),
                                                 QStringLiteral("org.kde.kwin.Scripting"), QStringLiteral("unloadScript"));
    unload << kwinScriptName_;
    bus.call(unload, QDBus::Block, 1000);

    auto load = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"), QStringLiteral("/Scripting"),
                                               QStringLiteral("org.kde.kwin.Scripting"), QStringLiteral("loadScript"));
    load << path << kwinScriptName_;
    const QDBusMessage reply = bus.call(load, QDBus::Block, 2000);
    if (reply.type() != QDBusMessage::ReplyMessage || reply.arguments().isEmpty()) {
        qWarning().noquote() << "catcursor: KWin scripting unavailable:" << reply.errorMessage();
        return;
    }
    const int id = reply.arguments().first().toInt();
    if (id < 0) {
        qWarning("catcursor: KWin refused loadScript");
        return;
    }
    auto run = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"),
                                              QStringLiteral("/Scripting/Script%1").arg(id),
                                              QStringLiteral("org.kde.kwin.Script"), QStringLiteral("run"));
    const QDBusMessage runReply = bus.call(run, QDBus::Block, 2000);
    if (runReply.type() == QDBusMessage::ErrorMessage) {
        qWarning().noquote() << "catcursor: KWin script run failed:" << runReply.errorMessage();
        return;
    }
    kwinActive_ = true;
    qInfo("catcursor: pointer position bridge via KWin script");
}
