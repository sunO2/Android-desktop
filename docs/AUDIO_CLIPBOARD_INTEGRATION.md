# 音频与剪贴板集成指南 (Audio & Clipboard Integration)

> **状态：已接入（2026-12）。** 音频和剪贴板现在同时运行在单窗口模式与桌面画布
> 中，下面的片段保留为设计记录，不再是待合并的指令。实现位置：
>
> * `crates/player/src/desktop.rs`：画布启动会话、音频 owner 选择、`SharedWriter`
>   与 `ClipboardWorker`，关闭 owner 窗口时释放音频（下一个打开的应用可接管）。
> * `crates/player/src/main.rs`：单窗口路径同样使用 `SharedWriter` + 剪贴板 worker，
>   并在 `--no-clipboard` 时保留 drain 线程，避免设备端控制 socket 写满。
> * `crates/scrcpy-engine/src/session.rs`：在 push 前校验 scrcpy jar 的 SHA-256。
> * `crates/player/src/input.rs`：`SharedWriter::write` 使用 `write_all`，保证一条
>   控制消息不会被另一条消息的字节插入。
>
> 下面关于“尚未改动/需要合并”的描述仅用于说明历史设计。

| 新增文件 | 作用 |
|---|---|
| `crates/scrcpy-engine/src/audio.rs` | scrcpy 音频流协议：codec id、12 字节包头、payload、OpusHead 解析 |
| `crates/player/src/audio.rs` | Opus 解码（纯 Rust）+ SDL2 播放、抖动缓冲、音量/静音 |
| `crates/player/src/clipboard.rs` | 设备消息解析、客户端 SET/GET_CLIPBOARD 序列化、`ClipboardBridge`/`ClipboardWorker` |
| `crates/player/tests/audio_clipboard.rs` | 通过 `#[path]` 引入两个模块并跑全部单测（模块已在 `main.rs` 声明） |
| `docs/AUDIO_CLIPBOARD_INTEGRATION.md` | 本文档 |

同时修改了：

* `crates/scrcpy-engine/src/lib.rs`：仅新增 `pub mod audio;` 和 re-export。
* `crates/player/Cargo.toml`：新增 `opus-decoder`、`arboard`、`thiserror`（`thiserror` 已在 workspace 中）。

---

## 0. 依赖选择

### Opus 解码：Linux 使用 libopus（`audiopus`），其他平台回退到 `opus-decoder`

> **2026-12 更新：** `opus-decoder 0.1.1` 是纯 Rust 实现，但其 README 明确说明
> “性能优化是后续阶段”。实测解码 20 ms 的 Opus 包需要约 9–10 ms CPU，即单路音频
> 持续占用约一个核心，无法商用。现在 Linux 构建通过 `audiopus_sys` 静态链接
> libopus（解码 1 秒音频约 4 ms CPU），`opus-decoder` 仅作为其他平台/构建的
> 回退方案。Linux 从源码构建需要 autoconf/automake/libtool。

### 回退解码器：`opus-decoder 0.1.1`（纯 Rust，无 FFI）

* 纯 Rust 的 libopus 移植，`#![forbid(unsafe_code)]`，RFC 8251。
* 唯一依赖 `thiserror`；**不需要** cmake、libopus-dev、联网下载 C 源码。
* 本机（Linux）没有 `opus.pc`/`/usr/include/opus`，因此 `audiopus`/`opus`
  需要额外系统依赖；选择 `opus-decoder` 可以离线构建。
* 已验证可解码真实 Opus 包（48 kHz 单声道/立体声、20 ms、PLC 丢包隐藏）。
* **MSRV 注意**：`opus-decoder 0.1.1` 使用 edition 2024，需要 Rust ≥ 1.85
  （workspace 原 `rust-version = 1.75`）。`crates/player/Cargo.toml` 已单独声明
  `rust-version = "1.85"`；CI 工具链需 ≥ 1.85（本机为 1.92）。

```toml
# crates/player/Cargo.toml
opus-decoder = "0.1.1"
```

