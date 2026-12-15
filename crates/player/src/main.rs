mod appmeta;
mod audio;
mod chrome;
mod clipboard;
mod decoder;
mod desktop;
mod input;
mod keys;
mod layout;
mod rpc;
mod text;

use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use audio::{AudioPlayer, AudioPlayerConfig};
use clap::Parser;
use clipboard::{ClipboardSyncConfig, ClipboardWorker};
use decoder::{Frame, H264Decoder};
use input::{
    ControlChannel, SharedWriter, ACTION_DOWN, ACTION_HOVER_MOVE, ACTION_MOVE, ACTION_UP,
    BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_TERTIARY, POINTER_ID_MOUSE,
};
use keys::{android_keycode, android_meta};
use scrcpy_engine::{Adb, ScrcpySession, SessionConfig};
use sdl2::event::Event;
use sdl2::mouse::MouseButton;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use tracing::info;

/// The audio socket must deliver its codec header before the window is shown.
/// Keep this short so a broken host/device audio capture path falls back to a
/// video-only session instead of blocking the launch for the video timeout.
const AUDIO_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// A minimal native video window for the Android virtual display.
#[derive(Debug, Parser)]
#[command(name = "player", about = "Android virtual display in a native window")]
struct Args {
    #[arg(long, default_value = "adb")]
    adb: String,

    #[arg(long)]
    serial: Option<String>,

    #[arg(long)]
    server: Option<PathBuf>,

    /// On-device app metadata helper dex (labels/icons for the launcher and dock).
    #[arg(long)]
    helper: Option<PathBuf>,

    #[arg(long, default_value = "com.android.settings")]
    package: String,

    #[arg(long, default_value_t = 1280)]
    width: u32,

    #[arg(long, default_value_t = 800)]
    height: u32,

    #[arg(long, default_value_t = 240)]
    dpi: u32,

    #[arg(long, default_value_t = 8_000_000)]
    bit_rate: u32,

    #[arg(long, default_value_t = 60)]
    max_fps: u32,

    /// Decode frames without opening a window (useful on headless machines).
    #[arg(long)]
    headless: bool,

    /// Stop after this many decoded frames (0 = unlimited).
    #[arg(long, default_value_t = 0)]
    frames: u64,

    /// Stop after this many seconds (0 = unlimited).
    #[arg(long, default_value_t = 0)]
    seconds: u64,

    /// Do not touch the freeform developer settings.
    #[arg(long)]
    no_freeform: bool,

    /// Inject one Android keycode after starting (for protocol testing).
    #[arg(long)]
    key: Option<i32>,

    /// Inject one tap at `x,y` after starting (for protocol testing).
    #[arg(long)]
    tap: Option<String>,

    /// Keep the session alive after an injected key/tap.
    #[arg(long, default_value_t = 0)]
    hold_seconds: u64,

    /// Native window title.
    #[arg(long, default_value = "Android Desktop")]
    title: String,

    /// Show the virtual display's system decorations (status/nav bars, launcher).
    #[arg(long)]
    system_decorations: bool,

    /// Mirror the phone's default display instead of creating a virtual display.
    #[arg(long)]
    mirror: bool,

    /// Open the single-window desktop compositor (multiple apps + dock).
    #[arg(long)]
    desktop: bool,

    /// Comma-separated package list for desktop mode.
    #[arg(long)]
    apps: Option<String>,

    /// Desktop canvas width.
    #[arg(long, default_value_t = 1440)]
    desktop_width: u32,

    /// Desktop canvas height.
    #[arg(long, default_value_t = 900)]
    desktop_height: u32,

    /// Per-app virtual display width in desktop mode.
    #[arg(long, default_value_t = 1024)]
    app_width: u32,

    /// Per-app virtual display height in desktop mode.
    #[arg(long, default_value_t = 700)]
    app_height: u32,

    /// Disable scrcpy audio playback.
    #[arg(long)]
    no_audio: bool,

    /// Disable clipboard synchronization.
    #[arg(long)]
    no_clipboard: bool,

    /// Do not save/restore desktop window layout.
    #[arg(long)]
    no_layout: bool,

    /// Override the layout JSON path.
    #[arg(long)]
    layout: Option<PathBuf>,

    /// Loopback TCP port for on-demand UI snapshots (control panel).
    #[arg(long)]
    rpc_port: Option<u16>,

    /// Window X position (default: centered).
    #[arg(long)]
    x: Option<i32>,

