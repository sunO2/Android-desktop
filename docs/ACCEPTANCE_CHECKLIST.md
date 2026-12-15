# 验收清单（Android Desktop 0.1.0）

本清单覆盖本轮交付的功能与自动化验证结果，方便逐项验收。

## 产物位置

| 产物 | 路径 |
|---|---|
| Linux deb | `app/src-tauri/target/release/bundle/deb/Android Desktop_0.1.0_amd64.deb` |
| Linux AppImage | `app/src-tauri/target/release/bundle/appimage/Android Desktop_0.1.0_amd64.AppImage` |
| 安装后的 player sidecar | `app/src-tauri/binaries/player-x86_64-unknown-linux-gnu` |
| 设备端应用元数据 helper | `assets/android-desktop-helper.dex` |
| scrcpy server jar | `assets/scrcpy-server-v4.1.jar` |
| 开发工具页面截图 | `docs/screenshots/ubuntu-tauri-developer-tools.png` |

## 1. 启动与界面

```bash
sudo dpkg -i "app/src-tauri/target/release/bundle/deb/Android Desktop_0.1.0_amd64.deb"
android-desktop
# 或直接运行 AppImage
"app/src-tauri/target/release/bundle/appimage/Android Desktop_0.1.0_amd64.AppImage"
```

- 侧边栏应有 5 项：概览 / 应用目录 / 窗口 / **开发工具** / 设置。
- 调试时可用 `ANDROID_DESKTOP_ROUTE=tools android-desktop` 直接打开开发工具页。

## 2. 应用目录（图标 / 名称 / 版本 / 包名）

1. 连接 Pixel 4（`99161FFAZ00AMH`），打开 **应用目录**。
2. 应显示每个可启动应用的图标、名称、包名和版本（如 `v8.0.80 (3202)`），系统应用带“系统”标记。
3. 切换到“全部应用”应列出系统应用（Pixel 4 约 39 个可启动应用）；“第三方”约 13 个。
4. 搜索框可按名称、包名、版本过滤。
5. 预期日志：`list_apps for <serial>: N app(s), M with icon(s)`。

helper 不可用时会自动回退到 `pm list packages`（仅包名），不影响启动。

## 3. 画面渲染与窗口缩放

1. 从应用目录打开“桌面画布”（勾选 2–3 个应用）。
2. 画面应正常显示（无彩虹噪点/乱码）。
3. 用鼠标拖动任意窗口边缘或角：窗口内画面立即跟随缩放；约 0.3–0.6s 后 Android 应用重新排版填满窗口（例如设置页从双栏变为单栏、列表重新换行）。
4. 双击标题栏最大化、拖到屏幕边缘贴靠：同样触发虚拟显示分辨率调整。
5. 预期日志：
   - `video capture session reset: WxH (client_resized=true)`
   - `video resized for <package>: 960x600 -> WxH`
6. 单窗口模式（应用目录里的“打开”）拖动系统窗口边框同样生效。

## 3.1 桌面启动器与 Dock

1. 在桌面画布底部的 Dock 中，每个已打开应用应显示真实图标和应用名称（等待 1–2 秒 metadata 加载完成，日志出现 `app metadata loaded: N entries`）。
2. 鼠标悬停 Dock 图标：图标放大、出现名称标签、显示高亮底；最小化后图标变暗但保留指示点。
3. 点击 Dock 右侧四宫格按钮或按 `Ctrl+Space` 打开 **App Library（Launchpad 风格）**：
   - 全屏网格显示大图标 + 名称（长名称最多两行），背景为压暗的桌面壁纸；
   - 顶部居中的搜索框支持名称/包名/版本；下方 All / User / System 过滤胶囊显示数量，可点击或按 `Tab` 切换；
   - 应用超过一页时底部出现分页圆点，可用滚轮、PageUp/PageDown 或点击圆点翻页；
   - 方向键在网格中移动，Home/End 跳到首尾，Enter 打开，Esc 或点击空白处关闭；
   - 单击任意图标直接打开/聚焦应用；运行中的应用图标下方有蓝色小圆点。
4. 从启动器打开已在运行的应用会聚焦原窗口；已结束的会话再次打开会重启。

## 4. 音频与剪贴板