### 播放：`sdl2::audio`（复用已有 SDL2）

* player 已经依赖 `sdl2 = { version = "0.39", features = ["bundled", "static-link"] }`，
  使用 `sdl2::audio` **不新增任何系统依赖**（不需要 ALSA/Pulse dev 包、不需要 cpal）。
* SDL2 会把请求的 48 kHz 立体声 `i16` 自动转换到真实设备的采样率/声道布局。
* 无需新增 Cargo 依赖。

### 剪贴板：`arboard 3.7`（关闭默认特性）

```toml
# crates/player/Cargo.toml
arboard = { version = "3.6", default-features = false }
```

* `default-features = false` 时 Linux 只编译纯 Rust 的 X11 后端（`x11rb`），
  不链接系统 X11 库。
* 需要 Wayland 时再加：
  `arboard = { version = "3.6", features = ["wayland-data-control"] }`。
* `arboard::Clipboard` **惰性创建**：`SystemClipboard::new()` 不会连接 X11，
  因此 CI/无显示环境不会失败。

---

## 1. 声明模块（唯一必须改的“接线”步骤）

`crates/player/src/main.rs` 顶部（第 1–7 行）：

```rust
mod audio;
mod chrome;
mod clipboard;
mod decoder;
mod desktop;
mod input;
mod keys;
mod layout;
mod text;
```

> `crates/player/tests/audio_clipboard.rs` 用
> `#[path = "../src/audio.rs"]` / `#[path = "../src/clipboard.rs"]` 把两个模块编进
> 集成测试目标。这样即使 `main.rs` 还没有声明模块，`cargo test -p player` 也能跑
> 这 44 个单测；`main.rs` 声明之后，它们会同时在 bin 和集成测试里各跑一次
>（行为一致，可保留，也可在集成完成后删除该文件）。

---

## 2. 音频

### 2.1 打开音频流

`ScrcpySession` **已经接受并保存**音频 socket（`pub audio: Option<TcpStream>`），
只是过去没有代码使用它。`session.rs` 无需修改，只要：

1. `SessionConfig` 里打开音频；
2. `ScrcpySession::start()` 返回后把 `session.audio` 交给 `AudioPlayer`。

`SessionConfig` 的默认值是 `audio: false`。在 `main.rs` 创建配置处（约第 223 行）：

```rust
let config = SessionConfig {
    // ...
    audio: true,            // 原来是 false
    control: !args.mirror,
    // ...
};
```

> 服务端命令会自动带上 `audio=true`（`session.rs::build_server_command` 已实现）。
> 音频流没有 12 字节 session packet，也不读 64 字节设备名（设备名只在第一个
> socket，即 video 上），所以拿到 socket 后直接读 4 字节 codec id 即可。

### 2.2 在 `run_window` 中启动播放（单窗口模式）

`AudioPlayer` 必须运行在**拥有 SDL 上下文的线程**（本项目的 UI 主线程）。
推荐使用已经初始化好的 `AudioSubsystem`，避免二次 `SDL_Init`：

```rust
// crates/player/src/main.rs
use crate::audio::{AudioPlayer, AudioPlayerConfig};

// ... 在 run_window() 里，现有 `let sdl = sdl2::init()...; let video = sdl.video()...;` 之后：
let audio_subsystem = sdl.audio().ok(); // 没有音频驱动时返回 Err，此时静默降级

let mut audio_player = match (audio_subsystem.as_ref(), session.audio.take()) {
    (Some(subsystem), Some(stream)) => {
        let config = AudioPlayerConfig {
            volume: args.volume,          // 见 2.5 的 CLI 参数
            device_name: args.audio_device.clone(), // 精确设备名；None = 默认设备
            ..AudioPlayerConfig::default()
        };
        match AudioPlayer::start_tcp_with_subsystem(stream, subsystem, config) {
            Ok(player) => Some(player),
            Err(error) => {
                eprintln!("audio disabled: {error}");
                None
            }
        }
    }
    _ => None,
};
```

说明：

