use std::io::{BufRead, BufReader, Read};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::process::Child;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tracing::{info, warn};

use crate::adb::Adb;
use crate::error::{Error, Result};
use crate::protocol::{self, Codec, MediaPacket, VideoSession};

/// Configuration for one scrcpy virtual-display session.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub video_bit_rate: u32,
    pub max_fps: u32,
    pub audio: bool,
    pub control: bool,
    /// Package to launch after the virtual display is ready.
    pub start_app: Option<String>,
    /// Launch via scrcpy's START_APP control message instead of `am start`.
    pub start_app_via_control: bool,
    /// Delay before launching the app (lets the encoder attach first).
    pub start_app_delay: Duration,
    /// Persist `enable_freeform_support` and friends before launching.
    pub force_freeform: bool,
    /// Run `wm set-display-windowing-mode` (Android 14+; harmless if absent).
    pub set_display_windowing_mode: bool,
    /// Resize the virtual display with the client window (scrcpy 4.x).
    pub flex_display: bool,
    /// Show the virtual display's system decorations (status/nav bars, launcher).
    pub vd_system_decorations: bool,
    /// The server sends a 64-byte device name on the first socket.
    pub device_meta: bool,
    /// Create a new virtual display; when false, mirror the default display.
    pub new_display: bool,
    pub server_version: String,
    pub server_remote_path: String,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            dpi: 240,
            video_bit_rate: 8_000_000,
            max_fps: 60,
            audio: false,
            control: false,
            start_app: None,
            start_app_via_control: false,
            start_app_delay: Duration::from_millis(0),
            force_freeform: true,
            set_display_windowing_mode: true,
            flex_display: false,
            vd_system_decorations: false,
            device_meta: true,
            new_display: true,
            server_version: "4.1".to_string(),
            server_remote_path: "/data/local/tmp/scrcpy-server.jar".to_string(),
            connect_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(10),
        }
    }
}

/// A live scrcpy session with its virtual display and video stream.
pub struct ScrcpySession {
    pub serial: String,
    pub scid: u32,
    pub port: u16,
    pub display_id: Option<i32>,
    pub codec: Codec,
    pub device_name: Option<String>,
    pub video_session: VideoSession,
    pub video: TcpStream,
    pub audio: Option<TcpStream>,
    pub control: Option<TcpStream>,
    adb: Adb,
    child: Child,
    remote: String,
    stopped: bool,
}

