use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use scrcpy_engine::{Adb, ScrcpySession, SessionConfig};
use tracing::info;

/// Prove the no-Shizuku chain: ADB -> scrcpy server -> virtual display -> H.264.
#[derive(Debug, Parser)]
#[command(
    name = "probe",
    about = "Create an Android virtual display via ADB + scrcpy"
)]
struct Args {
    /// Path to the adb executable.
    #[arg(long, default_value = "adb")]
    adb: String,

    /// Device serial. If omitted, the first online device is used.
    #[arg(long)]
    serial: Option<String>,

    /// Path to scrcpy-server-v4.1.jar.
    #[arg(long)]
    server: Option<PathBuf>,

    /// Package to launch on the virtual display.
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

    /// Number of video packets to read before stopping.
    #[arg(long, default_value_t = 5)]
    frames: usize,

    /// Keep the session alive after reading frames (for device inspection).
    #[arg(long, default_value_t = 0)]
    hold_seconds: u64,

    /// Enable the audio socket (not consumed by this probe yet).
    #[arg(long)]
    audio: bool,

    /// Enable the control socket (not consumed by this probe yet).
    #[arg(long)]
    control: bool,

    /// Do not touch the freeform developer settings.
    #[arg(long)]
    no_freeform: bool,

    /// Resize the virtual display with the client window.
    #[arg(long)]
    flex: bool,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let args = Args::parse();
    let adb = Adb::new(&args.adb);

    let devices = adb.devices().context("listing adb devices")?;
    if devices.is_empty() {
        anyhow::bail!("no adb devices; enable USB debugging and authorize this computer");
    }

    let serial = match args.serial {
        Some(serial) => serial,
        None => devices
            .iter()
            .find(|device| device.is_online())
            .map(|device| device.serial.clone())
            .context("no online adb device")?,
    };

    let model = devices
        .iter()
        .find(|device| device.serial == serial)
        .and_then(|device| device.model.clone())
        .unwrap_or_else(|| "unknown".to_string());

    println!("device: {serial} ({model})");

    let server = args.server.unwrap_or_else(default_server_path);
    println!("server: {}", server.display());

    let config = SessionConfig {
        width: args.width,
        height: args.height,
        dpi: args.dpi,
        video_bit_rate: args.bit_rate,
        max_fps: args.max_fps,
        audio: args.audio,
        control: args.control,
        start_app: Some(args.package.clone()),
        force_freeform: !args.no_freeform,
        flex_display: args.flex,
        read_timeout: Duration::from_secs(10),
        ..SessionConfig::default()
    };

    let mut session =
        ScrcpySession::start(&adb, &serial, &server, &config).context("starting scrcpy session")?;

    println!(
        "display: {:?}, codec: {}, video: {}x{} (client_resized={})",
        session.display_id,
        session.codec.name(),
        session.video_session.width,
        session.video_session.height,
        session.video_session.client_resized
    );

    for index in 0..args.frames {
        match session.read_packet() {
            Ok(packet) => {
                println!(
                    "packet {index}: {} bytes, key={}, config={}, pts={}",
                    packet.data.len(),
                    packet.key_frame,
                    packet.config,
                    packet.pts
                );
            }
            Err(error) => {
                eprintln!("read error after {index} packets: {error}");
                break;
            }
        }
    }

    if args.hold_seconds > 0 {
        println!(
            "holding session for {}s (Ctrl-C to stop)",
            args.hold_seconds
        );
        std::thread::sleep(Duration::from_secs(args.hold_seconds));
    }

    session.stop().context("stopping scrcpy session")?;
    info!("done");
    Ok(())
}

fn default_server_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/scrcpy-server-v4.1.jar")
}