* `start_tcp_with_subsystem` 会阻塞到 4 字节 codec id 到达（`ScrcpySession::start`
  返回时服务端已经发送，TCP 缓冲里已有数据，不会死锁）。
* 函数内部保留一个 `TcpStream::try_clone()`，`AudioPlayer::stop()` 会 `shutdown`
  它来解除阻塞的 `read()`。
* 只支持 `opus` 与 `raw`（16-bit LE PCM）。`aac`/`flac` 会立刻返回
  `AudioError::UnsupportedCodec`（见第 5 节）。
* 若你更希望由 player 自己初始化 SDL（例如在没有 SDL 的工具里），可用
  `AudioPlayer::start_tcp(stream)` / `AudioPlayer::start(reader)`；
  但不要在已有 SDL 上下文的进程里混用（两次 `SDL_Init` 后先 drop 的 `Sdl`
  会 `SDL_Quit`，可能把视频一起关掉）。

### 2.3 播放控制（事件循环）

在现有 `Event::KeyDown { .. }` 分支最前面加入（示例：Ctrl+M 静音、Ctrl+↑/↓ 调音量）：

```rust
Event::KeyDown { keycode, keymod, .. } => {
    if keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD) {
        if keycode == Some(sdl2::keyboard::Keycode::M) {
            if let Some(player) = audio_player.as_mut() {
                player.toggle_mute();
            }
            continue;
        }
        if keycode == Some(sdl2::keyboard::Keycode::UP) {
            if let Some(player) = audio_player.as_ref() {
                player.set_volume((player.volume() + 0.1).min(1.0));
            }
            continue;
        }
        if keycode == Some(sdl2::keyboard::Keycode::DOWN) {
            if let Some(player) = audio_player.as_ref() {
                player.set_volume((player.volume() - 0.1).max(0.0));
            }
            continue;
        }
    }
    // ... 原有键盘处理 ...
}
```

音量/静音通过原子变量在 SDL 回调线程读取，无锁、立即生效。

诊断/状态栏可以直接读：

```rust
if let Some(player) = audio_player.as_ref() {
    let stats = player.stats();
    // stats.packets / decoded_frames / queued_duration /
    // underrun_samples / dropped_samples / decode_errors / last_error
    tracing::debug!(?stats, "audio");
}
```

### 2.4 关闭顺序

`AudioPlayer` 的 `Drop` **只发停止信号、不 join**（因为 decode 线程可能阻塞在
socket 读上）。正确顺序：

```rust
// 1. 让 video 线程退出：它会调用 session.stop()，关闭 video/control（以及
//    仍在 session 里的 audio）socket。
let _ = video_shutdown.shutdown(Shutdown::Both);
let _ = video_thread.join();

// 2. 停剪贴板 worker（read timeout 默认 100 ms，join 很快）。
if let Some(mut clipboard) = clipboard { clipboard.shutdown(); }

// 3. join 音频线程：start_tcp* 内部持有 socket clone，会先 shutdown 再 join。
if let Some(player) = audio_player { let _ = player.shutdown(); }
```

如果你用 `session.audio.as_ref()…try_clone()` 的方式启动播放、把原 socket 留在
session 里，也可以先 `session.stop()` 再 `player.shutdown()`。

### 2.5 可选的 CLI 参数

```rust
// struct Args
/// Host volume for device audio (0.0 – 1.0).
#[arg(long, default_value_t = 1.0)]
volume: f32,

/// Do not play device audio.
#[arg(long)]
no_audio: bool,

/// Output device name (exact match, see output_device_names()); default when omitted.
#[arg(long)]
audio_device: Option<String>,

/// Disable clipboard sync.
#[arg(long)]
no_clipboard: bool,
```

配合 2.2：

```rust
let audio_subsystem = if args.no_audio { None } else { sdl.audio().ok() };
```

枚举可用输出设备（用于设置页）：

```rust
use crate::audio::output_device_names;

if let Ok(audio) = sdl.audio() {
    for name in output_device_names(&audio) {
        println!("{name}");
    }
}
```

### 2.6 无 UI / 无音频设备的解码路径

