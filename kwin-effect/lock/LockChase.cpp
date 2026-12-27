// SPDX-License-Identifier: MIT
#include <config-kwin.h>
#include <cursor.h>
#include <cursorsource.h>
#include <effect/effecthandler.h>
#include <scene/imageitem.h>
#include <scene/itemrenderer.h>
#include <scene/workspacescene.h>

#include <QCoreApplication>
#include <QElapsedTimer>
#include <qqml.h>
#include <QQmlExtensionPlugin>
#include <QSettings>
#include <QStandardPaths>
#include <QTimer>
#include <algorithm>
#include <memory>

namespace {
using namespace KWin;

// 与 src/lock_cursor.rs 的 Frame 对齐。图片仅在本次调用后、下一次推进前有效。
struct SceneState;
struct Frame {
    const uchar *cat;
    const uchar *dot;
    int32_t left;
    int32_t top;
    uint32_t fps;
};

extern "C" {
SceneState *lock_cat_new(float x, float y, float scale, uint32_t dpr, bool orange, bool xiaohei);
bool lock_cat_step(SceneState *, float x, float y, float width, float height, double now, Frame *);
void lock_cat_free(SceneState *);
}

// 由 KWin 自己完成缩放、颜色管理和局部重绘。只有纹理实际可用才接管指针。
class Sprite : public ImageItem
{
public:
    using ImageItem::ImageItem;
    bool prepared = false;

    /**
     * 在 Rust 复用画布前保存本帧。黑点没有变化时沿用已上传的图像。
     * @param data 预乘 RGBA 像素，空指针表示未变化
     * @param side 画布边长，单位为逻辑像素
     * @param dpr 画布像素倍率
     * @return 本层是否具有可绘制的图像
     */
    bool updateImage(const uchar *data, int side, int dpr)
    {
        if (data) {
            const int pixels = side * dpr;
            setImage(QImage(data, pixels, pixels, QImage::Format_RGBA8888_Premultiplied).copy());
            setSize(QSizeF(side, side));
        }
        return !image().isNull();
    }

protected:
    void preprocess(ItemRenderer *renderer) override
    {
        ImageItem::preprocess(renderer);
        prepared = texture(renderer->renderDevice()) != nullptr;
    }
};

class LockChase : public QObject
{
    Q_OBJECT
public:
    LockChase()
    {
        if (!effects || !Cursors::self() || QCoreApplication::applicationVersion() != KWIN_VERSION_STRING) {
            return;
        }

        // 1. 桌面状态只监听锁屏切换，锁屏后才开始跟踪指针。
        m_timer.setTimerType(Qt::PreciseTimer);
        connect(&m_timer, &QTimer::timeout, this, &LockChase::advance);
        connect(effects, &EffectsHandler::screenLockingChanged, this, &LockChase::setLocked);
        qInfo("CatCursor: lock chase ready (cover eyes)");
        if (effects->isScreenLocked()) {
            setLocked(true);
        }
    }

    ~LockChase() override
    {
        clearScene();
    }

private:
    /**
     * 用单次锁屏的连接管理移动和显隐变化，解锁后完全停止动画。
     * @param locked 合成器确认的当前锁屏状态
     */
    void setLocked(bool locked)
    {
        // 1. 先断开本轮连接，防止归还系统指针时重复进入。
        m_session.reset();
        clearScene();
        if (!locked || !Cursors::self()->mouse()) {
            return;
        }

        // 2. 只在建立会话时读取一次外观选项，移动和绘制路径不读文件。
        QSettings settings(QStandardPaths::writableLocation(QStandardPaths::ConfigLocation)
                               + QStringLiteral("/catcursor/catcursor.conf"), QSettings::IniFormat);
        if (!settings.value(QStringLiteral("hideCursor"), true).toBool()) {
            return;
        }
        m_scale = settings.value(QStringLiteral("scale"), 0.78).toFloat();
        const QString coat = settings.value(QStringLiteral("coat")).toString();
        m_orange = coat == QStringLiteral("orange");
        m_xiaohei = coat == QStringLiteral("xiaohei");
        m_session = std::make_unique<QObject>();
        auto *mouse = Cursors::self()->mouse();
        const auto refresh = [this] { syncPointer(); };
        connect(mouse, &Cursor::posChanged, m_session.get(), refresh);
        connect(mouse, &Cursor::cursorChanged, m_session.get(), refresh);
        connect(Cursors::self(), &Cursors::hiddenChanged, m_session.get(), refresh, Qt::QueuedConnection);
        connect(effects, &EffectsHandler::virtualScreenGeometryChanged, m_session.get(), refresh);
        connect(effects, &EffectsHandler::screenRemoved, m_session.get(), refresh, Qt::QueuedConnection);
        syncPointer();
    }

