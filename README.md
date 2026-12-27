# 猫猫光标 · Linux 版

[SpaceX-Vision/CatCursor](https://github.com/SpaceX-Vision/CatCursor) 的 Linux 移植。猫会跟着带细白边的黑点走、跑，保持一段距离，点击时靠近挥爪，拖动时推毛线球，滚动时翻滚，静止后坐下、趴下和睡觉。启动、恢复或跨屏创建新图层时，猫会坐下，额头的等待指示器转一圈（约 0.8 秒）。点击、拖动和滚轮可立即打断。托盘可切换黑猫或橘猫、三档大小、低占用模式、系统箭头及暂停状态。

主程序用 Rust 实现，直接向桌面提交透明像素缓冲区，运行时无需 QtWebEngine、浏览器或 Node.js。KDE 上的可选 KWin 特效仍使用 C++。鼠标事件用于本地动画，应用不保存或上传输入记录。

## 构建和安装

需要近期的稳定版 Rust、Cargo 和系统链接器。首次构建需要下载 Cargo 依赖。Arch / Manjaro 可用 `sudo pacman -S --needed base-devel rust`，已有 rustup 环境可直接使用现有工具链。

```bash
cargo build --release --locked
./target/release/catcursor
```

安装时默认写入 `~/.local/bin` 和 `~/.local/share`，可用 `PREFIX` 指定安装前缀。确保安装的 bin 目录在桌面会话的 PATH 中。已经运行的实例请从托盘退出后再启动新版。

```bash
./install.sh
# 如需同时启用登录自启，改用下面的命令
./install.sh --autostart
```

保留原有 `~/.config/catcursor/catcursor.conf` 的设置和 `io.github.catcursor.desktop` 启动项。启动时可加 `--low-power` 临时启用低占用模式。活动时跟随显示器刷新率，低占用模式上限 60 FPS，静止待机和坐姿降至 30 FPS，睡眠上限 12 FPS。黑点随指针独立更新。

## 桌面支持

| 会话 | 指针和显示 |
| --- | --- |
| KDE Plasma 6 / Wayland | 通过 KWin 获取全局指针位置。使用 layer-shell 和 xdg-output，空输入区域保证点击穿透。 |
| X11 | 通过 X11 根窗口查询指针，需要合成器、32 位 ARGB、Shape 和 RandR。系统箭头保留。 |
| 其他 Wayland 桌面 | 缺少 KWin 全局坐标接口，暂不支持。 |

### KWin 可选插件

已有同版本的 `kwin_effect_catcursor` 可直接复用。未安装时使用 KWin 脚本每 16 毫秒查询位置，保留系统箭头。插件通过 D-Bus 推送指针位置，并允许只显示黑点。插件心跳中断时主程序会退回脚本。

Arch / Manjaro 上构建插件需要 CMake、Ninja、curl、Qt 6、KF6 Config、CoreAddons 和当前版本的 KWin。下列脚本按 `kwin_wayland --version` 下载同版本源码作为头文件，链接系统 libkwin，使用 pkexec 安装到系统插件目录。

```bash
./kwin-effect/install.sh
```

插件依赖 KWin 的 C++ ABI，KWin 升级后需要重新构建。已加载的同名二进制可能被 KWin 缓存，替换后可注销再登录。主程序按需加载插件，不改 kwinrc 或光标主题。插件会留在 KWin 进程中，继续通过会话总线发送坐标。主程序监听 KDE 锁屏状态。锁屏时撤下小猫和替代指针，并归还系统箭头。解锁后收到新坐标再重建图层。主程序只在确认解锁、替代指针已提交且插件坐标流有效时刷新 `$XDG_RUNTIME_DIR/catcursor-hide-cursor`。暂停或正常退出会清除心跳，异常退出后插件约 2 秒恢复系统箭头。

### KDE 锁屏追逐（可选）

锁屏时，桌面程序照常撤下图层。可选的 `catcursor-lock` 模块在 KWin 内复用同一套追赶动作、毛色、大小和黑点画布。它只在锁屏时跟随鼠标位置，不接收按键、点击或密码。黑点跟手，小猫独立追赶。锁屏页隐藏指针时暂停绘制，解锁后销毁场景。模块独立于桌面托盘的暂停开关，不改系统光标主题，也不作用于开机登录页。

需要与运行中 KWin 匹配的 6.8 系列开发文件、Qt 6、CMake、Ninja 和 Rust。原生模块运行在合成器内，先在隔离会话测试。首次安装到当前用户后，在系统设置的 KWin 脚本中启用「锁屏猫猫光标」。

```bash
cmake -S kwin-effect/lock -B build/lock -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$HOME/.local"
cmake --build build/lock
cmake --install build/lock --strip
```

KWin 版本变化时模块会停止加载，重新构建前使用系统指针。关闭脚本或在 CatCursor 设置里保留系统指针，下一次锁屏就不会接管。升级前先停用脚本，避免覆盖正在使用的动态库。

### 转晕和撒娇

在同一屏幕内松开鼠标按键，快速连续画两三圈，或来回大幅甩动鼠标，猫会原地转圈、冒星星、晕倒，再爬起来追黑点。动作持续约 3.6 秒，期间黑点仍跟随鼠标，点击、滚轮和音量变化不会打断。恢复后有 1.2 秒冷却时间。

小幅、均匀地来回轻摇会触发撒娇，出现爱心和呼噜波纹。把鼠标移开可提前结束撒娇。

### 点击和滚轮

没有鼠标设备读取权限时仍可跟随和睡觉。启用挥爪、毛线球和滚轮动画时，可将仓库里的 udev 规则装到系统，给当前活动会话授予鼠标和触摸板事件读取权限。

```bash
sudo cp dist/70-catcursor-input.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=input
```

应用会重新探测新设备和权限变更。触摸板轻触由 libinput 合成，通常不会产生 evdev 鼠标键事件。左键、右键和中键分别触发左爪、右爪和双爪拍击。走跑中可以挥爪和连击，远距离冲刺时先靠近目标再拍。按住左键并移动至少 3 个逻辑像素会进入拖拽。猫追上毛线球后用双爪抓住，放开时球会按松手速度滚动、反弹并淡出。

### 动作与交互开关

托盘菜单的「动作与交互」子菜单可独立开关六项增强行为，设置会保存到 `~/.config/catcursor/catcursor.conf`：

- **眼耳尾微动作与肉垫**：清醒状态下随指针速度放大瞳孔并绘制高光，随机眨眼、抖耳、尾尖滞后摆动与静止呼吸起伏；挥爪、翻滚、飞扑和翻肚皮时露出粉色肉垫。
- **捕猎与飞扑**：缓慢移动后停下会触发蹲下蓄力、腾空飞扑；落点在起跳时锁定，目标移开会表现为扑空。
- **随机待机动作**：坐稳后随机舔爪、洗脸或伸懒腰，收势后继续原来的趴下和睡眠流程。
- **松手后追球**：快速甩出毛线球后猫会主动追球并挥爪回拍两次；明显移动指针、点击、滚轮或关闭开关会立即结束追球并让毛线球平滑淡出。
- **抚摸互动**：鼠标在猫头附近轻柔来回蹭会眯眼冒爱心、呼噜、翻肚皮露肉垫，持续太久会被轻轻拍开。
- **趣味彩蛋（生气/追蝶/喷嚏/做梦）**：短时间内连续转晕会炸耳生气并冒出怒气符号；闲置时随机追蝴蝶、打哈欠、原地踩奶、后脚挠耳朵或打喷嚏；睡觉时偶尔做梦抽动爪子。

### 音量动画

默认音频输出的音量或静音状态改变时，猫会张嘴并显示 MEOW! 气泡和音符，持续约 1.1 秒。连续调节时动画会延续。动画不播放声音，不读取键盘或音频内容。暂停和拖动毛线球时不触发。

需要 PulseAudio 或 PipeWire 的 PulseAudio 兼容服务，以及支持 `get-default-sink` 的 `pactl`（Arch / Manjaro 为 `libpulse`，Debian / Ubuntu 为 `pulseaudio-utils`）。后台通过 `pactl subscribe` 接收通知，合并 80 毫秒内的输出变化。初次采样和切换设备只记录当前状态。缺少命令时其他动画仍可用，音频服务中断后每 5 秒重试连接。

## 实现和验证

- `src/main.rs` 处理单实例、输入队列、跨屏切换和绘制调度。只保留当前屏幕的猫、黑点和毛线球图层。
- `src/input/`、`kwin/position.js` 和 `kwin-effect/` 负责鼠标按键、滚轮、音量通知及指针坐标。脚本只用于 KWin 回退。
- `src/display/` 实现 Wayland 和 X11。Wayland 图层的独占区域设为 -1，避免桌面面板引入坐标偏移。
- `src/gesture.rs` 识别折返和快速画圈，`src/chase.rs` 计算速度预测、转身和急停。
- `src/motion.rs` 调度基础动作和过渡，`src/layers.rs` 叠加拍击、抓球、发声、视线和身体惯性，`src/gait.rs` 处理步幅、腾空、落爪与补步。
- `src/details.rs`、`src/hunt.rs`、`src/rest.rs`、`src/pet.rs` 和 `src/easter.rs` 分别实现微动作细节、捕猎飞扑、坐姿随机待机动作、抚摸互动以及待机/睡眠彩蛋。
- `src/cursor.rs` 与 `src/interact.rs` 实现单套猫系多形态指针及对应的活态三维骨架互动：默认保留液态小黑点（移动顺速拉长并带融球小副滴、急停 Q 弹回弹、点击泛轻圈、捕猎微颤、抚摸/撒娇转暖粉，左右点击原地挥爪不再前扑）；`Text` 为修长暖焦糖烤小鱼干，猫原地盯住流口水并在脚下汇出随时间扩大的水潭（`Prop::Drool`，移开后清零，抑制飞扑与入睡，点击鱼干轻弹躲闪、猫原地单爪伸出偷够不到再委屈撇耳舔嘴甩尾）；`Pointer` 为迷你七星瓢虫，猫下腰翘臀扭屁股死盯目标，左键保留双爪飞扑按住并轻跳回退、右键歪头逗弄；`Wait` 为旋转迷你毛线团并让猫盯球交替轻拨（点击双爪急拍催促）；`NotAllowed` 为迷你小黄瓜并让猫惊吓炸毛弓背（`Prop::Spook`，点击原地惊跳摇头拒绝）；`Resize` / `Move` 时双爪扒边随拖动发力（点击用力扒紧蓄力）。从正下方纯背影进入 `Text` / `Pointer` / `NotAllowed` 时会沿安全外弧就近侧移到 3/4 侧身位；向上停稳顺势斜刹至侧身位，原地转身采用“先回头看 + 小碎步带身”表现且零漂移；滚轮统一触发抬头/低头眼神跟随与双前爪交替帮划（背身时原地转向前侧且不吵醒睡猫）。安装新版 `kwin-effect` 并注销重登后，插件通过 `/catcursor` `org.catcursor.PointerBridge.Shape` 推送实时光标形状。
- `src/rig.rs` 和 `src/rig/solve.rs` 在每帧混合局部姿态后求解三维关节。`src/paint.rs` 和 `src/paint/face.rs` 使用 tiny-skia 绘制。轮廓、遮挡细边、阴影和条纹与原版 Canvas 仍有细微差异。
- `src/yarn.rs` 计算毛线球旋转、尾线、反弹与淡出。`src/tray.rs` 管理托盘和用户偏好。

`assets/cat.rig` 包含 16 个动作的局部姿态和左右挥爪各一组侧身样本。走跑每周期 288 段，挥爪每周期 100 段，其他动作每秒至少 120 段，运行时插值。仅在更新上游骨架资源时需要 Node.js 执行 `node tools/export-rig.cjs`。仓库保留上游 `web/cat.js` 作为导出源，`web/yarn.js` 作为物理轨迹对照。两个 JS 文件均不参与主程序构建和运行。

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
CATCURSOR_DEBUG=1 ./target/release/catcursor
```

鼠标悬停在托盘图标上可查看帧率、最慢帧间隔和平均绘制耗时。每个统计周期先预热 0.5 秒，再采集约 3 秒。调试模式会记录动作切换，并约每 3 秒在标准错误输出当前动作及该时间段的平均绘制帧率。检查睡眠帧率时等待完整的睡眠采样周期。

## 许可

MIT，见 [LICENSE](LICENSE)。猫咪关节数据、原始动画和毛线球算法来自 [SpaceX-Vision/CatCursor](https://github.com/SpaceX-Vision/CatCursor)（MIT）。