用于 CI、诊断、协议测试：

```rust
use scrcpy_engine::audio::AudioStreamReader;
use crate::audio::decode_stream_to_pcm;

// 完整解码到 48 kHz 立体声 i16（0 = 不限帧数），不打开任何音频设备：
let pcm = decode_stream_to_pcm(audio_stream, 0)?;
println!("decoded {} frames", pcm.len() / 2);

// 或者只检查流元数据：
let mut reader = AudioStreamReader::new(audio_stream)?;
println!("codec={} channels={}", reader.codec(), reader.metadata().channels);
let packet = reader.read_packet()?; // AudioPacket { pts, config, key_frame, data }
```

> `AudioStreamReader::new` 会消费 codec id；不要和 `AudioPlayer` 对同一个 socket
> 同时使用。`AudioPlayer` 自己负责读包头。

### 2.7 引擎协议 API 速查

```rust
use scrcpy_engine::audio::{
    AudioCodec, AudioPacket, AudioStreamReader, OpusHead,
    parse_opus_head, read_audio_codec, read_audio_packet,
};

AudioCodec::from_id(0x6f70_7573);        // Opus
AudioCodec::Aac.is_decodable_by_bundled_player(); // false
read_audio_codec(&mut stream)?;          // 4 字节 big-endian fourcc；0/1 => 错误
read_audio_packet(&mut stream)?;         // 12 字节头 + payload；session packet 会被拒绝
parse_opus_head(&config_packet.data);    // 同时接受裸 OpusHead 和 "AOPUSHDR" 包装
```

* 包头布局与 video 完全一致：bit 63 = session（音频流上非法）、bit 62 = config、
  bit 61 = key frame、低 61 位 = PTS（微秒）。
* 代码里 `MAX_AUDIO_PACKET_SIZE = 1 MiB`，超限直接报错、不分配内存。
* Opus 的 config packet 在线上是**裸 `OpusHead`**（服务端会剥掉 Android
  MediaCodec 的 `AOPUSHDR` 外壳再发送）；个别 fork 会直接发原始 CSD 盒。
  `parse_opus_head` 两种格式都接受，并解析声道数、pre-skip、input rate、
  output gain；player 用它们配置解码器、丢弃 pre-skip 样本、应用 OpusHead gain。

---

## 3. 剪贴板

### 3.1 控制 socket 的读写拆分（必须“单写线程”）

scrcpy 的 control socket **双向**：

* 客户端写：输入事件 + `SET_CLIPBOARD(9)` / `GET_CLIPBOARD(8)`；
* 设备写：`CLIPBOARD(0)` / `ACK_CLIPBOARD(1)` / `UHID_OUTPUT(2)`。

TcpStream 支持全双工，用 `try_clone()` 拆成“读句柄 + 写句柄”即可：

* **必须删除** `run_window` 里现有的 “drain device messages” 线程。它会抢先读走
  设备消息（包括剪贴板），剪贴板 worker 就永远收不到数据。
* 剪贴板 worker 只负责**读**；所有 **写** 必须集中在同一个线程。

> ⚠️ 关键：必须保证**整条 control 消息**的字节连续写入。`ControlChannel` 的
> 每条消息由多次 `write` 组成时，即使每次 `write` 都加锁，剪贴板消息仍可能插到
> 消息中间，导致设备端 control 协议错位。有两种正确做法：
>
> **A. 单写线程 + 命令通道（无需改动 input.rs，最稳）**
> 剪贴板 worker 把整条编码后的消息通过 `mpsc` 交给唯一的写线程，由它调用一次
> `write_all`。本模块提供 `clipboard::ChannelWriter`（`Write` 实现：每次
> `write_all` 发送一个 `Vec<u8>` 到 channel）。下文 3.2 的单窗口方案采用 A。
>
> **B. 每条消息一次 `write_all` + 互斥写句柄**
> 修改 `ControlChannel`，让每个 `inject_*` 先拼好完整 buffer 再一次性
> `write_all`，然后用 `input::SharedWriter`（或本模块的 `LockedWriter`）串行化。
> `desktop.rs` 的输入线程采用 B；当前 `input.rs` 已经把每条消息合并成一次
> `write_all` 并提供了 `SharedWriter`。只有满足这个前提，`LockedWriter` 才是
> 消息级原子的。
>
> 如果 socket **只**承载剪贴板（没有输入），任意一种都可以。

