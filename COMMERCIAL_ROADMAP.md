# Android Desktop — 商用化路线图

目标：从“能跑的 PoC”变成可交付的商用产品：
**任何品牌 Android + Windows/macOS/Linux 主机，通过 USB ADB 扩展 Android 桌面，不依赖 Shizuku/root。**

---

## 1. 商用必须满足的 P0 能力

| 领域 | 要求 | 当前状态 |
|---|---|---|
| 安装 | Windows MSI/EXE、macOS DMG、Linux deb/AppImage；player 作为 sidecar 一起安装 | Linux deb/AppImage 完成；Windows/macOS 未完成 |
| 首次使用 | 设备连接向导、USB 调试授权、无线调试配对、失败诊断 | 未完成 |
| 设备管理 | 多设备、断线重连、设备能力探测、兼容性提示 | 部分 |
| 桌面 | 多 App 窗口、Dock、启动器、缩放/贴靠/最大化、布局持久化 | 已实现；缩放窗口会同步调整 Android 虚拟屏分辨率并重排 |
| 性能 | 1080p30 稳定、输入延迟可接受、空闲低 CPU、3–5 App | 已优化；Xvfb 下 1 App + 音频约 2% CPU，待真机基准 |
| 音频 | Opus 解码/播放、音量/设备路由 | 已实现（Linux libopus；其他平台纯 Rust 回退，CPU 偏高） |
| 内容 | 剪贴板双向、文件传输、通知、应用元数据 | 剪贴板、应用图标/名称/版本已实现；文件/通知未完成 |
| 可靠性 | 会话生命周期、异常恢复、崩溃日志、自动重连 | 会话清理 + 本地崩溃日志完成；自动重连未完成 |
| 安全 | ADB 本地限定、server hash、日志脱敏、权限最小化 | hash/CSP/adb allowlist/空 capability 完成；日志脱敏未完成 |
| 合规 | scrcpy/SDL/OpenH264/fontdue 许可、隐私政策、GPL 隔离 | 部分 |
| 质量 | 单测/集成测试/CI、20+ 机型矩阵、安装包冒烟 | 168 个 Rust 测试 + Linux 安装包冒烟通过；机型矩阵未完成 |
| 开发工具 | 设备信息、Logcat、无线 ADB、应用检查/停止/清数据、APK 拉取/安装、截图、UI 3D 层级预览、启动/帧率/卡顿/CPU/内存/功耗测试 | 已实现 |
| 体验 | 统一视觉、中文/英文、空状态/错误状态、设置 | 部分 |

---

## 2. 架构与文件所有权

```
android-desktop/
├─ crates/scrcpy-engine/     # ADB / scrcpy 协议 / 会话；兼容性探测
├─ crates/player/            # 解码、输入、桌面合成器、音频
│  ├─ src/desktop.rs         # 桌面 UI/窗口管理（单一 owner）
│  ├─ src/audio.rs           # 音频：libopus/纯 Rust 回退、抖动缓冲
│  └─ src/clipboard.rs       # 剪贴板/设备消息
├─ app/                      # Tauri 控制面 + 安装包
│  ├─ src/                   # UI（单一 owner）
│  └─ src-tauri/             # 命令、sidecar、设置
├─ scripts/                  # sidecar/安装包/测试脚本
├─ docs/                     # 用户文档、兼容性、许可
└─ .github/workflows/        # CI
```

**并行工作流（互不覆盖文件）**

1. **Desktop/性能/视觉**：`crates/player/src/desktop.rs`、`chrome.rs`、`text.rs`
2. **音频/剪贴板**：`crates/player/src/audio.rs`、`clipboard.rs`、`scrcpy-engine` 协议扩展
3. **Tauri 产品化**：`app/src-tauri/`、`scripts/`、安装包/sidecar
4. **Tauri UI/UX**：`app/src/`、`app/index.html`、`app/styles.css`
5. **质量/兼容/合规**：`docs/`、`compatibility/`、`.github/workflows/`、许可证

---

## 3. 发布门槛（1.0）

- 安装包在三平台可安装、可卸载、可升级。
- 首次连接成功率 > 80%（目标机型）。
- 3 个 App + Dock 稳定 30 分钟，无崩溃/断连。
- USB 输入延迟 < 80 ms；Wi-Fi < 180 ms（1080p30）。
- 空闲 CPU < 15%；3 App 播放 CPU 可接受（目标机型）。
- 支持机型数据库覆盖 20+ 机型，明确“可用/部分可用/不支持”。
- 音频、剪贴板、文件传输可用。
- 许可/NOTICE/隐私政策齐全；无 GPL 代码混入闭源部分。
- 崩溃率 < 1%、ANR < 0.5%，有崩溃日志与诊断导出。

---

## 4. 关键风险

- OEM 限制 freeform/虚拟屏/后台保活。
- Android 16 QPR2+ 虚拟屏 freeform 回归（需 `wm set-display-windowing-mode`）。
- ADB 授权/无线调试 UX。
- 多路解码的 CPU/发热。
- DRM/银行 App 黑屏。
- Tauri/WebKit 在 Linux 的打包与渲染差异。
- 许可证（scrcpy Apache-2.0；SDL zlib；OpenH264 BSD；fontdue MIT；DejaVu 字体许可）。