impl ScrcpySession {
    /// Push the scrcpy server, create a virtual display and connect the video stream.
    pub fn start(adb: &Adb, serial: &str, server_jar: &Path, cfg: &SessionConfig) -> Result<Self> {
        // The remote path is interpolated into the device shell command, so
        // restrict it to a simple absolute path.
        if !cfg.server_remote_path.starts_with('/')
            || cfg.server_remote_path.len() > 256
            || !cfg
                .server_remote_path
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
        {
            return Err(Error::InvalidArgument(format!(
                "invalid server_remote_path: {}",
                cfg.server_remote_path
            )));
        }

        // Fail closed: only the pinned scrcpy server jar may be executed on
        // the device. The hash check happens before anything is pushed.
        crate::integrity::verify_server_jar(server_jar)?;
        adb.push(serial, server_jar, &cfg.server_remote_path)?;

        // Defense in depth: the device-side copy must still match. A device
        // without `sha256sum` only logs a warning; a mismatch is fatal.
        let remote_hash = adb
            .shell(serial, &format!("sha256sum {}", cfg.server_remote_path))
            .unwrap_or_default();
        crate::integrity::verify_remote_jar(&remote_hash, crate::integrity::SCRCPY_SERVER_SHA256)?;

        let scid = random_scid();
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let remote = format!("localabstract:scrcpy_{scid:08x}");

        // The host listener must be open before the device connects.
        adb.reverse(serial, &remote, port)?;

        let command = build_server_command(cfg, scid);
        let child = adb.spawn_shell(serial, &command)?;
        let mut guard = ChildGuard::new(child, adb.clone(), serial.to_string(), remote.clone());

        // scrcpy logs the display id on stdout (and sometimes stderr); read both.
        let (tx, rx) = mpsc::channel();
        if let Some(stdout) = guard.child_mut().stdout.take() {
            spawn_log_reader(stdout, tx.clone());
        }
        if let Some(stderr) = guard.child_mut().stderr.take() {
            spawn_log_reader(stderr, tx.clone());
        }
        drop(tx);

        listener.set_nonblocking(true)?;
        let deadline = Instant::now() + cfg.connect_timeout;

        let mut video = accept_stream(&listener, deadline, "scrcpy video socket")?;
        // Use the shorter connect timeout for the metadata/codec handshake;
        // the steady-state read timeout is restored below after the session
        // is fully established.
        video.set_read_timeout(Some(cfg.connect_timeout))?;

        let mut audio = None;
        if cfg.audio {
            let stream = accept_stream(&listener, deadline, "scrcpy audio socket")?;
            stream.set_read_timeout(Some(cfg.read_timeout))?;
            audio = Some(stream);
        }

        let mut control = None;
        if cfg.control {
            let stream = accept_stream(&listener, deadline, "scrcpy control socket")?;
            stream.set_read_timeout(Some(cfg.read_timeout))?;
            control = Some(stream);
        }

        // Accept every socket before reading: the server may wait for all
        // channels before it starts streaming.
        let device_name = if cfg.device_meta {
            let mut meta = [0u8; 64];
            video.read_exact(&mut meta)?;
            let end = meta
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(meta.len());
            Some(String::from_utf8_lossy(&meta[..end]).into_owned())
        } else {
            None
        };

        let codec = protocol::read_codec(&mut video)?;
        let video_session = protocol::read_session(&mut video)?;
        video.set_read_timeout(Some(cfg.read_timeout))?;

        let display_id = if cfg.new_display {
            rx.recv_timeout(Duration::from_secs(5)).ok()
        } else {
            Some(0)
        };
        if let Some(id) = display_id {
            info!("virtual display id={id}");

            if cfg.force_freeform {
                adb.force_freeform(serial)?;
            }

            if cfg.set_display_windowing_mode {
                if let Err(error) = adb.set_display_windowing_mode(serial, id, 5) {
                    warn!("set-display-windowing-mode failed (expected on Android < 14): {error}");
                }
            }

            if let Some(package) = &cfg.start_app {
                if !cfg.start_app_delay.is_zero() {
                    std::thread::sleep(cfg.start_app_delay);
                }
                if cfg.start_app_via_control {
                    if let Some(stream) = control.as_mut() {
                        use std::io::Write;
                        let bytes = package.as_bytes();
                        if bytes.len() <= u8::MAX as usize {
                            stream.write_all(&[16, bytes.len() as u8])?;
                            stream.write_all(bytes)?;
                            stream.flush()?;
                            info!("sent START_APP for {package} on display {id}");
                        }
                    }
                } else {
                    let component = adb.resolve_launcher(serial, package)?;
                    adb.start_on_display(serial, id, &component)?;
                    info!("started {package} ({component}) on display {id}");
                }
            }
        } else {
            warn!("could not parse a virtual display id from scrcpy logs");
            if cfg.start_app.is_some() {
                warn!("start_app was requested but no display id is available");
            }
        }

        let child = guard.take();

        Ok(Self {
            serial: serial.to_string(),
            scid,
            port,
            display_id,
            codec,
            device_name,
            video_session,
            video,
            audio,
            control,
            adb: adb.clone(),
            child,
            remote,
            stopped: false,
        })
    }

    /// Read the next encoded video packet.
    ///
    /// Resizing a flexible virtual display makes the server start a new
    /// capture session on the same socket: a session packet (bit 63 set) with
    /// the new width/height precedes the next codec config and key frame. Those
    /// packets are absorbed here so callers only see media packets.
    pub fn read_packet(&mut self) -> Result<MediaPacket> {
        loop {
            let mut header = [0u8; 12];
            std::io::Read::read_exact(&mut self.video, &mut header)?;
            if header[0] & 0x80 != 0 {
                let width = u32::from_be_bytes(header[4..8].try_into().expect("4 bytes"));
                let height = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes"));
                let client_resized = header[3] & 1 != 0;
                self.video_session = crate::protocol::VideoSession {
                    width,
                    height,
                    client_resized,
                };
                info!(
                    "video capture session reset: {width}x{height} (client_resized={client_resized})"
                );
                continue;
            }
            return protocol::read_media_packet(header, &mut self.video);
        }
    }