### 3.2 单窗口模式（`main.rs`）集成

#### 第 1 步：给 `ControlChannel` 加一个 3 行的 `write_raw`

`input.rs` 的现有方法不变，只新增（这是纯增量，不影响任何调用方）：

```rust
// crates/player/src/input.rs
impl<W: Write> ControlChannel<W> {
    /// Write an already encoded control message (e.g. clipboard) as-is.
    pub fn write_raw(&self, bytes: &[u8]) -> io::Result<()> {
        self.stream.borrow_mut().write_all(bytes)
    }
}
```

#### 第 2 步：替换 `run_window` 中的 control 初始化

原代码（约第 430–455 行）会 take 出 control、clone 一个 drain 线程再用
`ControlChannel::new`。替换为：

```rust
use crate::clipboard::{
    ChannelWriter, ClipboardSyncConfig, ClipboardWorker,
};

let control_stream = session
    .control
    .take()
    .context("scrcpy control socket is disabled")?;

let video_shutdown = session
    .video
    .try_clone()
    .context("clone the video socket")?;

// 读句柄给剪贴板 worker；写由 UI 线程独占（见下面的 control_rx 轮询）。
let clipboard_reader = control_stream
    .try_clone()
    .context("clone control socket for clipboard")?;
let (control_tx, control_rx) = mpsc::channel::<Vec<u8>>();

let clipboard = if !args.no_clipboard {
    match ClipboardWorker::spawn_system(
        clipboard_reader,
        ChannelWriter::new(control_tx),
        ClipboardSyncConfig::default(), // 300 ms 轮询，100 ms 读超时
    ) {
        Ok(worker) => Some(worker),
        Err(error) => {
            eprintln!("clipboard disabled: {error}");
            None
        }
    }
} else {
    // 不启用剪贴板时仍要消费设备消息，避免服务端写满 socket 阻塞。
    thread::spawn(move || {
        use std::io::Read;
        let mut reader = clipboard_reader;
        let mut buffer = [0u8; 1024];
        while matches!(reader.read(&mut buffer), Ok(read) if read > 0) {}
    });
    None
};

let control = ControlChannel::new(control_stream);
```

#### 第 3 步：在事件循环里转发剪贴板消息

`control` 仍然只被 UI 线程使用，因此和 `inject_*` 完全串行。放在
`event_pump.poll_iter()` 循环之后（每帧都会执行，空闲时约 4 ms 一次）：

```rust
// UI 线程是 control socket 的唯一写者。
while let Ok(message) = control_rx.try_recv() {
    if let Err(error) = control.write_raw(&message) {
        eprintln!("clipboard send failed: {error}");
        break;
    }
}
```

这样剪贴板与输入共享 socket，但永远不会交错。channel 是无界的，
UI 卡顿时 worker 不会被阻塞（最多积压几条短消息）。

### 3.3 桌面多窗口模式（`desktop.rs`）集成

`desktop.rs` 已经有一个“输入写线程 + `InputCommand` 同步通道”，直接复用它：

```rust
// desktop.rs
enum InputCommand {
    // ... 原有 Touch/Scroll/Key/Text ...
    /// 已编码的 control 消息（剪贴板），由写线程原样写出。
    ControlBytes(Vec<u8>),
}

// 把 ClipboardWorker 的 Write 接到 InputCommand 通道上：
struct CommandWriter(mpsc::SyncSender<InputCommand>);

impl std::io::Write for CommandWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // ClipboardBridge 每条消息只调用一次 write_all -> 一个 InputCommand。
        let _ = self.0.send(InputCommand::ControlBytes(buf.to_vec()));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
```

写线程新增一个分支：