- **Pixel 4 / Android 13**：桌面画布只由第一个打开的窗口播放设备音频（Opus/libopus），关闭该窗口后下一个打开的应用可接管；剪贴板双向同步。
- **redroid / 模拟器**：设备没有 AudioRecord 时会自动重试无音频会话并继续画面/输入，不再闪退。日志中会看到 `retrying without audio` 或 `server reported an audio configuration error`。
- 同样工作于单窗口模式。

## 4.1 UI 3D 层级预览

1. 在桌面画布/单窗口中打开并聚焦一个应用（如“设置”）。
2. 点击侧边栏 **UI 3D**，稍等 1–3 秒：顶部摘要应显示 **Android View 树 · 包名 · 宽×高 · N 个节点 · 深度 M**（若设备不支持 `dumpsys activity top` 的 View Hierarchy 则回退显示“无障碍树”，属预期降级）。3D 图层使用真实 Android View 的类名、嵌套深度和可见边界（DecorView → LinearLayout → … → TextView/ImageView 等）。
3. 实际 View 内容：每个 View 图层都应显示自己的真实渲染画面裁切（叶节点不透明，容器层为半透明幽灵效果；选中的容器显示完整内容）；最底层保留整窗原生画面。虚拟屏应用由 player 本机回环快照提供，手机主屏应用回退 `adb screencap`。
4. 3D 呈现：有 GPU/WebGL 时右上角徽标显示 **WebGL 真 3D**（带厚度和描边的立体薄板、水平网格地面、柔光、左侧 **D0…Dn 深度标尺**、选中路径连线）；WebGL 不可用时自动降级为 **CSS 3D 降级**。
5. 拖动 3D 视图可旋转；右键拖动平移；滚轮缩放；拖动“层间距”滑块可展开/压缩层级（WebGL 下平滑动画，范围 10–150 单位）；双击视图或“重置视角”恢复默认角度。每层薄板厚度应明显增加（5–7.4 单位）。右下角应显示“N 层 · 深度 M”。
6. 抓取后默认不选中任何图层，完整 3D 分层视图保持可见。**左键**点击任意 3D 图层或右侧“层级树”中的节点：选中层出现白色高亮描边和标签，所有未选中图层明显淡化；再次左键点击同一图层或其树节点应恢复全部图层。
7. **右键**点击 3D 图层或树节点：应进入子树隔离，只保留选中层及其所有后代，右下角层级数变为“可见 / 总数 层”，工具栏按钮变为“退出隔离”；点击“退出隔离”应立即恢复全部层级。右键拖动仍应执行平移而不是隔离。右侧“节点属性”应更新真实 View 类名、文本、资源 ID、边界、深度与标记，并显示该图层在原生画面中的裁切预览。悬停图层应出现类名/尺寸/深度提示。顶部“原生画面”按钮可切换是否显示底层截图和全部 View 纹理。
7. 抓取的是当前活跃窗口（虚拟屏或手机屏幕）；若当前是桌面/锁屏，先聚焦目标应用后重新点击“抓取 UI 层级”。可在层级树筛选框输入类名/文本/ID 过滤。

## 4.2 性能测试

1. 点击侧边栏 **性能测试**：包名输入框应自动带出应用（可从应用目录下拉补全）；点击 **开始监控** 后应显示启动 Activity、UID、`gfxinfo` 已重置和采样计数。
2. 等待 3–5 秒：上屏 FPS/渲染 FPS、卡顿率、应用/整机 CPU、PSS/RSS 内存、电池电量/温度/电压卡片应有数值；帧率（渲染/上屏双曲线）、卡顿/CPU、功耗三条曲线应开始绘制；采样明细表应有记录。SurfaceFlinger 图层可用时摘要区应显示图层名，FPS 卡片副标题应显示上屏/渲染/刷新率；FPS/卡顿率按采样窗口增量变化，P50/P90/P99 为重置以来累计值。界面静止导致某窗口无新帧时，该采样点应显示“静止”/断点而不是 0 FPS，曲线不应出现虚假下跌，累计 gfxinfo 数据仍保留。
3. 点击 **Copy CSV** 应把全部采样和启动历史复制到剪贴板（CSV 表头以 `seq,elapsed_s,render_fps,display_fps` 开头）。
4. 停止监控后分别点击 **冷启动测试** 与 **温启动测试**：冷启动应先 `force-stop` 再 `am start -W`，温启动先按 Home 再启动；把 Runs 设为 3 或 5 后按钮应连续执行并显示进度，结果卡片应显示中位数和 min/max；每次结果应显示 TotalTime、WaitTime、LaunchState（COLD/WARM/HOT）和 Activity，并写入最近启动列表。
5. 功耗每 5 个采样读取一次 `batterystats`；短时间测试的 mAh 分辨率较粗，建议至少运行 1 分钟后比较；若设备不支持 `batterystats` 或无 UID 数据，功耗卡片显示占位符，其他指标仍应正常。
6. 采样间隔切换为 0.5/1/2 秒应生效；**清空** 应删除采样与启动结果（监控中则重置基线继续采样）。