    /**
     * 释放本插件拥有的一次隐藏计数，其他组件的显隐决定保持有效。
     */
    void clearScene()
    {
        m_timer.stop();
        if (m_hidden && Cursors::self()) {
            m_hidden = false;
            Cursors::self()->showCursor();
        }
        m_dot.reset();
        m_cat.reset();
        m_motion.reset();
    }

    /**
     * 将黑点热点直接绑定到鼠标，动画仅采样最新目标。换屏时丢弃旧坐标。
     */
    void syncPointer()
    {
        // 1. 尊重锁屏页主动隐藏光标和系统的输入设备切换。
        auto *mouse = Cursors::self()->mouse();
        if (!effects || !effects->isScreenLocked() || !mouse || !mouse->source()
            || mouse->source()->isBlank() || (!m_hidden && Cursors::self()->isCursorHidden())) {
            clearScene();
            return;
        }
        const QPointF position = mouse->pos();
        auto *output = effects->screenAt(position.toPoint());
        if (!output || output->geometry().isEmpty() || !effects->scene()) {
            clearScene();
            return;
        }

        // 2. 高频鼠标事件只移动黑点，绘制由限速定时器合并。
        const auto area = output->geometry();
        const int dpr = std::clamp(qCeil(output->scale()), 1, 2);
        m_target = position - area.topLeft();
        if (m_motion && m_area == area && m_dpr == dpr) {
            m_dot->setPosition(position - QPointF(24, 24));
            if (m_timer.interval() > 17) {
                m_timer.start(17);
            }
            return;
        }

        // 3. 首帧始终保留系统指针，等两张纹理都准备好再接管。
        clearScene();
        m_area = area;
        m_dpr = dpr;
        m_motion.reset(lock_cat_new(m_target.x(), m_target.y(), m_scale, dpr, m_orange, m_xiaohei));
        if (!m_motion) {
            return;
        }
        auto *parent = effects->scene()->overlayItem();
        m_cat = std::make_unique<Sprite>(parent);
        m_dot = std::make_unique<Sprite>(parent);
        m_dot->setPosition(position - QPointF(24, 24));
        m_dot->setZ(1);
        m_clock.start();
        advance();
    }

    /**
     * 按桌面引擎的帧率推进小猫。首帧或纹理失败即归还系统指针。
     */
    void advance()
    {
        // 1. 锁屏结束、输出不可用或首次绘制超时都停止接管。
        if (!m_motion || !effects || !effects->isScreenLocked() || !m_dot->isVisible()
            || !m_cat->isVisible()) {
            clearScene();
            return;
        }
        const bool ready = m_dot->prepared && m_cat->prepared;
        if (!ready && (m_hidden || m_clock.elapsed() > 500)) {
            clearScene();
            return;
        }

        // 2. 先提交两张独立画布，再按本屏原点定位小猫。
        const double now = m_timer.isActive() ? m_clock.nsecsElapsed() / 1e9 : 0.;
        Frame frame{};
        if (!lock_cat_step(m_motion.get(), m_target.x(), m_target.y(), m_area.width(), m_area.height(), now, &frame)
            || !m_cat->updateImage(frame.cat, 256, m_dpr) || !m_dot->updateImage(frame.dot, 48, m_dpr)) {
            clearScene();
            return;
        }
        m_cat->setPosition(m_area.topLeft() + QPoint(frame.left, frame.top));
        if (ready && !m_hidden) {
            m_hidden = true;
            Cursors::self()->hideCursor();
        }

        // 3. 动画独立限速，静止或睡觉后随桌面引擎降帧。
        const int interval = qRound(1000. / std::clamp(frame.fps, 1u, 60u));
        if (!m_timer.isActive() || interval != m_timer.interval()) {
            m_timer.start(interval);
        }
    }

    std::unique_ptr<QObject> m_session;
    std::unique_ptr<SceneState, decltype(&lock_cat_free)> m_motion{nullptr, &lock_cat_free};
    std::unique_ptr<Sprite> m_cat;
    std::unique_ptr<Sprite> m_dot;
    QTimer m_timer;
    QElapsedTimer m_clock;
    /** 当前输出范围及以左上角为原点的目标位置，单位为逻辑像素。 */
    Rect m_area;
    QPointF m_target;
    /** 当前画布的像素倍率和桌面小猫的尺寸选择。 */
    int m_dpr = 1;
    float m_scale = 0.78f;
    /** 锁屏开始时读取的毛色，桌面默认黑猫。 */
    bool m_orange = false;
    bool m_xiaohei = false;
    /** 只配对本插件自己的 hideCursor 和 showCursor。 */
    bool m_hidden = false;
};
} // namespace

class LockChasePlugin final : public QQmlExtensionPlugin
{
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QQmlExtensionInterface_iid)
public:
    void registerTypes(const char *uri) override
    {
        qmlRegisterType<LockChase>(uri, 1, 0, "LockChase");
    }
};

#include "LockChase.moc"
