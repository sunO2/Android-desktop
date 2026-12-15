# 界面与投屏截图

> 全部为本机 Ubuntu 22.04 + Xvfb 下由 release 构建（deb 安装包内二进制）实际截取，连接设备为 Pixel 4（Android 13）与 redroid（Android 12）。

## 控制端界面（Android Desktop）

| 文件 | 内容 |
|---|---|
| `app-ui-overview.png` | 概览页：设备状态、已连接设备卡片、会话统计 |
| `app-ui-apps.png` | 应用目录：图标、名称、版本、包名、系统标记与搜索/过滤 |
| `app-ui-tools.png` | 开发工具页：设备信息、无线 ADB、Logcat、应用操作 |
| `app-ui-settings.png` | 设置页：显示/应用窗口/码率帧率/语言/工作区/关于 |

## 投屏与桌面画布（player）

| 文件 | 内容 |
|---|---|
| `casting-desktop-canvas.png` | Pixel 4 桌面画布：设置、时钟、联系人 3 个应用窗口 + 壁纸/状态栏/Dock |
| `casting-single-window.png` | Pixel 4 单窗口模式：设置应用在独立原生窗口中 |
| `casting-redroid-canvas.png` | redroid Android 12 桌面画布：设置、时钟 2 个窗口（无音频自动降级） |

## 桌面启动器与 Dock

| 文件 | 内容 |
|---|---|
| `desktop-launcher.png` | Launchpad 风格 App Library：全屏网格、真实应用图标、两行名称、分页圆点、搜索框与 All/User/System 过滤 |
| `desktop-dock.png` | 优化后的 Dock：真实应用图标、指示点、四宫格 App Library 按钮 |

## UI 3D 层级预览

| 文件 | 内容 |
|---|---|
| `perf-lab.png` | 性能测试页面：应用启动/帧率/卡顿/CPU/内存/功耗实时监控、曲线与采样明细 |
| `ui-3d-inspector.png` | UI 3D 层级页面：当前活跃应用（Pixel 4 设置）的 3D 爆炸分层视图、节点属性与层级树 |

## 历史参考

- `ubuntu-desktop-canvas-framed.png`：带说明边框的桌面画布截图
- `ubuntu-player-window.png`、`ubuntu-window-resize.png`、`ubuntu-dock-launcher.png` 等早期阶段截图