    /// Stop the server and remove the adb reverse mapping. Idempotent.
    pub fn stop(&mut self) -> Result<()> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;

        let _ = self.video.shutdown(Shutdown::Both);
        if let Some(stream) = &self.audio {
            let _ = stream.shutdown(Shutdown::Both);
        }
        if let Some(stream) = &self.control {
            let _ = stream.shutdown(Shutdown::Both);
        }

        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = self.adb.reverse_remove(&self.serial, &self.remote);

        Ok(())
    }
}

impl Drop for ScrcpySession {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Kills the server and removes the reverse mapping if `start()` fails midway.
struct ChildGuard {
    child: Option<Child>,
    adb: Adb,
    serial: String,
    remote: String,
    armed: bool,
}

impl ChildGuard {
    fn new(child: Child, adb: Adb, serial: String, remote: String) -> Self {
        Self {
            child: Some(child),
            adb,
            serial,
            remote,
            armed: true,
        }
    }

    fn child_mut(&mut self) -> &mut Child {
        self.child.as_mut().expect("child is present until take()")
    }

    fn take(mut self) -> Child {
        self.armed = false;
        self.child.take().expect("child is present until take()")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = self.adb.reverse_remove(&self.serial, &self.remote);
    }
}

fn accept_stream(
    listener: &TcpListener,
    deadline: Instant,
    what: &'static str,
) -> Result<TcpStream> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // On some platforms an accepted socket inherits the listener's
                // non-blocking flag. Reads after accept must block (subject to
                // the explicit socket read timeout) instead of returning
                // EAGAIN/WouldBlock immediately.
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(Error::Timeout(what));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn spawn_log_reader<R: Read + Send + 'static>(reader: R, tx: Sender<i32>) {
    std::thread::spawn(move || {
        let reader = BufReader::new(reader);
        for line in reader.lines().map_while(|line| line.ok()) {
            info!("scrcpy: {line}");
            if let Some(rest) = line.split("(id=").nth(1) {
                if let Some(id) = rest.split(')').next() {
                    if let Ok(id) = id.trim().parse::<i32>() {
                        let _ = tx.send(id);
                    }
                }
            }
        }
    });
}

fn build_server_command(cfg: &SessionConfig, scid: u32) -> String {
    let mut args = vec![
        format!("CLASSPATH={}", cfg.server_remote_path),
        "app_process".to_string(),
        "/".to_string(),
        "com.genymobile.scrcpy.Server".to_string(),
        cfg.server_version.clone(),
        format!("scid={scid:08x}"),
        format!(
            "log_level={}",
            std::env::var("ANDROID_DESKTOP_SCRCPY_LOG")
                .ok()
                .map(|value| value.to_ascii_lowercase())
                .filter(|value| matches!(
                    value.as_str(),
                    "verbose" | "debug" | "info" | "warn" | "error"
                ))
                .unwrap_or_else(|| "info".to_string())
        ),
        format!("audio={}", cfg.audio),
        format!("control={}", cfg.control),
    ];

    if cfg.video_bit_rate > 0 {
        args.push(format!("video_bit_rate={}", cfg.video_bit_rate));
    }
    if cfg.max_fps > 0 {
        args.push(format!("max_fps={}", cfg.max_fps));
    }

    if cfg.new_display {
        args.push(format!(
            "new_display={}x{}/{}",
            cfg.width, cfg.height, cfg.dpi
        ));
        args.push(format!(
            "vd_system_decorations={}",
            cfg.vd_system_decorations
        ));
        if cfg.flex_display {
            args.push("flex_display=true".to_string());
        }
    }

    args.join(" ")
}

fn random_scid() -> u32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let scid = (nanos ^ (pid << 8)) & 0x7fff_ffff;
    if scid == 0 {
        1
    } else {
        scid
    }
}