```rust
InputCommand::ControlBytes(bytes) => {
    let _ = control.write_raw(&bytes); // 需要 3.2 第 1 步的 write_raw
}
```

`start_app` 中：

```rust
let control = session
    .control
    .take()
    .context("scrcpy control socket is disabled")?;

let clipboard_reader = control.try_clone().context("clone control socket")?;
let (input_tx, input_rx) = mpsc::sync_channel::<InputCommand>(256);

let clipboard = if options.clipboard && is_clipboard_owner {
    ClipboardWorker::spawn_system(
        clipboard_reader,
        CommandWriter(input_tx.clone()),
        ClipboardSyncConfig::default(),
    )
    .ok()
} else {
    spawn_drain(clipboard_reader);
    None
};

let input_writer = thread::spawn(move || {
    let control = ControlChannel::new(control);
    while let Ok(command) = input_rx.recv() {
        match command {
            InputCommand::ControlBytes(bytes) => {
                let _ = control.write_raw(&bytes);
            }
            // ... 原有 Touch/Scroll/Key/Text 分支 ...
        }
    }
});
```

> 需要给 `DesktopOptions` 增加 `clipboard: bool`（由 `main.rs` 的
> `--no-clipboard` 取反传入），并提供 `fn spawn_drain(stream: TcpStream)`
> （把 socket 读空，避免服务端阻塞；内容就是 3.2 里 else 分支的循环）。
> `is_clipboard_owner` 可以用 `id == 0`，也可以在 `focus()` 里维护。

### 3.4 让剪贴板跟随“聚焦窗口”

scrcpy 的设备剪贴板是**全设备共享**的，不存在“每个 app 一个剪贴板”。
因此：

* **单窗口模式**：`run_window` 本身就是唯一焦点，直接按 3.2 接。
* **桌面多窗口模式**（`desktop.rs`）：建议只让当前聚焦窗口拥有剪贴板同步。
  每多一个 worker 去写宿主剪贴板，窗口之间会互相覆盖。实现方式二选一：

  1. **焦点切换时迁移 worker**：`AppWindow` 保存
     `clipboard: Option<ClipboardWorker>`；`focus()` / `close_app()` 里对旧窗口
     `shutdown()`、给新窗口启动（新窗口的 `start_app` 已经建好 socket 时复用）；
  2. **只允许一个 owner**：`start_app()` 按 `id` 判断，只有 `id == 0` 启动
     worker（`is_clipboard_owner`）；聚焦切换只影响音频，剪贴板固定跟随第一个窗口。

`AppWindow` 增加字段，并在 `shutdown()` 里先停 worker/音频（顺序同 3.6）：

```rust
struct AppWindow<'a> {
    // ...
    clipboard: Option<ClipboardWorker>,
    audio: Option<AudioPlayer>,
}

fn shutdown(&mut self) {
    if let Some(mut clipboard) = self.clipboard.take() {
        clipboard.shutdown();
    }
    if let Some(audio) = self.audio.take() {
        let _ = audio.shutdown();
    }
    // ... 原有 input/video 清理 ...
}
```

音频同理：在 `run()` 里 `let audio_subsystem = sdl.audio().ok();`，
`start_app()` 接收 `Option<&AudioSubsystem>`，用
`AudioPlayer::start_tcp_with_subsystem(stream, subsystem, config)` 启动；
多个窗口的音频由操作系统混音。若要“只播放聚焦窗口的音频”，在 `focus()` 里
对旧窗口 `set_muted(true)`、新窗口 `set_muted(false)` 即可，不必重建解码器。

### 3.5 宿主快捷键

```rust
// Ctrl+V: 把宿主剪贴板发送给设备并请求粘贴
if keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD)
    && keycode == Some(sdl2::keyboard::Keycode::V)
{
    if let Some(clipboard) = clipboard.as_ref() {
        let _ = clipboard.paste_to_device();
    }
    continue; // 若希望同时把 Ctrl+V 注入设备，可去掉这一行
}

// Ctrl+Shift+V: 反向拉取设备剪贴板到宿主（GET_CLIPBOARD）
if keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::LSHIFTMOD)
    && keycode == Some(sdl2::keyboard::Keycode::V)
{
    if let Some(clipboard) = clipboard.as_ref() {
        let _ = clipboard.request_device_clipboard(crate::clipboard::CopyKey::None);
    }
    continue;
}
```

