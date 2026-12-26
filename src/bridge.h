#pragma once

#include <QObject>
#include <QString>

// Exposed to the page through QWebChannel as `bridge`.
// The page calls `message()`; native code pushes commands through `command()`.
class Bridge : public QObject
{
    Q_OBJECT
public:
    explicit Bridge(QObject *parent = nullptr)
        : QObject(parent)
    {
        setObjectName(QStringLiteral("bridge")); // QML WebChannel keys objects by objectName
    }

public slots:
    void message(const QString &message)
    {
        if (message == QLatin1String("ready")) {
            emit ready();
        } else if (message == QLatin1String("drawn")) {
            emit drawn();
        } else if (message.startsWith(QLatin1String("fps "))) {
            emit fps(message.mid(4));
        } else if (message.startsWith(QLatin1String("view "))) {
            const QStringList p = message.mid(5).split(QLatin1Char(' '), Qt::SkipEmptyParts);
            if (p.size() == 2)
                emit viewport(p[0].toInt(), p[1].toInt());
        } else {
            emit failed(message);
        }
    }

signals:
    void command(const QString &payload);
    void ready();
    void drawn();
    void fps(const QString &text);
    void viewport(int x, int y);
    void failed(const QString &text);
};