    /// Window Y position (default: centered).
    #[arg(long)]
    y: Option<i32>,

    /// Window width (default: virtual display width).
    #[arg(long)]
    window_width: Option<u32>,

    /// Window height (default: virtual display height).
    #[arg(long)]
    window_height: Option<u32>,

    /// Start the window fullscreen.
    #[arg(long)]
    fullscreen: bool,

    /// Save a decoded frame as PNG (works headless).
    #[arg(long)]
    screenshot: Option<PathBuf>,

    /// 1-based decoded-frame index to save (default 1).
    #[arg(long, default_value_t = 1)]
    screenshot_frame: u64,

    /// Record the raw Annex-B H.264 stream to a file (headless).
    #[arg(long)]
    record: Option<PathBuf>,
}

fn main() -> Result<()> {
    scrcpy_engine::install_crash_hook("android-desktop-player");
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let args = Args::parse();
    let adb = Adb::validated(&args.adb).context("validating the adb executable")?;

    let serial = match &args.serial {
        Some(serial) => serial.clone(),
        None => {
            adb.first_online_device()
                .context("no online adb device")?
                .serial
        }
    };

    let server = args.server.clone().unwrap_or_else(default_server_path);
    println!("device: {serial}");
    println!("server: {}", server.display());

    if args.desktop || args.apps.is_some() {
        let apps = args
            .apps
            .as_deref()
            .map(|list| {
                list.split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|list| !list.is_empty())
            .unwrap_or_else(|| vec![args.package.clone()]);

        return desktop::run(desktop::DesktopOptions {
            adb,
            serial,
            server_jar: server,
            apps,
            width: args.desktop_width,
            height: args.desktop_height,
            app_width: args.app_width,
            app_height: args.app_height,
            dpi: args.dpi,
            max_fps: args.max_fps,
            bit_rate: args.bit_rate,
            audio: !args.no_audio,
            clipboard: !args.no_clipboard,
            layout_path: if args.no_layout {
                None
            } else {
                args.layout.or_else(layout::default_path)
            },
            seconds: args.seconds,
            title: args.title.clone(),
            helper: args.helper.clone().or_else(default_helper_path),
            rpc_port: args.rpc_port,
        });
    }

    let mut config = SessionConfig {
        width: args.width,
        height: args.height,
        dpi: args.dpi,
        video_bit_rate: args.bit_rate,
        max_fps: args.max_fps,
        start_app: if args.mirror {
            None
        } else {
            Some(args.package.clone())
        },
        start_app_via_control: !args.mirror,
        start_app_delay: Duration::from_millis(1000),
        force_freeform: !args.no_freeform && !args.mirror,
        vd_system_decorations: args.system_decorations,
        new_display: !args.mirror,
        flex_display: !args.mirror,
        control: true,
        audio: !args.no_audio,
        read_timeout: Duration::from_secs(300),
        ..SessionConfig::default()
    };

    // Devices without an audio HAL (redroid, some emulators) kill the scrcpy
    // server as soon as AudioRecord fails, which can also break the socket
    // handshake. Retry once without audio instead of failing the launch.
    let mut session = match ScrcpySession::start(&adb, &serial, &server, &config) {
        Ok(session) => session,
        Err(error) if config.audio => {
            eprintln!("starting the session with audio failed: {error:#}; retrying without audio");
            config.audio = false;
            ScrcpySession::start(&adb, &serial, &server, &config)
                .context("starting scrcpy session without audio")?
        }
        Err(error) => return Err(error).context("starting scrcpy session"),
    };

    println!(
        "display: {:?} · codec={} · {}x{}",
        session.display_id,
        session.codec.name(),
        session.video_session.width,
        session.video_session.height
    );

    if args.key.is_some() || args.tap.is_some() {
        test_input(
            &mut session,
            args.key,
            args.tap.as_deref(),
            args.hold_seconds,
        )?;
        session.stop().context("stopping session")?;
        return Ok(());
    }

    if args.headless {
        return run_headless(
            &mut session,
            args.frames,
            args.seconds,
            args.screenshot.as_deref(),
            args.screenshot_frame,
            args.record.as_deref(),
        );
    }

    let outcome = run_window(
        session,
        args.frames,
        args.seconds,
        &args.title,
        args.screenshot.as_deref(),
        args.x.zip(args.y),
        args.window_width.zip(args.window_height),
        args.fullscreen,
        !args.no_clipboard,
        config.audio,
        !args.mirror && config.new_display,
        args.rpc_port,
        if args.mirror {
            None
        } else {
            Some(args.package.clone())
        },
    )?;

    if matches!(outcome, RunOutcome::AudioUnavailable) && config.audio {
        // Devices without an audio HAL (for example redroid) kill the scrcpy
        // server as soon as AudioRecord fails. Restart once without audio so
        // video and input still work.
        eprintln!("audio capture is unavailable; restarting the session without audio");
        config.audio = false;
        let session = ScrcpySession::start(&adb, &serial, &server, &config)
            .context("restarting the session without audio")?;
        println!(
            "display: {:?} · codec={} · {}x{}",
            session.display_id,
            session.codec.name(),
            session.video_session.width,
            session.video_session.height
        );
        run_window(
            session,
            args.frames,
            args.seconds,
            &args.title,
            args.screenshot.as_deref(),
            args.x.zip(args.y),
            args.window_width.zip(args.window_height),
            args.fullscreen,
            !args.no_clipboard,
            false,
            !args.mirror && config.new_display,
            args.rpc_port,
            if args.mirror {
                None
            } else {
                Some(args.package.clone())
            },
        )?;
    }

    Ok(())
}

fn test_input(
    session: &mut ScrcpySession,
    key: Option<i32>,
    tap: Option<&str>,
    hold_seconds: u64,
) -> Result<()> {
    let control = session
        .control
        .take()
        .context("scrcpy control socket is disabled")?;
    let control = ControlChannel::new(control);
    let width = session.video_session.width as u16;
    let height = session.video_session.height as u16;

    if let Some(keycode) = key {
        control
            .inject_keycode(ACTION_DOWN, keycode, 0, 0)
            .context("inject key down")?;
        control
            .inject_keycode(ACTION_UP, keycode, 0, 0)
            .context("inject key up")?;
        println!("injected keycode {keycode}");
    }

    if let Some(tap) = tap {
        let (x, y) = tap.split_once(',').context("tap must be in x,y form")?;
        let x: i32 = x.trim().parse().context("tap x")?;
        let y: i32 = y.trim().parse().context("tap y")?;

        control
            .inject_touch(
                ACTION_DOWN,
                POINTER_ID_MOUSE,
                x,
                y,
                width,
                height,
                1.0,
                BUTTON_PRIMARY,
                BUTTON_PRIMARY,
            )
            .context("inject tap down")?;
        control
            .inject_touch(
                ACTION_UP,
                POINTER_ID_MOUSE,
                x,
                y,
                width,
                height,
                0.0,
                BUTTON_PRIMARY,
                0,
            )
            .context("inject tap up")?;
        println!("injected tap at {x},{y}");
    }

    if hold_seconds > 0 {
        println!("holding session for {hold_seconds}s");
        thread::sleep(Duration::from_secs(hold_seconds));
    }

    Ok(())
}

fn run_headless(
    session: &mut ScrcpySession,
    frames: u64,
    seconds: u64,
    screenshot: Option<&std::path::Path>,
    screenshot_frame: u64,
    record: Option<&std::path::Path>,
) -> Result<()> {
    if let Some(stream) = session.audio.take() {
        let _ = stream.shutdown(Shutdown::Both);
    }
    let mut decoder = H264Decoder::new()?;
    let mut screenshot = screenshot;
    let mut record = match record {
        Some(path) => Some(std::fs::File::create(path)?),
        None => None,
    };
    let start = Instant::now();
    let mut count = 0u64;

    loop {
        if frames > 0 && count >= frames {
            break;
        }
        if seconds > 0 && start.elapsed() >= Duration::from_secs(seconds) {
            break;
        }

        let packet = session.read_packet().context("read video packet")?;
        if let Some(file) = record.as_mut() {
            file.write_all(&packet.data)?;
        }

        match decoder.decode(&packet.data) {
            Ok(Some(frame)) => {
                count += 1;
                println!(
                    "frame {count}: {}x{} ({} bytes) pts={} key={}",
                    frame.width,
                    frame.height,
                    frame.data.len(),
                    packet.pts,
                    packet.key_frame
                );

                if count == screenshot_frame {
                    if let Some(path) = screenshot.take() {
                        decoder::save_png(&frame, path)?;
                        println!("screenshot: {} (frame {count})", path.display());
                    }
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("decode error: {error}"),
        }
    }

    session.stop().context("stopping session")?;
    info!("decoded {} frame(s)", decoder.decoded_frames());
    Ok(())
}

/// Why the single-window loop returned.
enum RunOutcome {
    /// The window closed normally (or reached its frame/second limit).
    Done,
    /// The device or host has no usable audio; retry the session without it.
    AudioUnavailable,
}

#[allow(clippy::too_many_arguments)]
fn run_window(
    mut session: ScrcpySession,
    frames: u64,
    seconds: u64,
    title: &str,
    screenshot: Option<&std::path::Path>,
    position: Option<(i32, i32)>,
    window_size: Option<(u32, u32)>,
    fullscreen: bool,
    clipboard: bool,
    audio_enabled: bool,
    can_resize: bool,
    rpc_port: Option<u16>,
    snapshot_package: Option<String>,
) -> Result<RunOutcome> {
    let mut screenshot = screenshot;
    let mut display_width = session.video_session.width as u16;
    let mut display_height = session.video_session.height as u16;

    let sdl = sdl2::init().map_err(anyhow::Error::msg)?;
    let video = sdl.video().map_err(anyhow::Error::msg)?;
    video.text_input().start();
    let audio_subsystem = sdl.audio().ok();
    let mut audio_unavailable = false;
    let _audio = if audio_enabled {
        match session.audio.take() {
            Some(stream) => {
                // The server may accept the audio socket but never send its
                // codec header (host audio backend/SDL failure or capture
                // failure on the device). Do not wait for the 300 s video read
                // timeout before showing the window.
                let _ = stream.set_read_timeout(Some(AUDIO_HANDSHAKE_TIMEOUT));
                match audio_subsystem.as_ref() {
                    Some(subsystem) => match AudioPlayer::start_tcp_with_subsystem(
                        stream,
                        subsystem,
                        AudioPlayerConfig::default(),
                    ) {
                        Ok(player) => Some(player),
                        Err(error) => {
                            eprintln!(
                                "audio disabled after {}s handshake timeout: {error}",
                                AUDIO_HANDSHAKE_TIMEOUT.as_secs()
                            );
                            audio_unavailable = true;
                            None
                        }
                    },
                    None => {
                        eprintln!("audio disabled: no SDL audio device");
                        audio_unavailable = true;
                        None
                    }
                }
            }
            None => {
                eprintln!("audio disabled: the device did not open an audio stream");
                audio_unavailable = true;
                None
            }
        }
    } else {
        None
    };

    if audio_unavailable {
        // The scrcpy server exits when AudioRecord cannot be created (common
        // on emulators such as redroid), so the whole session must be
        // restarted without audio before the video thread starts.
        session.stop().context("stopping audio-less session")?;
        return Ok(RunOutcome::AudioUnavailable);
    }

    let rpc_rx = rpc_port.and_then(|port| match rpc::spawn(port) {
        Ok(rx) => Some(rx),
        Err(error) => {
            eprintln!("rpc listener failed on port {port}: {error}");
            None
        }
    });
    let mut pending_snapshots: Vec<rpc::RpcRequest> = Vec::new();

    let control_stream = session
        .control
        .take()
        .context("scrcpy control socket is disabled")?;

    // A clone used only to unblock the video thread when the window closes.
    let video_shutdown = session
        .video
        .try_clone()
        .context("clone the video socket")?;

    // One writer for input and clipboard: every control message is emitted as
    // a single `write_all`, so the two producers cannot interleave bytes.
    let shared_writer = SharedWriter::new(
        control_stream
            .try_clone()
            .context("clone the control socket")?,
    );
    let _clipboard = if clipboard {
        match ClipboardWorker::spawn_system(
            control_stream
                .try_clone()
                .context("clone the control read socket")?,
            shared_writer.clone(),
            ClipboardSyncConfig::default(),
        ) {
            Ok(worker) => Some(worker),
            Err(error) => {
                eprintln!("clipboard disabled: {error}");
                None
            }
        }
    } else {
        None
    };

    // Without a clipboard reader, drain device messages so the server never
    // blocks on a full control socket.
    if _clipboard.is_none() {
        if let Ok(mut drain) = control_stream.try_clone() {
            thread::spawn(move || {
                use std::io::Read;
                let mut buffer = [0u8; 1024];
                while let Ok(read) = drain.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                }
            });
        }
    }

    let control = ControlChannel::new(shared_writer);
    let (frame_tx, frame_rx) = mpsc::channel::<Frame>();

    let video_thread = thread::spawn(move || {
        let mut decoder = match H264Decoder::new() {
            Ok(decoder) => decoder,
            Err(error) => {
                eprintln!("decoder init failed: {error}");
                return;
            }
        };

        let start = Instant::now();
        let mut count = 0u64;

        loop {
            if frames > 0 && count >= frames {
                break;
            }
            if seconds > 0 && start.elapsed() >= Duration::from_secs(seconds) {
                break;
            }

            match session.read_packet() {
                Ok(packet) => match decoder.decode(&packet.data) {
                    Ok(Some(frame)) => {
                        count += 1;
                        if count <= 3 {
                            eprintln!("decoded frame {count}: {}x{}", frame.width, frame.height);
                        }
                        if frame_tx.send(frame).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => eprintln!("decode error: {error}"),
                },
                Err(error) => {
                    eprintln!("video stream ended: {error}");
                    break;
                }
            }
        }

        let _ = session.stop();
    });

    let (window_width, window_height) =
        window_size.unwrap_or((display_width as u32, display_height as u32));

    let window = build_window(
        &video,
        title,
        window_width,
        window_height,
        position,
        fullscreen,
    )?;

    let mut canvas = match window.into_canvas().accelerated().present_vsync().build() {
        Ok(canvas) => canvas,
        Err(_) => {
            // Headless CI / remote sessions often have no accelerated renderer.
            let window = build_window(
                &video,
                title,
                window_width,
                window_height,
                position,
                fullscreen,
            )?;
            window.into_canvas().build()?
        }
    };
    eprintln!("renderer: {}", canvas.info().name);
    sync_canvas_logical_size(&mut canvas);
    canvas.set_draw_color(Color::RGB(8, 11, 18));

    let texture_creator = canvas.texture_creator();
    let mut texture = texture_creator.create_texture_streaming(
        PixelFormatEnum::RGBA32,
        display_width as u32,
        display_height as u32,
    )?;

    let mut event_pump = sdl.event_pump().map_err(anyhow::Error::msg)?;
    // No time-based throttle here: the scrcpy server already debounces resize
    // requests (300 ms), and dropping the final Resized event would leave the
    // virtual display at a stale size. Only identical consecutive sizes are
    // skipped.
    let mut last_resize_size: Option<(u16, u16)> = None;
    let mut request_display_size =
        |control: &ControlChannel<SharedWriter>, width: u32, height: u32| {
            if !can_resize {
                return;
            }
            let desired = (width.clamp(64, 4096) as u16, height.clamp(64, 4096) as u16);
            if last_resize_size == Some(desired) {
                return;
            }
            last_resize_size = Some(desired);
            if let Err(error) = control.resize_display(desired.0, desired.1) {
                eprintln!("resize error: {error}");
            }
        };
    // Match the Android virtual display to the initial window size.
    request_display_size(&control, window_width, window_height);
    let mut last_frame: Option<Frame> = None;
    let mut buttons = 0i32;
    let mut last_mouse = (0i32, 0i32);
    let mut dest = Rect::new(0, 0, display_width as u32, display_height as u32);

    loop {
        if let Some(rx) = &rpc_rx {
            while let Ok(request) = rx.try_recv() {
                pending_snapshots.push(request);
            }
        }
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => {
                    return finish(video_thread, control, video_shutdown).map(|()| RunOutcome::Done)
                }
                Event::Window {
                    win_event: sdl2::event::WindowEvent::Resized(width, height),
                    ..
                } => {
                    if width > 0 && height > 0 {
                        sync_canvas_logical_size(&mut canvas);
                        request_display_size(&control, width as u32, height as u32);
                    }
                }
                Event::MouseMotion { x, y, .. } => {
                    let (dx, dy) = map_point(x, y, dest, display_width, display_height);
                    last_mouse = (dx, dy);

                    let action = if buttons != 0 {
                        ACTION_MOVE
                    } else {
                        ACTION_HOVER_MOVE
                    };
                    let pressure = if buttons != 0 { 1.0 } else { 0.0 };
                    if let Err(error) = control.inject_touch(
                        action,
                        POINTER_ID_MOUSE,
                        dx,
                        dy,
                        display_width,
                        display_height,
                        pressure,
                        0,
                        buttons,
                    ) {
                        eprintln!("input error: {error}");
                    }
                }
                Event::MouseButtonDown {
                    mouse_btn, x, y, ..
                } => {
                    let Some(mask) = mouse_button_mask(mouse_btn) else {
                        continue;
                    };
                    buttons |= mask;
                    let (dx, dy) = map_point(x, y, dest, display_width, display_height);
                    last_mouse = (dx, dy);
                    if let Err(error) = control.inject_touch(
                        ACTION_DOWN,
                        POINTER_ID_MOUSE,
                        dx,
                        dy,
                        display_width,
                        display_height,
                        1.0,
                        mask,
                        buttons,
                    ) {
                        eprintln!("input error: {error}");
                    }
                }
                Event::MouseButtonUp {
                    mouse_btn, x, y, ..
                } => {
                    let Some(mask) = mouse_button_mask(mouse_btn) else {
                        continue;
                    };
                    buttons &= !mask;
                    let (dx, dy) = map_point(x, y, dest, display_width, display_height);
                    last_mouse = (dx, dy);
                    if let Err(error) = control.inject_touch(
                        ACTION_UP,
                        POINTER_ID_MOUSE,
                        dx,
                        dy,
                        display_width,
                        display_height,
                        0.0,
                        mask,
                        buttons,
                    ) {
                        eprintln!("input error: {error}");
                    }
                }
                Event::MouseWheel { y, .. } => {
                    let (dx, dy) = last_mouse;
                    if let Err(error) = control.inject_scroll(
                        dx,
                        dy,
                        display_width,
                        display_height,
                        0.0,
                        -(y as f32),
                        buttons,
                    ) {
                        eprintln!("input error: {error}");
                    }
                }
                Event::KeyDown {
                    keycode,
                    keymod,
                    repeat,
                    ..
                } => {
                    if let Some(keycode) = keycode.and_then(android_keycode) {
                        if let Err(error) = control.inject_keycode(
                            ACTION_DOWN,
                            keycode,
                            repeat as i32,
                            android_meta(keymod),
                        ) {
                            eprintln!("input error: {error}");
                        }
                    }
                }
                Event::KeyUp {
                    keycode, keymod, ..
                } => {
                    if let Some(keycode) = keycode.and_then(android_keycode) {
                        if let Err(error) =
                            control.inject_keycode(ACTION_UP, keycode, 0, android_meta(keymod))
                        {
                            eprintln!("input error: {error}");
                        }
                    }
                }
                Event::TextInput { text, .. } => {
                    // ASCII text is already covered by keycodes; this handles
                    // non-ASCII input (IME, emoji, etc.).
                    if !text.is_ascii() {
                        if let Err(error) = control.inject_text(&text) {
                            eprintln!("input error: {error}");
                        }
                    }
                }
                _ => {}
            }
        }

        let mut disconnected = false;
        loop {
            match frame_rx.try_recv() {
                Ok(frame) => last_frame = Some(frame),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }

        let (window_width, window_height) = canvas.window().size();
        dest = fit_rect(window_width, window_height, display_width, display_height);
        canvas.clear();

        if let Some(frame) = &last_frame {
            if let Some(path) = screenshot.take() {
                decoder::save_png(frame, path)?;
                println!("screenshot: {}", path.display());
            }

            if frame.width != display_width as usize || frame.height != display_height as usize {
                display_width = frame.width as u16;
                display_height = frame.height as u16;
                texture = texture_creator.create_texture_streaming(
                    PixelFormatEnum::RGBA32,
                    frame.width as u32,
                    frame.height as u32,
                )?;
                dest = fit_rect(window_width, window_height, display_width, display_height);
            }

            texture
                .update(None, &frame.data, frame.width * 4)
                .map_err(anyhow::Error::msg)?;
            canvas
                .copy(&texture, None, Some(dest))
                .map_err(anyhow::Error::msg)?;
        }

        if !pending_snapshots.is_empty() {
            for request in pending_snapshots.drain(..) {
                let rpc::RpcRequest::Snapshot { package, reply } = request;
                let matches = snapshot_package.as_deref().is_none_or(|own| own == package);
                let result = if !matches {
                    Err("no matching window".to_string())
                } else {
                    let width = dest.width();
                    let height = dest.height();
                    match canvas.read_pixels(Some(dest), PixelFormatEnum::RGBA32) {
                        Ok(pixels) => {
                            let expected = width as usize * height as usize * 4;
                            if pixels.len() < expected {
                                Err("short snapshot readback".to_string())
                            } else {
                                let frame = Frame {
                                    width: width as usize,
                                    height: height as usize,
                                    data: pixels[..expected].to_vec(),
                                };
                                decoder::encode_png(&frame).map_err(|error| error.to_string())
                            }
                        }
                        Err(error) => Err(format!("snapshot readback failed: {error}")),
                    }
                };
                let _ = reply.send(result);
            }
        }

        canvas.present();

        if disconnected {
            break;
        }

        thread::sleep(Duration::from_millis(4));
    }

    finish(video_thread, control, video_shutdown).map(|()| RunOutcome::Done)
}

fn finish<W: std::io::Write>(
    video_thread: thread::JoinHandle<()>,
    _control: ControlChannel<W>,
    video_shutdown: TcpStream,
) -> Result<()> {
    // Unblock the reader before joining so closing the window is immediate.
    let _ = video_shutdown.shutdown(Shutdown::Both);
    // The video thread owns the session; it stops the scrcpy server when it
    // exits. Joining here keeps the child process from outliving the window.
    let _ = video_thread.join();
    Ok(())
}

/// Keep SDL's logical renderer coordinate space equal to the window's
/// point-space size. On Retina/high-DPI displays the drawable can be larger
/// than the logical window; without this, copy destinations computed from
/// `window.size()` are misplaced inside the output surface.
pub(crate) fn sync_canvas_logical_size(canvas: &mut sdl2::render::Canvas<sdl2::video::Window>) {
    let (width, height) = canvas.window().size();
    if width == 0 || height == 0 {
        return;
    }
    let output_size = canvas.output_size().ok();
    let needs_sync = output_size
        .map(|(output_width, output_height)| output_width != width || output_height != height)
        .unwrap_or(false);
    if needs_sync {
        if let Some((output_width, output_height)) = output_size {
            eprintln!(
                "high-DPI renderer output {output_width}x{output_height} for window {width}x{height}; using logical window coordinates"
            );
        }
        if let Err(error) = canvas.set_logical_size(width, height) {
            eprintln!("renderer logical size {width}x{height} failed: {error:?}");
        }
    }
}

fn build_window(
    video: &sdl2::VideoSubsystem,
    title: &str,
    width: u32,
    height: u32,
    position: Option<(i32, i32)>,
    fullscreen: bool,
) -> Result<sdl2::video::Window> {
    let mut builder = video.window(title, width, height);
    builder.resizable();

    if fullscreen {
        builder.fullscreen_desktop();
    } else if let Some((x, y)) = position {
        builder.position(x, y);
    } else {
        builder.position_centered();
    }

    Ok(builder.build()?)
}

fn fit_rect(
    window_width: u32,
    window_height: u32,
    display_width: u16,
    display_height: u16,
) -> Rect {
    let scale = (window_width as f32 / display_width as f32)
        .min(window_height as f32 / display_height as f32);
    let width = (display_width as f32 * scale).round().max(1.0) as u32;
    let height = (display_height as f32 * scale).round().max(1.0) as u32;
    let x = window_width.saturating_sub(width) / 2;
    let y = window_height.saturating_sub(height) / 2;

    Rect::new(x as i32, y as i32, width, height)
}

fn map_point(x: i32, y: i32, dest: Rect, display_width: u16, display_height: u16) -> (i32, i32) {
    if dest.width() == 0 || dest.height() == 0 {
        return (0, 0);
    }

    let relative_x = (x - dest.x()) as f32 / dest.width() as f32;
    let relative_y = (y - dest.y()) as f32 / dest.height() as f32;

    let mapped_x =
        (relative_x * display_width as f32).clamp(0.0, display_width as f32 - 1.0) as i32;
    let mapped_y =
        (relative_y * display_height as f32).clamp(0.0, display_height as f32 - 1.0) as i32;

    (mapped_x, mapped_y)
}

fn mouse_button_mask(button: MouseButton) -> Option<i32> {
    match button {
        MouseButton::Left => Some(BUTTON_PRIMARY),
        MouseButton::Right => Some(BUTTON_SECONDARY),
        MouseButton::Middle => Some(BUTTON_TERTIARY),
        _ => None,
    }
}

fn default_server_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/scrcpy-server-v4.1.jar")
}

fn default_helper_path() -> Option<PathBuf> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/android-desktop-helper.dex");
    path.is_file().then_some(path)
}
