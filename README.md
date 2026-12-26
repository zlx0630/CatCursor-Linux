# 猫猫光标 · Linux 版

[SpaceX-Vision/CatCursor](https://github.com/SpaceX-Vision/CatCursor)（macOS 菜单栏 / Windows 托盘里的猫猫光标）的 Linux 移植。
小猫追着鼠标（红点）跑，点击时挥爪，拖动时推毛线球，停久了会坐下、趴下、最后睡着。

只在本机处理鼠标位置 / 点击 / 滚轮，用于动画显示，不保存也不上传。

## 支持范围

| 桌面 | 状态 |
| --- | --- |
| KDE Plasma 6 · Wayland（KWin） | **主要目标**，已实测（Plasma 6.8 / Qt 6.12 / KWin 6.8） |
| X11（任意 WM） | 有实现（`QCursor` 取位置），未在本机实测 |
| GNOME / Hyprland / Sway 等 Wayland 合成器 | 不支持：拿不到全局指针位置 |

## 实现方式

上游把渲染做成纯 Canvas 2D 的 `cat.js` / `yarn.js`，宿主是原生外壳（macOS WKWebView / Windows WebView2）。
Linux 版**直接复用上游渲染代码**（`web/cat.js`、`web/yarn.js` 原封不动，`web/desktop.js` 做了最小改动），外壳换成：

- **Qt 6 + QtWebEngine + LayerShellQt**：每个输出一块**透明、点击穿透、Overlay 层**的 layer-shell 窗口。
  窗口只有一个小方块（≤700×700）而不是全屏，跟着猫移动，避免全屏透明表面的合成开销。
- **红点**：用独立的 48×48 原生 QML 小窗口贴在指针上（上游是原生 NSView / WinForms 绘制的）。
  注意：KWin 对 layer-shell 表面的 **margin 是以 work area（输出减去面板占用的区域）为原点**的（本机 workArea 原点 (6,43)），
  普通 `exclusiveZone=0` 会让所有覆盖层窗口整体偏移面板高度 → 红点不在真指针上、点击看似“落在猫头”。必须 `setExclusiveZone(-1)`
  （overlay 层忽略独占区），margin 才以输出左上角为原点。
- **指针位置**：Wayland 没有公开的全局指针坐标。装了 `kwin-effect` 插件时由插件在 KWin 内监听 `Cursor::posChanged`，
  事件驱动地推 D-Bus 信号（`/catcursor org.catcursor.PointerBridge.Pos`，无轮询，红点跟手）；插件不在时退回运行时加载的
  KWin 脚本轮询 `workspace.cursorPos` 每 16ms 推一次（实测滞后 ~20–30ms；脚本在本进程停止应答约 5 秒后自卸载，不会残留）。
- **点击 / 拖动 / 滚轮**：从 `/dev/input/event*` 直接读鼠标按键和滚轮（需要权限，见下），
  拖动/毛线球的判定逻辑与上游一致（左键按下 + 位移 ≥ 3 px）。
- **隐藏系统箭头 + 事件驱动指针流**（可选，KWin 特效插件 `kwin-effect/`）：CatCursor 运行时经 KWin 的 Effects D-Bus 接口按需 `loadEffect("kwin_effect_catcursor")`；插件靠心跳文件决定光标隐/显（不修改 kwinrc、不碰光标主题），并用 `Cursor::posChanged` 事件推送指针坐标。
- **托盘菜单**（`QSystemTrayIcon`）：暂停/恢复、低占用模式（60 帧）、只剩红点（隐藏系统箭头）、黑猫/橘猫、小/中/大、退出。设置存在 `~/.config/catcursor/catcursor.conf`。

## 与上游的差异 / 已知限制

1. **隐藏系统箭头靠可选的 KWin 特效插件**（`kwin-effect/`，默认启用）。Wayland 协议没有“客户端隐藏硬件指针”的接口，只能让 KWin 自己隐藏：CatCursor 每 0.5 s 刷新心跳文件 `$XDG_RUNTIME_DIR/catcursor-hide-cursor`，插件看到文件新鲜（≤2 s）就调用 `effects->hideCursor()`（KWin 的隐藏计数器，不碰光标主题）；暂停、退出、甚至崩溃（心跳过期 2 s）都会自动把箭头还回来。托盘有「只剩红点（隐藏系统箭头）」开关。**没装插件也能用**，只是箭头和红点并存。插件是配对的 C++ ABI，KWin 升级后要重编（`kwin-effect/install.sh`）。
2. **点击/滚轮动画需要读 `/dev/input`**（只用位置和按钮状态，不读键盘内容）。默认无权限，见「权限」。
3. **触摸板轻触（tap-to-click）不触发挥爪**：libinput 在合成器里生成点击，不出现在 evdev 事件里；按触摸板实体键可以。
4. 上游的「始终保留系统指针」「远程输入检测（向日葵/UU/TeamViewer）」在 Linux 没有对应需求，未移植。
5. 渲染在 Chromium 里跑，常驻内存约 **400 MB**（与同类 QtWebEngine 透明覆盖层一致），不是轻量实现。
6. 触屏、多指手势、多显示器热插拔未验证（每个输出首次进入时才创建覆盖层）。

## 实测数据（本机：2560×1600@60Hz，Mesa/NVIDIA，Plasma 6.8 Wayland）

| 状态 | CPU（单核百分比） |
| --- | --- |
| 猫清醒 / 追指针（60 fps） | ≈ 36 %（渲染进程 ~27 %，Qt 主进程 ~9 %） |
| 猫睡着（自动降到 12 fps） | ≈ 11 % |
| 每帧 JS 绘制耗时 | ≈ 2.5–3 ms |

默认让 Chromium 走软件合成（`--disable-gpu`）：本机 NVIDIA+Wayland 下硬件路径会回退到进程内 Vulkan，主进程 CPU 从 9 % 涨到 19 %。
可用 `QTWEBENGINE_CHROMIUM_FLAGS` 覆盖。

## 构建依赖（Arch / Manjaro）

```bash
sudo pacman -S --needed base-devel cmake ninja qt6-base qt6-declarative qt6-webengine qt6-webchannel layer-shell-qt
```

Debian/Ubuntu 对应包：`qt6-base-dev qt6-declarative-dev qt6-webengine-dev libqt6webchannel6-dev qt6-wayland layer-shell-qt-dev`（包名以发行版为准）。

## 构建与安装

```bash
./install.sh              # 构建并安装到 ~/.local/bin/catcursor + .desktop + 图标
./install.sh --autostart  # 同时写入 ~/.config/autostart 开机自启
```

只构建不安装：`cmake -S . -B build -G Ninja && ninja -C build`，产物 `build/catcursor`。

### 隐藏系统箭头（可选 KWin 特效）

```bash
./kwin-effect/install.sh    # 按当前运行中的 KWin 版本拉源码编插件，pkexec 装到 /usr/lib/qt6/plugins/kwin/effects/plugins/
```

Arch/Manjaro 的 kwin 包不带开发头文件，所以 `build.sh` 会按 `kwin_wayland --version`（6.8.4）从 download.kde.org 取**同版本**源码到 `~/.cache/catcursor-kwin-effect/` 只拿头文件，插件链接系统 `libkwin.so`。
插件通过 `pluginId` 命名为 `kwin_effect_catcursor`，效果工厂 IID 必须与 KWin 版本一致（`org.kde.kwin.EffectPluginFactory6.8.4`），KWin 升级后重跑 `kwin-effect/install.sh` 即可。卸载：删掉那个 `.so`。

开发注意：KWin 进程内 Qt 会按**文件路径**缓存已加载过的插件二进制/元数据，热替换同名 `.so` 后 `unloadEffect`+`loadEffect` 仍会跑旧代码——改插件后要么换文件名测试、要么注销重登（或重启会话）后再用同名文件。

验证（本机实测过）：

- 启动应用 → 日志 `KWin cursor-hide effect active`，`journalctl --user _COMM=kwin_wayland` 出现 `cursor hidden (CatCursor is running)`；
- 暂停 / 干净退出 → 心跳文件被删 → `cursor shown`；
- `kill -9` 应用 → 2 s 内心跳过期 → `cursor shown`（崩溃不会把光标弄丢）。

调试：`CATCURSOR_DEBUG=1 catcursor` 会在 journal 里输出帧率/绘制耗时（`journalctl --user -f | grep catcursor`）。

## 权限（点击/滚轮动画）

默认只有指针跟随和睡觉。要触发点击挥爪、拖动毛线球、滚轮反应，需要让当前会话能读鼠标事件：

```bash
sudo cp dist/70-catcursor-input.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=input
```

规则只是给鼠标/触摸板设备加 `uaccess` 标签（systemd-logind 授予当前活动会话用户读权限，不需要重启/重新登录、不影响其他用户）。
不想改 udev 规则的话，`sudo usermod -aG input $USER` 后重新登录也可（权限范围更大，不推荐）。

启动日志里 `no readable /dev/input/event* mouse devices` 就说明权限还没到位。

## 目录结构

```
src/main.cpp        应用、托盘、指针状态机（移植自 main.swift 的 move()/menu()）
src/overlay.*       layer-shell 透明窗口（Canvas 视图 + 红点小窗）、WebChannel 桥
src/input.*         evdev 读鼠标按键/滚轮 + KWin 脚本推送指针坐标（X11 走 QCursor 轮询）
kwin/position.js    注入 KWin 的指针位置脚本
qml/Overlay.qml     承载上游页面的 WebEngineView 窗口
qml/Laser.qml       红点（24 px 同心圆）
web/cat.js, yarn.js 上游渲染代码（MIT，未改动）
web/desktop.js      上游宿主胶水，改为小视口 / 世界坐标由原生提供
web/glue.js         QWebChannel 胶水（替代 webkit.messageHandlers）
kwin-effect/        隐藏系统箭头的 KWin 特效插件（build.sh 按本机 KWin 版本取头文件编译）
dist/               .desktop、udev 规则
```

## 许可

MIT（见 `LICENSE`）。`web/cat.js`、`web/yarn.js` 及其衍生改动来自 [SpaceX-Vision/CatCursor](https://github.com/SpaceX-Vision/CatCursor)（MIT）。
