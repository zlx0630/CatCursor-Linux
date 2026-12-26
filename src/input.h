#pragma once

#include <QList>
#include <QObject>
#include <QPointF>
#include <QSet>
#include <QString>
#include <QThread>
#include <QTimer>

// Reads raw mouse buttons / wheel from /dev/input/event* (needs read access:
// `input` group or a udev uaccess rule). Pointer *position* is not available
// there, so it comes from KWin (Wayland) or QCursor (X11).
class EvdevWorker : public QThread
{
    Q_OBJECT
public:
    explicit EvdevWorker(QObject *parent = nullptr);
    ~EvdevWorker() override;
    void quitSoon();

signals:
    void button(const QString &name, bool down);
    void wheel(int dx, int dy);

protected:
    void run() override;

private:
    struct Dev {
        QString path;
        int fd = -1;
    };
    bool tryOpen(const QString &path, Dev *out);
    void scan();
    void handle(Dev &d, const struct input_event &ev);

    QList<Dev> devs_;
    QSet<QString> rejected_;
    int wake_[2] = {-1, -1};
};

class PointerMonitor : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.catcursor.Pointer")
public:
    explicit PointerMonitor(QObject *parent = nullptr);
    ~PointerMonitor() override;
    void start();
    void stop();

signals:
    void moved(const QPointF &globalPos);
    void button(const QString &name, bool down);
    void wheel(int dx, int dy);

public slots:
    // Called by the KWin script over D-Bus (logical global coordinates).
    void Pos(int x, int y);
    // Pushed by the KWin effect plugin on every cursor movement.
    void onEffectPos(double x, double y);
    // Manual input injection over the same D-Bus object (debugging/aid tools).
    void Button(const QString &name, bool down);
    void Wheel(int dx, int dy);

private:
    void startKWinScript();
    void stopKWinScript();

    EvdevWorker *evdev_ = nullptr;
    QTimer x11Timer_;
    QPointF lastX11_;
    QString serviceName_;
    QString kwinScriptName_;
    bool kwinActive_ = false;
    bool effectBridge_ = false;
    bool started_ = false;
    bool evdevWarned_ = false;
};