## 5. 开发工具页

### 5.1 设备信息

打开开发工具页自动加载。Pixel 4 应显示：

- Google Pixel 4 · Android 13 · API 33
- user build / arm64-v8a
- 1080x2280 · 440 dpi
- 安全补丁、电池（电量/状态/温度）、数据分区可用/总计
- 连接方式（USB ADB / 无线 ADB）、序列号

### 5.2 无线 ADB

1. 手机：开发者选项 → 无线调试。
2. 填写“主机 / IP”，点击 **连接**（端口 5555，或调试界面的端口）。
3. 如需配对：填写配对端口与 6 位配对码，点击 **配对并连接**。
4. 成功后设备列表自动刷新，连接方式显示“无线 ADB”；可点击“断开”。

### 5.3 Logcat

1. 点击 **刷新**，显示最近 300 行（可调 100–5000 行）。
2. 填写包名（如 `com.tencent.mm`）后刷新，只显示该进程日志；应用未运行时显示提示文字。
3. 最低级别 V/D/I/W/E/F 生效。
4. **自动刷新** 每 2.5s 拉取一次；**复制** 复制到剪贴板；**清空** 清空设备 logcat 缓冲。

### 5.4 应用操作

填写包名（支持下拉选择）：

- **查看信息**：显示 `versionCode`/`versionName`、minSdk/targetSdk、codePath、dataDir、安装来源、更新时间。
- **强制停止**：执行 `am force-stop`。
- **拉取 APK**：把 base APK 保存到 `~/Downloads/<package>.apk`。
- **清除数据**：需要点击两次确认（按钮变为“确认清除数据”）。
- **安装 APK**：填写本机 `.apk` 路径后点击安装。
- **设备截图**：保存 PNG 到 `~/Pictures/Android Desktop/android-desktop-<serial>-<ms>.png`。

## 6. 自动化验证

```bash
# 全部 Rust 测试（168 个，无设备即可运行）
cargo test --workspace --locked
(cd app/src-tauri && cargo test --lib)

# Clippy（-D warnings）
cargo clippy --workspace --all-targets -- -D warnings
(cd app/src-tauri && cargo clippy --all-targets -- -D warnings)

# 前端类型检查与构建
(cd app && npx tsc --noEmit && npm run build)

# 可选：真实设备上的开发工具命令冒烟测试
ANDROID_DESKTOP_TEST_SERIAL=99161FFAZ00AMH \
  cargo test -p scrcpy-engine --test device_tools -- --nocapture
```

本轮已验证：

- 168 个 Rust 测试通过（player 61、audio/clipboard 44、engine 46 + device smoke 2、Tauri 15）。
- 前端构建与 headless 浏览器交互测试通过（开发工具页设备信息、无线连接、logcat 刷新、应用信息、截图调用）。
- Pixel 4 与 redroid 均验证：画布缩放、单窗口缩放、无音频自动回退、应用图标/版本/包名。
- 安装包内包含 `resources/android-desktop-helper.dex`（SHA-256 与源文件一致）与 `scrcpy-server-v4.1.jar`。

## 7. 已知限制

- 安装包未签名；Windows/macOS 构建、签名与公证尚未完成。
- 无线配对需要 Android 11+ 且手机与电脑同一局域网。
- 仅拉取/安装单个 APK（base.apk）；App Bundle 的 split APK 不完整。
- 通用文件传输、通知转发、自动重连尚未实现；会话意外结束会显示“Session ended”，可从 Dock/启动器重新打开应用。
- 系统应用是否计入“第三方”由 `FLAG_SYSTEM`/`FLAG_UPDATED_SYSTEM_APP` 判断，部分预装更新应用可能归为系统应用。
