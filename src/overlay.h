#pragma once

#include "bridge.h"

#include <QObject>
#include <QPoint>
#include <QPointer>
#include <QScreen>
#include <QString>
#include <QUrl>

class QQuickWindow;

// One screen's overlay: a small click-through canvas window that follows the
// cat (the upstream page runs inside it), plus a tiny laser-dot window that
// follows the pointer.
class Overlay : public QObject
{
    Q_OBJECT
public:
    Overlay(QScreen *screen, const QUrl &pageUrl, bool layerShell, QObject *parent = nullptr);
    ~Overlay() override;

    QScreen *screen() const { return screen_; }
    bool isReady() const { return ready_; }
    QQuickWindow *window() const { return window_; }
    int viewSize() const { return viewSize_; }

    void send(const QString &json);
    void stopCat();
    void setLowPower(bool on);
    void setLaser(const QPointF &pos, bool visible);

signals:
    void ready();
    void fps(const QString &text);
    void failed(const QString &text);

private:
    void place(QQuickWindow *window, const QRect &rect);

    QScreen *screen_ = nullptr;
    bool layerShell_ = false;
    int viewSize_ = 400;
    QQuickWindow *window_ = nullptr;
    QQuickWindow *laserWindow_ = nullptr;
    Bridge *bridge_ = nullptr;
    bool ready_ = false;
    QRect laserRect_;
};