设备上按 Ctrl+C/Ctrl+X（或在 Android UI 里复制）时，服务端会主动推送
`CLIPBOARD(0)`，worker 自动写入宿主剪贴板；宿主剪贴板变化则由 worker 每
300 ms 轮询并发送 `SET_CLIPBOARD(9)`。

### 3.6 关闭顺序

```rust
// finish(...) 中，先让 video 线程退出（它会 session.stop()，关闭 control socket）
let _ = video_shutdown.shutdown(Shutdown::Both);
let _ = video_thread.join();

// 控制 socket 已关闭：worker 的阻塞读会在 ≤ read_timeout 内返回 Closed。
if let Some(mut clipboard) = clipboard {
    clipboard.shutdown();
}
```

如需立即返回，也可以先对 control socket 调用
`shutdown(Shutdown::Both)`（例如保留一个 `TcpStream::try_clone()` 句柄），
读线程会立刻返回 `Closed` 并退出。

### 3.7 剪贴板 API 速查

```rust
use crate::clipboard::{
    ChannelWriter, ClipboardBridge, ClipboardSyncConfig, ClipboardWorker, CopyKey,
    ClientMessage, DeviceMessage, LockedWriter, MessageReader, SystemClipboard,
};

// 解析（可增量）：
match DeviceMessage::parse(&buffer)? {
    ParseOutcome::Complete(message, consumed) => { /* ... */ }
    ParseOutcome::Incomplete => { /* 继续读 */ }
}

// 客户端消息序列化：
ClientMessage::SetClipboard { sequence: 1, paste: true, text }.encode();
ClientMessage::GetClipboard { copy_key: CopyKey::Copy }.encode();

// 写路径（与输入共用 socket 时二选一）：
//   ChannelWriter  -> 交给唯一写线程（推荐，消息级原子）
//   LockedWriter   -> 仅限 socket 只承载剪贴板的场景
// 无 SDL / 无 X11 的单元测试：MockClipboard 实现 ClipboardAccess。
// 生产实现：SystemClipboard::new()（惰性连接平台剪贴板）。
```

`ClipboardWorker` 的状态：

```rust
worker.stats();        // received / applied / sent / requested / acks / host_errors
worker.last_ack();     // 设备 ACK_CLIPBOARD 的 sequence
worker.last_error();   // 最近一次（非致命）宿主剪贴板错误
worker.is_running();
```

---

## 4. 会话生命周期

推荐的关闭顺序（窗口关闭 / 退出）：

1. `video_shutdown.shutdown(Both)` → video 线程退出；
2. video 线程内 `session.stop()`：kill server、关闭 video/control/audio socket；
3. `clipboard.shutdown()`：worker 读线程在 `read_timeout`（默认 100 ms）内退出；
4. `audio_player.shutdown()`：先 shutdown socket clone，再 join 解码线程；
5. 输入线程随 `ControlChannel` 的 drop 结束（原有逻辑不变）。

注意：

* `AudioPlayer::Drop` **不会 join**，只停止并关闭设备；这是为了避免在
  socket 仍被 session 持有时永久阻塞。
* `ClipboardWorker::Drop` 会 `shutdown()`（join ≤ read_timeout），所以即使忘记
  显式关闭也不会挂死。
* `ScrcpySession::stop()` 是幂等的，`Drop` 里也会调用。
* 如果 `AudioPlayer` 使用了 `session.audio.take()`，`session.stop()` 就无法关闭
  这个 socket；`start_tcp*` 内部保留了 clone，所以 `player.shutdown()` 仍能
  立即解除阻塞。

`main.rs::finish` 需要接收新句柄（`run_window` 里三处 `return finish(...)` 同步修改）：

```rust
fn finish<W: std::io::Write>(
    video_thread: thread::JoinHandle<()>,
    _control: ControlChannel<W>,
    video_shutdown: TcpStream,
    audio: Option<AudioPlayer>,
    clipboard: Option<ClipboardWorker>,
) -> Result<()> {
    // 解除视频线程阻塞；线程内部会 session.stop() 关闭 control/audio socket。
    let _ = video_shutdown.shutdown(Shutdown::Both);
    let _ = video_thread.join();

    // control socket 已关闭：worker 读线程会在 read_timeout 内退出。
    if let Some(mut clipboard) = clipboard {
        clipboard.shutdown();
    }
    if let Some(player) = audio {
        let _ = player.shutdown();
    }
    Ok(())
}
```

---

## 5. 已知限制 / 后续工作

1. **AAC / FLAC 未解码**：`AudioCodec::is_decodable_by_bundled_player()` 对二者
   返回 `false`，`AudioPlayer` 返回 `AudioError::UnsupportedCodec`。需要时可用
   `symphonia`（纯 Rust，AAC 需额外 feature）或 `ffmpeg-next` 替换
   `StreamDecoder::decode_into`，接口不变。`--audio-codec=opus` 是 scrcpy 默认值。
2. **raw PCM 假设**：按 Android `audio/raw` 输出的 16-bit 小端、48 kHz 立体声处理；
   若设备返回其他 `KEY_PCM_ENCODING`，需要在 `decode_raw` 里扩展。
3. **抖动缓冲策略**：目标 50 ms；溢出时丢弃最旧数据回到目标、欠载补静音、
   PTS 跳变 > 40 ms 补最多 200 ms 静音。没有实现 scrcpy 的自适应重采样
   （audio regulator）；长期运行出现 -10 ppm 级时钟漂移时会周期性少量丢/补。
   需要极致音质时可把 `JitterBuffer::push/pop` 换成带重采样的版本。
4. **剪贴板只支持文本**（scrcpy 本身也只同步文本）；不支持图片/文件。
5. **剪贴板需要 control socket**：`SessionConfig.control = true`；mirror 模式下
   `main.rs` 目前设为 false。
6. **多窗口剪贴板**：宿主剪贴板是全局资源，请只让一个窗口作为 owner（3.4）。
7. **Wayland**：默认构建走 X11（x11rb）；Wayland 会话需要启用
   `arboard/wayland-data-control` feature。
8. **协议差异**：scrcpy 4.x 设备→客户端剪贴板实际是 `type 0`，
   `type 1` 是 ACK；需求里的 `SET_CLIPBOARD(9)` / `GET_CLIPBOARD(8)` 是客户端→设备
   的 control message。本模块两种方向/两种布局都支持，避免和 fork/旧集成不兼容。
9. **模块未在 `main.rs` 声明**：这是本次并行开发的约束；声明后建议把
   `crates/player/tests/audio_clipboard.rs` 保留为集成测试入口（也可以移回各模块的
   `#[cfg(test)] mod tests`，两份是等价的）。

---

## 6. 验证

```bash
# 全部协议/解码/剪贴板单测 + 既有测试
cargo test -p scrcpy-engine -p player

# 只跑新增测试（44 个）
cargo test -p player --test audio_clipboard
```

当前结果（`main.rs` 已声明 `mod audio; mod clipboard;`）：

* `scrcpy-engine`: 18 passed（原有协议 3 + 音频协议 15）
* `player` bin 单测: 52 passed（原有 8 + 新增模块 44）
* `player` 集成测试: 44 passed（音频 18 + 剪贴板 26；与 bin 里的模块测试重复）

音频测试使用 `ffmpeg -c:a libopus` 生成的**真实 Opus 包**作为固定 fixture
（嵌入为十六进制，测试时不需要 ffmpeg），覆盖立体声解码、单声道上混、pre-skip、
PLC 空包、PTS 间隙补静音、raw PCM、非法 codec。剪贴板测试使用内存 mock 和本地
TCP loopback，不依赖 X11/Wayland。
