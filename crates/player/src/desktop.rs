//! A single-window desktop compositor: multiple Android apps in floating
//! windows, plus a bottom dock. This is the macOS-like "desktop canvas" mode.
//!
//! Each app still has its own Android virtual display and scrcpy session. The
//! compositor decodes each stream to an SDL texture and draws it into a
//! draggable/resizable frame.

use std::borrow::Cow;
use std::collections::HashMap;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use scrcpy_engine::{Adb, ScrcpySession, SessionConfig};
use sdl2::event::{Event, WindowEvent};
use sdl2::mouse::MouseButton;
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{BlendMode, Canvas, Texture, TextureCreator};
use sdl2::video::{Window, WindowContext};
use sdl2::AudioSubsystem;
use tracing::{info, warn};

use crate::appmeta::AppMeta;
use crate::audio::{AudioPlayer, AudioPlayerConfig};
use crate::chrome::Shapes;
use crate::clipboard::{ClipboardSyncConfig, ClipboardWorker};
use crate::decoder::{save_png, Frame, H264Decoder};
use crate::input::{
    ControlChannel, SharedWriter, ACTION_DOWN, ACTION_HOVER_MOVE, ACTION_MOVE, ACTION_UP,
    BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_TERTIARY, POINTER_ID_MOUSE,
};
use crate::keys::{android_keycode, android_meta};
use crate::layout::{self, SavedLayout};
use crate::text::TextRenderer;

const STATUS_HEIGHT: u32 = 30;
const TITLE_HEIGHT: u32 = 40;
const DOCK_HEIGHT: u32 = 86;
const DOCK_PANEL_HEIGHT: u32 = 64;
const MIN_WINDOW_WIDTH: u32 = 420;
const MIN_WINDOW_HEIGHT: u32 = 300;
const ICON_SIZE: u32 = 46;
const ICON_GAP: u32 = 16;
const WINDOW_RADIUS: u32 = 14;
const CONTENT_INSET: u32 = 6;
const SNAP_EDGE: i32 = 22;
// Launchpad-style launcher grid sizing.
const LAUNCHER_GRID_TOP: u32 = 142;
const LAUNCHER_GRID_BOTTOM: u32 = 62;
const DOCK_MAX_SCALE: f32 = 1.26;

pub struct DesktopOptions {
    pub adb: Adb,
    pub serial: String,
    pub server_jar: PathBuf,
    pub apps: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub app_width: u32,
    pub app_height: u32,
    pub dpi: u32,
    pub max_fps: u32,
    pub bit_rate: u32,
    pub audio: bool,
    pub clipboard: bool,
    pub layout_path: Option<std::path::PathBuf>,
    pub seconds: u64,
    pub title: String,
    pub helper: Option<PathBuf>,
    pub rpc_port: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LauncherFilter {
    All,
    User,
    System,
}

impl LauncherFilter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::User,
            Self::User => Self::System,
            Self::System => Self::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::User => "User",
            Self::System => "System",
        }
    }

    fn matches(self, entry: &LauncherEntry) -> bool {
        match self {
            Self::All => true,
            Self::User => !entry.system,
            Self::System => entry.system,
        }
    }
}

struct LauncherEntry {
    package: String,
    label: String,
    version: String,
    system: bool,
}

struct Launcher {
    open: bool,
    entries: Vec<LauncherEntry>,
    filtered: Vec<usize>,
    query: String,
    selected: usize,
    filter: LauncherFilter,
    error: Option<String>,
}

impl Launcher {
    fn new(packages: Vec<String>) -> Self {
        let mut entries: Vec<LauncherEntry> = packages
            .into_iter()
            .map(|package| LauncherEntry {
                label: package_label(&package),
                package,
                version: String::new(),
                system: false,
            })
            .collect();
        sort_launcher_entries(&mut entries);
        let mut launcher = Self {
            open: false,
            entries,
            filtered: Vec::new(),
            query: String::new(),
            selected: 0,
            filter: LauncherFilter::All,
            error: None,
        };
        launcher.refilter();
        launcher
    }

    fn apply_metadata(&mut self, metas: Vec<AppMeta>) {
        let selected_package = self.selected_package();
        let mut entries: Vec<LauncherEntry> = metas
            .into_iter()
            .map(|meta| LauncherEntry {
                version: format_version(&meta.version_name, meta.version_code),
                system: meta.system,
                label: if meta.label.trim().is_empty() {
                    package_label(&meta.package)
                } else {
                    meta.label
                },
                package: meta.package,
            })
            .collect();
        sort_launcher_entries(&mut entries);
        if !entries.is_empty() {
            self.entries = entries;
        }
        self.refilter();
        if let Some(package) = selected_package {
            if let Some(position) = self
                .filtered
                .iter()
                .position(|index| self.entries[*index].package == package)
            {
                self.selected = position;
            }
        }
    }

    fn label_for(&self, package: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|entry| entry.package == package)
            .map(|entry| entry.label.clone())
    }

    fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        self.filtered = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                self.filter.matches(entry)
                    && (query.is_empty()
                        || entry.package.to_lowercase().contains(&query)
                        || entry.label.to_lowercase().contains(&query)
                        || entry.version.to_lowercase().contains(&query))
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
    }

    fn set_query(&mut self, query: String) {
        self.query = query;
        self.refilter();
    }

    fn set_filter(&mut self, filter: LauncherFilter) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.refilter();
    }

    fn cycle_filter(&mut self) {
        self.filter = self.filter.next();
        self.refilter();
    }

    fn count(&self, filter: LauncherFilter) -> usize {
        self.entries
            .iter()
            .filter(|entry| filter.matches(entry))
            .count()
    }

    fn selected_package(&self) -> Option<String> {
        self.filtered
            .get(self.selected)
            .and_then(|index| self.entries.get(*index))
            .map(|entry| entry.package.clone())
    }

    /// Move the grid selection. Left/right move linearly across pages;
    /// up/down stay in the same column and wrap to the previous/next page.
    fn move_grid(&mut self, dx: i32, dy: i32, columns: usize, rows: usize, page_size: usize) {
        if self.filtered.is_empty() {
            self.selected = 0;
            return;
        }
        let columns = columns.max(1);
        let rows = rows.max(1);
        let page_size = page_size.max(1);
        let last = self.filtered.len() - 1;
        if dx != 0 {
            self.selected = (self.selected as i32 + dx).clamp(0, last as i32) as usize;
            return;
        }
        if dy == 0 {
            return;
        }
        let page = self.selected / page_size;
        let offset = self.selected % page_size;
        let col = offset % columns;
        let row = offset / columns;
        let target_row = row as i32 + dy;
        let target_page = if target_row < 0 {
            page as i32 - 1
        } else if target_row >= rows as i32 {
            page as i32 + 1
        } else {
            page as i32
        };
        if target_page < 0 {
            return;
        }
        let wrapped_row = if target_row < 0 {
            rows as i32 - 1
        } else if target_row >= rows as i32 {
            0
        } else {
            target_row
        };
        let target = target_page as usize * page_size + wrapped_row as usize * columns + col;
        if target <= last {
            self.selected = target;
        } else if target_page as usize > page {
            // Next page has fewer items in this column: move to its last item.
            self.selected = last;
        }
    }

    fn change_page(&mut self, delta: i32, page_size: usize) {
        if self.filtered.is_empty() {
            return;
        }
        let page_size = page_size.max(1);
        let pages = self.filtered.len().div_ceil(page_size);
        if pages <= 1 {
            return;
        }
        let current = (self.selected / page_size) as i32;
        let next = (current + delta).clamp(0, pages as i32 - 1) as usize;
        self.selected = (next * page_size).min(self.filtered.len() - 1);
    }

    fn set_page(&mut self, page: usize, page_size: usize) {
        if self.filtered.is_empty() {
            return;
        }
        let page_size = page_size.max(1);
        self.selected = (page * page_size).min(self.filtered.len() - 1);
    }

    fn select_home(&mut self) {
        self.selected = 0;
    }

    fn select_end(&mut self) {
        self.selected = self.filtered.len().saturating_sub(1);
    }
}

fn sort_launcher_entries(entries: &mut [LauncherEntry]) {
    entries.sort_by(|left, right| {
        left.label
            .to_lowercase()
            .cmp(&right.label.to_lowercase())
            .then_with(|| left.package.cmp(&right.package))
    });
}

fn format_version(name: &str, code: u64) -> String {
    let raw = name.trim();
    let name = if raw.is_empty() {
        String::new()
    } else if raw.to_ascii_lowercase().starts_with('v') {
        raw.to_string()
    } else {
        format!("v{raw}")
    };
    match (name.is_empty(), code > 0) {
        (false, true) => format!("{name} ({code})"),
        (false, false) => name,
        (true, true) => format!("({code})"),
        (true, false) => String::new(),
    }
}

#[derive(Default)]
struct IconStore<'a> {
    icons: HashMap<String, Texture<'a>>,
}

impl<'a> IconStore<'a> {
    fn install(&mut self, creator: &'a TextureCreator<WindowContext>, metas: &[AppMeta]) {
        for meta in metas {
            let Some(icon) = &meta.icon else {
                continue;
            };
            let mut texture = match creator.create_texture_static(
                PixelFormatEnum::RGBA32,
                icon.width,
                icon.height,
            ) {
                Ok(texture) => texture,
                Err(error) => {
                    eprintln!(
                        "icon texture allocation failed for {}: {error}",
                        meta.package
                    );
                    continue;
                }
            };
            if let Err(error) = texture.update(None, &icon.rgba, icon.width as usize * 4) {
                eprintln!("icon upload failed for {}: {error}", meta.package);
                continue;
            }
            texture.set_blend_mode(BlendMode::BLEND);
            self.icons.insert(meta.package.clone(), texture);
        }
    }

    fn get(&self, package: &str) -> Option<&Texture<'a>> {
        self.icons.get(package)
    }
}

enum InputCommand {
    Touch {
        action: u8,
        pointer_id: i64,
        x: i32,
        y: i32,
        screen_width: u16,
        screen_height: u16,
        pressure: f32,
        action_button: i32,
        buttons: i32,
    },
    Scroll {
        x: i32,
        y: i32,
        screen_width: u16,
        screen_height: u16,
        h_scroll: f32,
        v_scroll: f32,
        buttons: i32,
    },
    Key {
        action: u8,
        keycode: i32,
        repeat: i32,
        meta_state: i32,
    },
    Text(String),
    ResizeDisplay {
        width: u16,
        height: u16,
    },
}

struct AppWindow<'a> {
    id: usize,
    package: String,
    title: String,
    initial: String,
    input: Option<mpsc::SyncSender<InputCommand>>,
    input_writer: Option<thread::JoinHandle<()>>,
    audio: Option<AudioPlayer>,
    clipboard: Option<ClipboardWorker>,
    video_shutdown: TcpStream,
    thread: Option<thread::JoinHandle<()>>,
    display_width: u16,
    display_height: u16,
    rect: Rect,
    z: u32,
    minimized: bool,
    maximized: bool,
    restore_rect: Option<Rect>,
    snap_restore: Option<Rect>,
    color: Color,
    texture: Option<Texture<'a>>,
    texture_size: (u32, u32),
    requested_display_size: Option<(u16, u16)>,
}

impl<'a> AppWindow<'a> {
    fn title_rect(&self) -> Rect {
        Rect::new(
            self.rect.x(),
            self.rect.y(),
            self.rect.width(),
            TITLE_HEIGHT,
        )
    }

    fn content_rect(&self) -> Rect {
        Rect::new(
            self.rect.x(),
            self.rect.y() + TITLE_HEIGHT as i32,
            self.rect.width(),
            self.rect.height().saturating_sub(TITLE_HEIGHT),
        )
    }

    fn video_area(&self) -> Rect {
        let content = self.content_rect();
        inset_rect(content, CONTENT_INSET as i32)
    }

    fn video_rect(&self) -> Rect {
        fit_inside(
            self.video_area(),
            self.display_width as u32,
            self.display_height as u32,
        )
    }

    fn close_rect(&self) -> Rect {
        Rect::new(
            self.rect.x() + self.rect.width() as i32 - 30,
            self.rect.y() + 10,
            20,
            20,
        )
    }

    fn minimize_rect(&self) -> Rect {
        Rect::new(
            self.rect.x() + self.rect.width() as i32 - 58,
            self.rect.y() + 10,
            20,
            20,
        )
    }

    fn maximize_rect(&self) -> Rect {
        Rect::new(
            self.rect.x() + self.rect.width() as i32 - 86,
            self.rect.y() + 10,
            20,
            20,
        )
    }

    fn set_frame(
        &mut self,
        creator: &'a TextureCreator<WindowContext>,
        frame: Frame,
    ) -> Result<()> {
        let width = frame.width as u32;
        let height = frame.height as u32;

        if self.texture.is_none() || self.texture_size != (width, height) {
            if self.texture_size != (0, 0) {
                eprintln!(
                    "video resized for {}: {}x{} -> {}x{}",
                    self.package, self.texture_size.0, self.texture_size.1, width, height
                );
            }
            self.texture = Some(
                creator
                    .create_texture_streaming(PixelFormatEnum::RGBA32, width, height)
                    .map_err(|error| anyhow::anyhow!(error))?,
            );
            self.texture_size = (width, height);
        }

        self.texture
            .as_mut()
            .expect("texture created above")
            .update(None, &frame.data, frame.width * 4)
            .map_err(|error| anyhow::anyhow!(error))?;

        self.display_width = frame.width as u16;
        self.display_height = frame.height as u16;
        Ok(())
    }

    fn send_input(&self, command: InputCommand) {
        if let Some(input) = &self.input {
            let _ = input.try_send(command);
        }
    }

    fn shutdown(&mut self) {
        self.input.take();
        if let Some(writer) = self.input_writer.take() {
            let _ = writer.join();
        }
        self.clipboard.take();
        if let Some(audio) = self.audio.take() {
            let _ = audio.shutdown();
        }
        let _ = self.video_shutdown.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AppWindow<'_> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeEdge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl ResizeEdge {
    fn left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }
    fn right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }
    fn top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }
    fn bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapZone {
    LeftHalf,
    RightHalf,
    Maximize,
}

impl SnapZone {
    fn label(self) -> &'static str {
        match self {
            Self::LeftHalf => "Snap left half",
            Self::RightHalf => "Snap right half",
            Self::Maximize => "Maximize",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Drag {
    None,
    Move {
        id: usize,
        dx: i32,
        dy: i32,
        restore: Option<Rect>,
    },
    Resize {
        id: usize,
        edge: ResizeEdge,
        start: Rect,
        start_x: i32,
        start_y: i32,
    },
}

/// Smoothly animated dock magnification. Keyed by app id so launching or
/// closing an app does not shuffle the animation state of the others.
struct DockAnim {
    scales: HashMap<usize, f32>,
    labels: HashMap<usize, f32>,
    plus_scale: f32,
    plus_label: f32,
}

impl Default for DockAnim {
    fn default() -> Self {
        Self {
            scales: HashMap::new(),
            labels: HashMap::new(),
            plus_scale: 1.0,
            plus_label: 0.0,
        }
    }
}

impl DockAnim {
    fn scale_for(&self, id: usize) -> f32 {
        *self.scales.get(&id).unwrap_or(&1.0)
    }

    fn label_for(&self, id: usize) -> f32 {
        *self.labels.get(&id).unwrap_or(&0.0)
    }

    fn update(
        &mut self,
        apps: &[AppWindow<'_>],
        mouse: (i32, i32),
        width: u32,
        height: u32,
        dt: f32,
    ) -> bool {
        let panel = dock_panel(apps.len() + 1, width, height);
        let active = mouse.1 >= panel.y() - 22;
        let mut changed = false;

        self.scales
            .retain(|id, _| apps.iter().any(|app| app.id == *id));
        self.labels
            .retain(|id, _| apps.iter().any(|app| app.id == *id));

        for (index, app) in apps.iter().enumerate() {
            let base = dock_icon_rect(index, apps.len() + 1, width, height);
            let center_x = base.x() as f32 + base.width() as f32 / 2.0;
            let distance = (mouse.0 as f32 - center_x).abs();
            let range = ICON_SIZE as f32 * 1.9;
            let falloff = if active {
                (1.0 - distance / range).max(0.0)
            } else {
                0.0
            };
            let eased = falloff * falloff * (3.0 - 2.0 * falloff);
            let target_scale = 1.0 + (DOCK_MAX_SCALE - 1.0) * eased;
            let target_label = if base.contains_point(mouse) { 1.0 } else { 0.0 };

            let scale = approach(
                *self.scales.entry(app.id).or_insert(1.0),
                target_scale,
                dt,
                18.0,
            );
            let label = approach(
                *self.labels.entry(app.id).or_insert(0.0),
                target_label,
                dt,
                22.0,
            );
            if (scale - self.scale_for(app.id)).abs() > 0.001
                || (label - self.label_for(app.id)).abs() > 0.001
            {
                changed = true;
            }
            self.scales.insert(app.id, scale);
            self.labels.insert(app.id, label);
        }

        let plus = dock_plus_rect(apps.len(), width, height);
        let plus_hover = Rect::new(
            plus.x() - 4,
            plus.y() - 12,
            plus.width() + 8,
            plus.height() + 12,
        )
        .contains_point(mouse);
        let target_plus = if plus_hover { DOCK_MAX_SCALE } else { 1.0 };
        let target_label = if plus_hover { 1.0 } else { 0.0 };
        let plus_scale = approach(self.plus_scale, target_plus, dt, 18.0);
        let plus_label = approach(self.plus_label, target_label, dt, 22.0);
        if (plus_scale - self.plus_scale).abs() > 0.001
            || (plus_label - self.plus_label).abs() > 0.001
        {
            changed = true;
        }
        self.plus_scale = plus_scale;
        self.plus_label = plus_label;

        changed
    }
}

/// Cached status-bar strings so the video path does not allocate every frame.
#[derive(Default)]
struct StatusCache {
    focus_id: Option<usize>,
    count: usize,
    minute: u64,
    focus_title: String,
    focus_package: String,
    count_text: String,
    uptime_text: String,
    initialized: bool,
}

impl StatusCache {
    fn update(&mut self, apps: &[AppWindow<'_>], focused: Option<usize>, started: Instant) -> bool {
        let minute = started.elapsed().as_secs() / 60;
        let count = apps.len();
        let mut changed = !self.initialized;
        if self.focus_id != focused {
            self.focus_id = focused;
            self.focus_title.clear();
            self.focus_package.clear();
            if let Some(app) = focused.and_then(|id| apps.iter().find(|app| app.id == id)) {
                self.focus_title.push_str(&app.title);
                self.focus_package.push_str(&app.package);
            }
            changed = true;
        }
        if self.count != count {
            self.count = count;
            self.count_text = match count {
                1 => "1 window".to_string(),
                _ => format!("{count} windows"),
            };
            changed = true;
        }
        if !self.initialized || self.minute != minute {
            self.minute = minute;
            self.uptime_text = if minute < 60 {
                format!("up {minute}m")
            } else {
                format!("up {}h {:02}m", minute / 60, minute % 60)
            };
            changed = true;
        }
        if changed {
            self.initialized = true;
        }
        changed
    }
}

pub fn run(options: DesktopOptions) -> Result<()> {
    if options.apps.is_empty() {
        anyhow::bail!("desktop mode needs at least one app package");
    }

    let sdl = sdl2::init().map_err(anyhow::Error::msg)?;
    let video = sdl.video().map_err(anyhow::Error::msg)?;
    video.text_input().start();
    let audio_subsystem = sdl.audio().ok();
    let window = video
        .window(&options.title, options.width, options.height)
        .resizable()
        .position_centered()
        .build()
        .map_err(anyhow::Error::msg)?;

    let mut canvas = match window.into_canvas().accelerated().present_vsync().build() {
        Ok(canvas) => canvas,
        Err(_) => {
            let window = video
                .window(&options.title, options.width, options.height)
                .resizable()
                .position_centered()
                .build()
                .map_err(anyhow::Error::msg)?;
            window.into_canvas().build().map_err(anyhow::Error::msg)?
        }
    };
    eprintln!("desktop renderer: {}", canvas.info().name);
    crate::sync_canvas_logical_size(&mut canvas);
    canvas.set_blend_mode(BlendMode::BLEND);

    let _ = sdl2::hint::set("SDL_RENDER_SCALE_QUALITY", "linear");
    let texture_creator = canvas.texture_creator();
    let mut icon_store: IconStore = IconStore::default();
    let mut text = TextRenderer::new().map_err(anyhow::Error::msg)?;
    let mut shapes = Shapes::new(&texture_creator);
    let wallpaper = make_wallpaper(&texture_creator, options.width, options.height)
        .map_err(anyhow::Error::msg)?;

    let (frame_tx, frame_rx) = mpsc::channel();
    let mut apps = Vec::new();

    let saved = options
        .layout_path
        .as_deref()
        .map(layout::load)
        .unwrap_or_default();

    // Restore apps that were added from the dock launcher as well.
    let mut app_packages = options.apps.clone();
    for window in &saved.windows {
        if !app_packages.contains(&window.package) {
            app_packages.push(window.package.clone());
        }
    }

    if app_packages.is_empty() {
        anyhow::bail!("no app packages to start");
    }

    let mut audio_owner: Option<usize> = None;
    let mut audio_available = options.audio;
    let mut startup_errors: Vec<String> = Vec::new();
    for (index, package) in app_packages.iter().enumerate() {
        match start_app(
            &options,
            package,
            index,
            frame_tx.clone(),
            &mut audio_owner,
            &mut audio_available,
            audio_subsystem.as_ref(),
        ) {
            Ok(app) => {
                info!("app window ready: {package} ({:?})", app.rect);
                apps.push(app);
            }
            Err(error) => {
                warn!("could not start {package}: {error:#}");
                startup_errors.push(format!("{package}: {error:#}"));
            }
        }
    }

    if apps.is_empty() {
        anyhow::bail!(
            "no app windows could be started: {}",
            startup_errors.join("; ")
        );
    }

    let installed_packages = options
        .adb
        .list_packages(&options.serial, false)
        .unwrap_or_default();
    let mut launcher = Launcher::new(installed_packages);
    if std::env::var_os("ANDROID_DESKTOP_LAUNCHER").is_some() {
        launcher.open = true;
    }

    let rpc_rx = options
        .rpc_port
        .and_then(|port| match crate::rpc::spawn(port) {
            Ok(rx) => Some(rx),
            Err(error) => {
                eprintln!("rpc listener failed on port {port}: {error}");
                None
            }
        });
    let mut pending_snapshots: Vec<crate::rpc::RpcRequest> = Vec::new();

    // Load labels, versions and icons from the on-device helper in the
    // background; the launcher works with package names until this arrives.
    let (meta_tx, meta_rx) = mpsc::channel::<Vec<AppMeta>>();
    if let Some(helper) = options.helper.clone() {
        let adb = options.adb.clone();
        let serial = options.serial.clone();
        thread::spawn(move || match crate::appmeta::load(&adb, &serial, &helper) {
            Ok(metas) => {
                let _ = meta_tx.send(metas);
            }
            Err(error) => eprintln!("app metadata unavailable: {error:#}"),
        });
    }

    let mut view_width = options.width;
    let mut view_height = options.height;
    layout(&mut apps, view_width, view_height);
    apply_saved(&mut apps, &saved, view_width, view_height);
    for app in apps.iter_mut() {
        request_display_resize(app);
    }

    let mut event_pump = sdl.event_pump().map_err(anyhow::Error::msg)?;
    let mut focused: Option<usize> = topmost_visible(&apps);
    let mut next_z = apps.iter().map(|app| app.z).max().unwrap_or(0) + 1;
    let mut drag = Drag::None;
    let mut active_touch: Option<usize> = None;
    let mut last_title_click: Option<(Instant, usize)> = None;
    let mut last_mouse = (0i32, 0i32);
    let mut buttons = 0i32;
    let mut last_input_at = Instant::now();
    let mut last_sent_point: Option<(usize, i32, i32)> = None;
    let started = Instant::now();
    let frame_budget = Duration::from_micros(16_667);
    let mut dirty = true;
    let mut latest_frames: Vec<Option<Frame>> = Vec::new();
    let mut order_scratch: Vec<usize> = Vec::new();
    let mut status = StatusCache::default();
    let mut dock_anim = DockAnim::default();
    let mut last_frame_at = Instant::now();
    let mut caret_phase = true;
    let mut last_resize_request: Option<(u16, u16, Instant)> = None;
    let mut ended_notified: Vec<usize> = Vec::new();

    // Internal, environment-gated screenshot support used by CI and the
    // Ubuntu/Xvfb documentation captures. It does not affect normal runs.
    let capture_path = std::env::var_os("ANDROID_DESKTOP_SCREENSHOT").map(PathBuf::from);
    let capture_after = std::env::var("ANDROID_DESKTOP_SCREENSHOT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(3));
    let mut captured = false;

    loop {
        let frame_start = Instant::now();
        if options.seconds > 0 && started.elapsed() >= Duration::from_secs(options.seconds) {
            return finish(apps, frame_rx, options.layout_path.as_deref());
        }

        if let Ok(metas) = meta_rx.try_recv() {
            icon_store.install(&texture_creator, &metas);
            for app in apps.iter_mut() {
                if let Some(meta) = metas.iter().find(|meta| meta.package == app.package) {
                    app.title = meta.label.clone();
                }
            }
            info!("app metadata loaded: {} entries", metas.len());
            launcher.apply_metadata(metas);
            // Force the status bar to pick up the localized app label.
            status.focus_id = None;
            dirty = true;
        }

        if let Some(rx) = &rpc_rx {
            while let Ok(request) = rx.try_recv() {
                pending_snapshots.push(request);
                dirty = true;
            }
        }

        let mut had_event = false;
        for event in event_pump.poll_iter() {
            had_event = true;
            if launcher.open {
                let grid = launcher_grid(view_width, view_height);
                match event {
                    Event::Quit { .. } => {
                        return finish(apps, frame_rx, options.layout_path.as_deref())
                    }
                    Event::MouseMotion { x, y, .. } => {
                        last_mouse = (x, y);
                        if let Some(index) =
                            launcher_cell_at(&launcher, x, y, view_width, view_height)
                        {
                            launcher.selected = index;
                        }
                    }
                    Event::MouseButtonDown { x, y, .. } => {
                        last_mouse = (x, y);
                        if launcher_close_rect(view_width, view_height).contains_point((x, y)) {
                            launcher.open = false;
                        } else if !launcher.query.is_empty()
                            && launcher_clear_rect(view_width, view_height).contains_point((x, y))
                        {
                            launcher.set_query(String::new());
                        } else if let Some((filter, _)) =
                            launcher_chip_rects(&text, &launcher, view_width, view_height)
                                .into_iter()
                                .find(|(_, rect)| rect.contains_point((x, y)))
                        {
                            launcher.set_filter(filter);
                        } else if let Some(page) =
                            launcher_page_dot_at(&launcher, x, y, view_width, view_height)
                        {
                            launcher.set_page(page, grid.page_size);
                        } else if let Some(index) =
                            launcher_cell_at(&launcher, x, y, view_width, view_height)
                        {
                            launcher.selected = index;
                            if let Some(package) = launcher.selected_package() {
                                if let Err(error) = open_package(
                                    &options,
                                    view_width,
                                    view_height,
                                    &mut apps,
                                    &mut launcher,
                                    &package,
                                    &frame_tx,
                                    &mut next_z,
                                    &mut focused,
                                    &mut audio_owner,
                                    &mut audio_available,
                                    audio_subsystem.as_ref(),
                                ) {
                                    launcher.error = Some(error);
                                }
                            }
                        } else if launcher_search_rect(view_width, view_height)
                            .contains_point((x, y))
                        {
                            // Clicking the search field keeps Launchpad open.
                        } else {
                            // Clicking empty space closes Launchpad, like macOS.
                            launcher.open = false;
                        }
                    }
                    Event::MouseWheel { y, .. } => {
                        if y != 0 {
                            launcher.change_page(if y < 0 { 1 } else { -1 }, grid.page_size);
                        }
                    }
                    Event::KeyDown {
                        keycode, keymod, ..
                    } => match keycode {
                        Some(sdl2::keyboard::Keycode::ESCAPE) => launcher.open = false,
                        Some(sdl2::keyboard::Keycode::TAB) => launcher.cycle_filter(),
                        Some(sdl2::keyboard::Keycode::SPACE)
                            if keymod.intersects(
                                sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD,
                            ) =>
                        {
                            launcher.open = false;
                        }
                        Some(sdl2::keyboard::Keycode::BACKSPACE) => {
                            let mut query = launcher.query.clone();
                            if keymod.intersects(
                                sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD,
                            ) {
                                query.clear();
                            } else {
                                query.pop();
                            }
                            launcher.set_query(query);
                        }
                        Some(sdl2::keyboard::Keycode::RETURN) => {
                            if let Some(package) = launcher.selected_package() {
                                if let Err(error) = open_package(
                                    &options,
                                    view_width,
                                    view_height,
                                    &mut apps,
                                    &mut launcher,
                                    &package,
                                    &frame_tx,
                                    &mut next_z,
                                    &mut focused,
                                    &mut audio_owner,
                                    &mut audio_available,
                                    audio_subsystem.as_ref(),
                                ) {
                                    launcher.error = Some(error);
                                }
                            }
                        }
                        Some(sdl2::keyboard::Keycode::LEFT) => {
                            launcher.move_grid(-1, 0, grid.columns, grid.rows, grid.page_size)
                        }
                        Some(sdl2::keyboard::Keycode::RIGHT) => {
                            launcher.move_grid(1, 0, grid.columns, grid.rows, grid.page_size)
                        }
                        Some(sdl2::keyboard::Keycode::UP) => {
                            launcher.move_grid(0, -1, grid.columns, grid.rows, grid.page_size)
                        }
                        Some(sdl2::keyboard::Keycode::DOWN) => {
                            launcher.move_grid(0, 1, grid.columns, grid.rows, grid.page_size)
                        }
                        Some(sdl2::keyboard::Keycode::PAGEDOWN) => {
                            launcher.change_page(1, grid.page_size)
                        }
                        Some(sdl2::keyboard::Keycode::PAGEUP) => {
                            launcher.change_page(-1, grid.page_size)
                        }
                        Some(sdl2::keyboard::Keycode::HOME) => launcher.select_home(),
                        Some(sdl2::keyboard::Keycode::END) => launcher.select_end(),
                        _ => {}
                    },
                    Event::TextInput { text, .. } => {
                        let mut query = launcher.query.clone();
                        query.push_str(&text);
                        launcher.set_query(query);
                    }
                    _ => {}
                }
                continue;
            }

            match event {
                Event::Quit { .. } => {
                    return finish(apps, frame_rx, options.layout_path.as_deref())
                }
                Event::MouseMotion { x, y, .. } => {
                    last_mouse = (x, y);
                    match drag {
                        Drag::Move {
                            id,
                            mut dx,
                            mut dy,
                            restore,
                        } => {
                            if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
                                if let Some(restore) = restore {
                                    let work = work_area(view_width, view_height);
                                    let ratio = ((x - app.rect.x()) as f32
                                        / app.rect.width().max(1) as f32)
                                        .clamp(0.0, 1.0);
                                    let new_x = x - (ratio * restore.width() as f32) as i32;
                                    let new_y = y - (TITLE_HEIGHT as f32 * 0.5) as i32;
                                    let max_x = work.right().saturating_sub(restore.width() as i32);
                                    let max_y =
                                        work.bottom().saturating_sub(restore.height() as i32);
                                    app.rect = Rect::new(
                                        new_x.clamp(work.x(), max_x.max(work.x())),
                                        new_y.clamp(work.y(), max_y.max(work.y())),
                                        restore.width(),
                                        restore.height(),
                                    );
                                    app.maximized = false;
                                    app.restore_rect = None;
                                    app.snap_restore = None;
                                    dx = x - app.rect.x();
                                    dy = y - app.rect.y();
                                    drag = Drag::Move {
                                        id,
                                        dx,
                                        dy,
                                        restore: None,
                                    };
                                    request_display_resize(app);
                                }

                                let work = work_area(view_width, view_height);
                                let max_x = work.right().saturating_sub(app.rect.width() as i32);
                                let max_y = work.bottom().saturating_sub(app.rect.height() as i32);
                                app.rect
                                    .set_x((x - dx).clamp(work.x(), max_x.max(work.x())));
                                app.rect
                                    .set_y((y - dy).clamp(work.y(), max_y.max(work.y())));
                            }
                        }
                        Drag::Resize {
                            id,
                            edge,
                            start,
                            start_x,
                            start_y,
                        } => {
                            if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
                                let dx = x - start_x;
                                let dy = y - start_y;
                                let work = work_area(view_width, view_height);
                                let min_width = MIN_WINDOW_WIDTH.min(work.width()) as i32;
                                let min_height = MIN_WINDOW_HEIGHT.min(work.height()) as i32;
                                let mut left = start.x();
                                let mut right = start.right();
                                let mut top = start.y();
                                let mut bottom = start.bottom();

                                if edge.left() {
                                    left = (start.x() + dx)
                                        .min(start.right() - min_width)
                                        .max(work.x());
                                }
                                if edge.right() {
                                    right = (start.right() + dx)
                                        .max(start.x() + min_width)
                                        .min(work.right());
                                }
                                if edge.top() {
                                    top = (start.y() + dy)
                                        .min(start.bottom() - min_height)
                                        .max(work.y());
                                }
                                if edge.bottom() {
                                    bottom = (start.bottom() + dy)
                                        .max(start.y() + min_height)
                                        .min(work.bottom());
                                }

                                app.rect = Rect::new(
                                    left,
                                    top,
                                    (right - left).max(1) as u32,
                                    (bottom - top).max(1) as u32,
                                );
                                // Live preview: the texture scales immediately;
                                // tell the device to reflow at the new size too
                                // (throttled; the server debounces resizes).
                                let area = app.video_area();
                                if area.width() > 0 && area.height() > 0 {
                                    let desired = (
                                        area.width().clamp(64, 4096) as u16,
                                        area.height().clamp(64, 4096) as u16,
                                    );
                                    let due = match last_resize_request {
                                        Some((w, h, at)) => {
                                            (w != desired.0 || h != desired.1)
                                                && at.elapsed() >= Duration::from_millis(250)
                                        }
                                        None => true,
                                    };
                                    if due {
                                        last_resize_request =
                                            Some((desired.0, desired.1, Instant::now()));
                                        request_display_resize(app);
                                    }
                                }
                            }
                        }
                        Drag::None => {
                            let mut send_pointer =
                                |app: &AppWindow<'_>, action: u8, pressure: f32, buttons: i32| {
                                    let now = Instant::now();
                                    if last_sent_point == Some((app.id, x, y))
                                        || now.duration_since(last_input_at)
                                            < Duration::from_millis(8)
                                    {
                                        return;
                                    }
                                    last_input_at = now;
                                    last_sent_point = Some((app.id, x, y));
                                    let (dx, dy) = map_to_app(x, y, app);
                                    app.send_input(InputCommand::Touch {
                                        action,
                                        pointer_id: POINTER_ID_MOUSE,
                                        x: dx,
                                        y: dy,
                                        screen_width: app.display_width,
                                        screen_height: app.display_height,
                                        pressure,
                                        action_button: 0,
                                        buttons,
                                    });
                                };

                            if let Some(id) = active_touch {
                                if let Some(app) = apps.iter().find(|app| app.id == id) {
                                    send_pointer(app, ACTION_MOVE, 1.0, buttons);
                                }
                            } else if let Some(index) = app_at(&apps, x, y) {
                                if apps[index].content_rect().contains_point((x, y)) {
                                    send_pointer(&apps[index], ACTION_HOVER_MOVE, 0.0, 0);
                                }
                            }
                        }
                    }
                }
                Event::MouseButtonDown {
                    mouse_btn, x, y, ..
                } => {
                    last_mouse = (x, y);
                    last_sent_point = None;
                    let mask = mouse_button_mask(mouse_btn);

                    if dock_plus_hit(apps.len(), x, y, view_width, view_height, &dock_anim) {
                        launcher.open = true;
                        launcher.error = None;
                        launcher.set_query(String::new());
                        continue;
                    }

                    if let Some(index) = dock_hit(&apps, x, y, view_width, view_height, &dock_anim)
                    {
                        let id = apps[index].id;
                        let minimized = apps[index].minimized;
                        let was_focused = focused == Some(id);
                        if minimized || !was_focused {
                            focus(&mut apps, id, &mut focused, &mut next_z);
                        } else {
                            apps[index].minimized = true;
                            focused = topmost_visible(&apps);
                        }
                        continue;
                    }

                    let Some(index) = app_at(&apps, x, y) else {
                        focused = None;
                        continue;
                    };

                    let close = apps[index].close_rect().contains_point((x, y));
                    let minimize = apps[index].minimize_rect().contains_point((x, y));
                    let maximize = apps[index].maximize_rect().contains_point((x, y));
                    if maximize {
                        let id = apps[index].id;
                        focus(&mut apps, id, &mut focused, &mut next_z);
                        toggle_maximize(&mut apps[index], view_width, view_height);
                        request_display_resize(&mut apps[index]);
                        continue;
                    }
                    if close {
                        let id = apps[index].id;
                        close_app(&mut apps, id, &mut focused, &mut audio_owner);
                        continue;
                    }
                    if minimize {
                        apps[index].minimized = true;
                        let id = apps[index].id;
                        if focused == Some(id) {
                            focused = topmost_visible(&apps);
                        }
                        continue;
                    }

                    let id = apps[index].id;
                    focus(&mut apps, id, &mut focused, &mut next_z);

                    if let Some(edge) = resize_edge_at(&apps[index], x, y) {
                        apps[index].snap_restore = None;
                        drag = Drag::Resize {
                            id,
                            edge,
                            start: apps[index].rect,
                            start_x: x,
                            start_y: y,
                        };
                    } else if apps[index].title_rect().contains_point((x, y)) {
                        let now = Instant::now();
                        let double_click = matches!(
                            last_title_click,
                            Some((last_time, last_id))
                                if last_id == id
                                    && now.duration_since(last_time) < Duration::from_millis(350)
                        );
                        last_title_click = Some((now, id));

                        if double_click {
                            toggle_maximize(&mut apps[index], view_width, view_height);
                            request_display_resize(&mut apps[index]);
                            drag = Drag::None;
                        } else {
                            let restore = if apps[index].maximized {
                                apps[index].restore_rect
                            } else {
                                apps[index].snap_restore
                            };
                            drag = Drag::Move {
                                id,
                                dx: x - apps[index].rect.x(),
                                dy: y - apps[index].rect.y(),
                                restore,
                            };
                        }
                    } else if apps[index].content_rect().contains_point((x, y)) {
                        let app = &apps[index];
                        let (dx, dy) = map_to_app(x, y, app);
                        app.send_input(InputCommand::Touch {
                            action: ACTION_DOWN,
                            pointer_id: POINTER_ID_MOUSE,
                            x: dx,
                            y: dy,
                            screen_width: app.display_width,
                            screen_height: app.display_height,
                            pressure: 1.0,
                            action_button: mask.unwrap_or(BUTTON_PRIMARY),
                            buttons: mask.unwrap_or(BUTTON_PRIMARY),
                        });
                        active_touch = Some(id);
                        buttons = mask.unwrap_or(BUTTON_PRIMARY);
                    }
                }
                Event::MouseButtonUp {
                    mouse_btn, x, y, ..
                } => {
                    last_mouse = (x, y);
                    last_sent_point = None;
                    let mask = mouse_button_mask(mouse_btn).unwrap_or(0);
                    if let Some(id) = active_touch.take() {
                        if let Some(app) = apps.iter().find(|app| app.id == id) {
                            let (dx, dy) = map_to_app(x, y, app);
                            app.send_input(InputCommand::Touch {
                                action: ACTION_UP,
                                pointer_id: POINTER_ID_MOUSE,
                                x: dx,
                                y: dy,
                                screen_width: app.display_width,
                                screen_height: app.display_height,
                                pressure: 0.0,
                                action_button: mask,
                                buttons: 0,
                            });
                        }
                    }
                    buttons = 0;

                    match drag {
                        Drag::Move { id, .. } => {
                            if let Some(zone) = snap_zone_at(x, y, view_width, view_height) {
                                if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
                                    match zone {
                                        SnapZone::LeftHalf => {
                                            snap_half(app, true, view_width, view_height)
                                        }
                                        SnapZone::RightHalf => {
                                            snap_half(app, false, view_width, view_height)
                                        }
                                        SnapZone::Maximize => {
                                            if !app.maximized {
                                                toggle_maximize(app, view_width, view_height);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
                                request_display_resize(app);
                            }
                        }
                        Drag::Resize { id, .. } => {
                            if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
                                request_display_resize(app);
                            }
                        }
                        Drag::None => {}
                    }

                    drag = Drag::None;
                }
                Event::Window {
                    win_event: WindowEvent::Resized(width, height),
                    ..
                } => {
                    if width > 0
                        && height > 0
                        && (width as u32 != view_width || height as u32 != view_height)
                    {
                        view_width = width as u32;
                        view_height = height as u32;
                        crate::sync_canvas_logical_size(&mut canvas);
                        clamp_windows(&mut apps, view_width, view_height);
                        for app in apps.iter_mut() {
                            request_display_resize(app);
                        }
                        dirty = true;
                    }
                }
                Event::MouseWheel { y, .. } => {
                    if let Some(index) = app_at(&apps, last_mouse.0, last_mouse.1) {
                        let app = &apps[index];
                        if app
                            .content_rect()
                            .contains_point((last_mouse.0, last_mouse.1))
                        {
                            let (dx, dy) = map_to_app(last_mouse.0, last_mouse.1, app);
                            app.send_input(InputCommand::Scroll {
                                x: dx,
                                y: dy,
                                screen_width: app.display_width,
                                screen_height: app.display_height,
                                h_scroll: 0.0,
                                v_scroll: -(y as f32),
                                buttons,
                            });
                        }
                    }
                }
                Event::KeyDown {
                    keycode,
                    keymod,
                    repeat,
                    ..
                } => {
                    let ctrl = keymod
                        .intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD);
                    if ctrl {
                        match keycode {
                            Some(sdl2::keyboard::Keycode::TAB) => {
                                cycle_focus(&mut apps, &mut focused, &mut next_z);
                                continue;
                            }
                            Some(sdl2::keyboard::Keycode::Q) => {
                                if let Some(id) = focused {
                                    close_app(&mut apps, id, &mut focused, &mut audio_owner);
                                }
                                continue;
                            }
                            Some(sdl2::keyboard::Keycode::M) => {
                                if let Some(id) = focused {
                                    if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
                                        app.minimized = true;
                                        focused = topmost_visible(&apps);
                                    }
                                }
                                continue;
                            }
                            Some(sdl2::keyboard::Keycode::SPACE) => {
                                launcher.open = true;
                                launcher.error = None;
                                launcher.set_query(String::new());
                                continue;
                            }
                            _ => {}
                        }
                    }
                    if let Some(app_id) = focused {
                        if let Some(app) = apps.iter_mut().find(|app| app.id == app_id) {
                            if app.minimized {
                                continue;
                            }
                            if let Some(code) = keycode.and_then(android_keycode) {
                                app.send_input(InputCommand::Key {
                                    action: ACTION_DOWN,
                                    keycode: code,
                                    repeat: repeat as i32,
                                    meta_state: android_meta(keymod),
                                });
                            }
                        }
                    }
                }
                Event::KeyUp {
                    keycode, keymod, ..
                } => {
                    let ctrl = keymod
                        .intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD);
                    if ctrl
                        && matches!(
                            keycode,
                            Some(sdl2::keyboard::Keycode::TAB)
                                | Some(sdl2::keyboard::Keycode::Q)
                                | Some(sdl2::keyboard::Keycode::M)
                                | Some(sdl2::keyboard::Keycode::SPACE)
                        )
                    {
                        continue;
                    }
                    if let Some(app_id) = focused {
                        if let Some(app) = apps.iter_mut().find(|app| app.id == app_id) {
                            if app.minimized {
                                continue;
                            }
                            if let Some(code) = keycode.and_then(android_keycode) {
                                app.send_input(InputCommand::Key {
                                    action: ACTION_UP,
                                    keycode: code,
                                    repeat: 0,
                                    meta_state: android_meta(keymod),
                                });
                            }
                        }
                    }
                }
                Event::TextInput { text, .. } => {
                    if !text.is_ascii() {
                        if let Some(app_id) = focused {
                            if let Some(app) = apps.iter_mut().find(|app| app.id == app_id) {
                                if !app.minimized {
                                    app.send_input(InputCommand::Text(text.clone()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // Drain the channel but upload only the newest frame per app; decoding
        // can outrun the compositor, and uploading every frame adds latency.
        if latest_frames.len() != apps.len() {
            latest_frames.resize_with(apps.len(), || None);
        }
        for slot in latest_frames.iter_mut() {
            *slot = None;
        }
        while let Ok((id, frame)) = frame_rx.try_recv() {
            if let Some(index) = apps.iter().position(|app| app.id == id) {
                latest_frames[index] = Some(frame);
            }
        }
        let mut got_frame = false;
        for (app, slot) in apps.iter_mut().zip(latest_frames.iter_mut()) {
            if let Some(frame) = slot.take() {
                got_frame = true;
                if let Err(error) = app.set_frame(&texture_creator, frame) {
                    eprintln!("frame update failed: {error}");
                }
            }
        }
        if got_frame || had_event {
            dirty = true;
        }

        let now = Instant::now();
        let dt = now.duration_since(last_frame_at).as_secs_f32().min(0.05);
        last_frame_at = now;
        if dock_anim.update(&apps, last_mouse, view_width, view_height, dt) {
            dirty = true;
        }
        if status.update(&apps, focused, started) {
            dirty = true;
        }
        if launcher.open {
            let phase = (started.elapsed().as_millis() / 530) % 2 == 0;
            if phase != caret_phase {
                caret_phase = phase;
                dirty = true;
            }
        }
        // Repaint once when a session ends so the "Session ended" overlay
        // appears even if no more video frames arrive.
        ended_notified.retain(|id| apps.iter().any(|app| app.id == *id));
        for app in &apps {
            let ended = app
                .thread
                .as_ref()
                .is_some_and(|thread| thread.is_finished());
            if ended && !ended_notified.contains(&app.id) {
                ended_notified.push(app.id);
                dirty = true;
            }
        }
        if capture_path.is_some() && !captured && started.elapsed() >= capture_after {
            dirty = true;
        }

        let snap_preview = if matches!(drag, Drag::Move { .. }) {
            snap_zone_at(last_mouse.0, last_mouse.1, view_width, view_height)
        } else {
            None
        };

        if dirty {
            draw_desktop(
                &mut canvas,
                &texture_creator,
                &mut text,
                &mut shapes,
                &apps,
                focused,
                view_width,
                view_height,
                last_mouse,
                &wallpaper,
                snap_preview,
                &dock_anim,
                &status,
                &icon_store,
                &mut order_scratch,
            )
            .map_err(anyhow::Error::msg)?;

            // On-demand native UI snapshots for the 3D hierarchy inspector.
            // Read back the render target right after drawing so the pixels are
            // guaranteed to be current (before the buffer swap).
            if !pending_snapshots.is_empty() {
                for request in pending_snapshots.drain(..) {
                    let crate::rpc::RpcRequest::Snapshot { package, reply } = request;
                    let result = capture_app_snapshot(&mut canvas, &apps, &package);
                    let _ = reply.send(result);
                }
            }

            if launcher.open {
                draw_launcher(
                    &mut canvas,
                    &texture_creator,
                    &mut text,
                    &mut shapes,
                    &launcher,
                    &apps,
                    view_width,
                    view_height,
                    last_mouse,
                    caret_phase,
                    &icon_store,
                    &wallpaper,
                )
                .map_err(anyhow::Error::msg)?;
            }

            if !captured {
                if let Some(path) = &capture_path {
                    if started.elapsed() >= capture_after {
                        captured = true;
                        if let Err(error) = capture_canvas(&mut canvas, path) {
                            eprintln!("screenshot failed: {error}");
                        }
                    }
                }
            }

            canvas.present();
            dirty = false;
        }

        if let Some(remaining) = frame_budget.checked_sub(frame_start.elapsed()) {
            thread::sleep(remaining);
        }
    }
}

fn start_app<'a>(
    options: &DesktopOptions,
    package: &str,
    id: usize,
    frame_tx: Sender<(usize, Frame)>,
    audio_owner: &mut Option<usize>,
    audio_available: &mut bool,
    audio_subsystem: Option<&AudioSubsystem>,
) -> Result<AppWindow<'a>> {
    let mut audio_enabled = options.audio && *audio_available && audio_owner.is_none();
    let mut config = SessionConfig {
        width: options.app_width,
        height: options.app_height,
        dpi: options.dpi,
        video_bit_rate: options.bit_rate,
        max_fps: options.max_fps,
        audio: audio_enabled,
        control: true,
        flex_display: true,
        start_app: Some(package.to_string()),
        start_app_via_control: true,
        start_app_delay: Duration::from_millis(800),
        force_freeform: true,
        vd_system_decorations: false,
        read_timeout: Duration::from_secs(300),
        ..SessionConfig::default()
    };

    // The scrcpy server exits when AudioRecord cannot be created (common on
    // redroid/emulators), sometimes before the audio socket is accepted.
    // Retry the session without audio and remember it for the whole canvas.
    let mut session =
        match ScrcpySession::start(&options.adb, &options.serial, &options.server_jar, &config) {
            Ok(session) => session,
            Err(error) if audio_enabled => {
                eprintln!("audio session failed: {error:#}; retrying without audio");
                *audio_available = false;
                audio_enabled = false;
                config.audio = false;
                ScrcpySession::start(&options.adb, &options.serial, &options.server_jar, &config)
                    .with_context(|| format!("start {package} without audio"))?
            }
            Err(error) => return Err(error).with_context(|| format!("start {package}")),
        };

    let control = session
        .control
        .take()
        .context("scrcpy control socket is disabled")?;
    let shared_writer = SharedWriter::new(control.try_clone().context("clone control socket")?);
    let clipboard = if options.clipboard {
        let read = control.try_clone().context("clone control read socket")?;
        ClipboardWorker::spawn_system(read, shared_writer.clone(), ClipboardSyncConfig::default())
            .map_err(|error| {
                eprintln!("clipboard worker disabled: {error}");
                error
            })
            .ok()
    } else {
        None
    };
    let mut audio = None;
    let mut audio_unavailable = false;
    if audio_enabled {
        match session.audio.take() {
            Some(stream) => match audio_subsystem {
                Some(subsystem) => match AudioPlayer::start_tcp_with_subsystem(
                    stream,
                    subsystem,
                    AudioPlayerConfig::default(),
                ) {
                    Ok(player) => audio = Some(player),
                    Err(error) => {
                        eprintln!("audio disabled: {error}");
                        audio_unavailable = true;
                    }
                },
                None => {
                    eprintln!("audio disabled: no SDL audio device");
                    audio_unavailable = true;
                }
            },
            None => {
                eprintln!("audio disabled: the device did not open an audio stream");
                audio_unavailable = true;
            }
        }
    }

    if audio_unavailable {
        // Devices without an audio HAL (for example redroid) terminate the
        // scrcpy server when AudioRecord fails. Restart this app's session
        // without audio and remember that audio is unusable for the canvas.
        *audio_available = false;
        session.stop().context("stopping audio-less session")?;
        return start_app(
            options,
            package,
            id,
            frame_tx,
            audio_owner,
            audio_available,
            audio_subsystem,
        );
    }

    if audio.is_some() {
        *audio_owner = Some(id);
    }

    let (input_tx, input_rx) = mpsc::sync_channel::<InputCommand>(256);
    let input_writer = thread::spawn(move || {
        let control = ControlChannel::new(shared_writer);
        while let Ok(command) = input_rx.recv() {
            match command {
                InputCommand::Touch {
                    action,
                    pointer_id,
                    x,
                    y,
                    screen_width,
                    screen_height,
                    pressure,
                    action_button,
                    buttons,
                } => {
                    let _ = control.inject_touch(
                        action,
                        pointer_id,
                        x,
                        y,
                        screen_width,
                        screen_height,
                        pressure,
                        action_button,
                        buttons,
                    );
                }
                InputCommand::Scroll {
                    x,
                    y,
                    screen_width,
                    screen_height,
                    h_scroll,
                    v_scroll,
                    buttons,
                } => {
                    let _ = control.inject_scroll(
                        x,
                        y,
                        screen_width,
                        screen_height,
                        h_scroll,
                        v_scroll,
                        buttons,
                    );
                }
                InputCommand::Key {
                    action,
                    keycode,
                    repeat,
                    meta_state,
                } => {
                    let _ = control.inject_keycode(action, keycode, repeat, meta_state);
                }
                InputCommand::Text(text) => {
                    let _ = control.inject_text(&text);
                }
                InputCommand::ResizeDisplay { width, height } => {
                    let _ = control.resize_display(width, height);
                }
            }
        }
    });
    let video_shutdown = session.video.try_clone().context("clone video socket")?;
    let display_width = session.video_session.width as u16;
    let display_height = session.video_session.height as u16;

    let package_for_thread = package.to_string();
    let thread = thread::spawn(move || {
        let mut decoder = match H264Decoder::new() {
            Ok(decoder) => decoder,
            Err(error) => {
                eprintln!("decoder init failed: {error}");
                return;
            }
        };

        loop {
            match session.read_packet() {
                Ok(packet) => match decoder.decode(&packet.data) {
                    Ok(Some(frame)) => {
                        if frame_tx.send((id, frame)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => eprintln!("decode error: {error}"),
                },
                Err(error) => {
                    eprintln!("video ended for {package_for_thread}: {error}");
                    break;
                }
            }
        }

        let _ = session.stop();
    });

    Ok(AppWindow {
        id,
        package: package.to_string(),
        title: title_for(package),
        initial: initial_for(package),
        input: Some(input_tx),
        input_writer: Some(input_writer),
        audio,
        clipboard,
        video_shutdown,
        thread: Some(thread),
        display_width,
        display_height,
        rect: Rect::new(80, 80, 640, 440),
        z: id as u32,
        minimized: false,
        maximized: false,
        restore_rect: None,
        snap_restore: None,
        color: app_color(package),
        texture: None,
        texture_size: (0, 0),
        requested_display_size: None,
    })
}

fn finish<'a>(
    mut apps: Vec<AppWindow<'a>>,
    _frames: Receiver<(usize, Frame)>,
    layout_path: Option<&std::path::Path>,
) -> Result<()> {
    if let Some(path) = layout_path {
        let saved = SavedLayout {
            windows: apps
                .iter()
                .map(|app| {
                    let rect = app.restore_rect.unwrap_or(app.rect);
                    layout::SavedWindow {
                        package: app.package.clone(),
                        x: rect.x(),
                        y: rect.y(),
                        width: rect.width(),
                        height: rect.height(),
                        minimized: app.minimized,
                        maximized: app.maximized,
                        z: app.z,
                    }
                })
                .collect(),
        };
        let _ = layout::save(path, &saved);
    }

    for app in &mut apps {
        app.shutdown();
    }
    Ok(())
}

fn apply_saved(apps: &mut [AppWindow<'_>], saved: &SavedLayout, width: u32, height: u32) {
    let work = work_area(width, height);

    for app in apps.iter_mut() {
        let Some(window) = saved
            .windows
            .iter()
            .find(|window| window.package == app.package)
        else {
            continue;
        };

        let max_width = work.width().max(1);
        let max_height = work.height().max(1);
        let min_width = MIN_WINDOW_WIDTH.min(max_width);
        let min_height = MIN_WINDOW_HEIGHT.min(max_height);
        let window_width = window.width.clamp(min_width, max_width);
        let window_height = window.height.clamp(min_height, max_height);
        let x = window.x.clamp(
            work.x(),
            work.right()
                .saturating_sub(window_width as i32)
                .max(work.x()),
        );
        let y = window.y.clamp(
            work.y(),
            work.bottom()
                .saturating_sub(window_height as i32)
                .max(work.y()),
        );

        let saved_rect = Rect::new(x, y, window_width, window_height);
        if window.maximized {
            app.rect = work;
            app.restore_rect = Some(saved_rect);
            app.maximized = true;
        } else {
            app.rect = saved_rect;
            app.restore_rect = None;
            app.maximized = false;
        }
        app.minimized = window.minimized;
        app.z = window.z;
    }
}

fn layout(apps: &mut [AppWindow<'_>], width: u32, height: u32) {
    let count = apps.len() as u32;
    if count == 0 {
        return;
    }

    let columns = if count == 1 { 1 } else { 2 };
    let rows = count.div_ceil(columns);
    let gap = 24u32;
    let work = work_area(width, height);
    let area_width = work.width();
    let area_height = work.height();
    let cell_width = area_width.saturating_sub(gap * (columns + 1)) / columns;
    let cell_height = area_height.saturating_sub(gap * (rows + 1)) / rows;

    for (index, app) in apps.iter_mut().enumerate() {
        let column = index as u32 % columns;
        let row = index as u32 / columns;
        let aspect = if app.display_height == 0 {
            1.6
        } else {
            app.display_width as f32 / app.display_height as f32
        };

        let max_content_width = cell_width.clamp(120, 900);
        let mut content_width = max_content_width;
        let mut content_height = (content_width as f32 / aspect) as u32;

        if content_height + TITLE_HEIGHT > cell_height {
            content_height = cell_height.saturating_sub(TITLE_HEIGHT).max(120);
            content_width = ((content_height as f32) * aspect) as u32;
        }

        let outer_height = content_height + TITLE_HEIGHT;
        let x = work.x()
            + gap as i32
            + (column * (cell_width + gap)) as i32
            + cell_width.saturating_sub(content_width) as i32 / 2;
        let y = work.y()
            + gap as i32
            + (row * (cell_height + gap)) as i32
            + cell_height.saturating_sub(outer_height) as i32 / 2;

        app.rect = Rect::new(x, y, content_width, outer_height);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_desktop<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    apps: &[AppWindow<'a>],
    focused: Option<usize>,
    width: u32,
    height: u32,
    last_mouse: (i32, i32),
    wallpaper: &Texture<'a>,
    snap: Option<SnapZone>,
    dock: &DockAnim,
    status: &StatusCache,
    icons: &IconStore<'a>,
    order: &mut Vec<usize>,
) -> Result<(), String> {
    canvas.copy(wallpaper, None, Some(Rect::new(0, 0, width, height)))?;

    order.clear();
    order.extend(0..apps.len());
    order.sort_unstable_by_key(|index| apps[*index].z);
    for &index in order.iter() {
        let app = &apps[index];
        if !app.minimized {
            draw_app(
                canvas,
                creator,
                text,
                shapes,
                app,
                focused == Some(app.id),
                last_mouse,
            )?;
        }
    }

    if let Some(zone) = snap {
        draw_snap_preview(canvas, creator, text, shapes, zone, width, height)?;
    }

    draw_status_bar(canvas, creator, text, shapes, status, width, height)?;
    draw_dock(
        canvas, creator, text, shapes, apps, icons, focused, width, height, last_mouse, dock,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_status_bar<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    status: &StatusCache,
    width: u32,
    _height: u32,
) -> Result<(), String> {
    let bar = Rect::new(0, 0, width, STATUS_HEIGHT);
    canvas.set_draw_color(Color::RGB(9, 14, 23));
    canvas.fill_rect(bar)?;
    canvas.set_draw_color(Color::RGBA(96, 165, 250, 36));
    canvas.fill_rect(Rect::new(0, 0, width, 1))?;
    canvas.set_draw_color(Color::RGBA(255, 255, 255, 7));
    canvas.fill_rect(Rect::new(0, 1, width, 10))?;
    canvas.set_draw_color(Color::RGBA(148, 163, 184, 55));
    canvas.fill_rect(Rect::new(0, STATUS_HEIGHT as i32 - 1, width, 1))?;

    let logo = Rect::new(14, 6, 18, 18);
    draw_badge(
        canvas,
        creator,
        text,
        shapes,
        logo,
        Color::RGB(59, 130, 246),
        "A",
        10.5,
    )?;
    let _ = text.draw(
        creator,
        canvas,
        "Android Desktop",
        12.5,
        40,
        6,
        Color::RGB(233, 239, 247),
    );

    if width > 760 {
        if status.focus_title.is_empty() {
            let label = "No app focused";
            let (label_width, _) = text.measure(label, 11.0);
            let _ = text.draw(
                creator,
                canvas,
                label,
                11.0,
                (width as i32 - label_width as i32) / 2,
                9,
                Color::RGB(100, 116, 139),
            );
        } else {
            let title = clipped(&status.focus_title, 32);
            let show_package = width > 980 && !status.focus_package.is_empty();
            let package = if show_package {
                clipped(&status.focus_package, 44)
            } else {
                Cow::Borrowed("")
            };
            let (title_width, _) = text.measure(&title, 12.0);
            let (package_width, _) = text.measure(&package, 10.5);
            let total = title_width as i32
                + if show_package {
                    package_width as i32 + 18
                } else {
                    0
                };
            let start = (width as i32 - total) / 2;
            let _ = text.draw(
                creator,
                canvas,
                &title,
                12.0,
                start,
                6,
                Color::RGB(233, 239, 247),
            );
            if show_package {
                shapes.fill_rounded(
                    canvas,
                    Rect::new(start + title_width as i32 + 9, 13, 4, 4),
                    2,
                    Color::RGB(96, 165, 250),
                )?;
                let _ = text.draw(
                    creator,
                    canvas,
                    &package,
                    10.5,
                    start + title_width as i32 + 18,
                    8,
                    Color::RGB(125, 141, 163),
                );
            }
        }
    }

    let right = width as i32 - 16;
    let uptime = &status.uptime_text;
    let (uptime_width, _) = text.measure(uptime, 10.5);
    let uptime_x = right - uptime_width as i32;
    let _ = text.draw(
        creator,
        canvas,
        uptime,
        10.5,
        uptime_x,
        9,
        Color::RGB(125, 141, 163),
    );
    shapes.fill_rounded(
        canvas,
        Rect::new(uptime_x - 11, 12, 6, 6),
        3,
        Color::RGB(74, 222, 128),
    )?;

    let count = &status.count_text;
    let (count_width, _) = text.measure(count, 10.5);
    let pill_width = count_width + 18;
    let pill_right = uptime_x - 24;
    let pill = Rect::new(pill_right - pill_width as i32, 6, pill_width, 18);
    shapes.panel(
        canvas,
        pill,
        9,
        Color::RGBA(30, 41, 59, 210),
        Color::RGBA(148, 163, 184, 60),
    )?;
    let _ = text.draw(
        creator,
        canvas,
        count,
        10.5,
        pill.x() + 9,
        9,
        Color::RGB(203, 213, 225),
    );

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_snap_preview<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    zone: SnapZone,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let work = work_area(width, height);
    let margin = 8u32;
    let half = work.width() / 2;
    let rect = match zone {
        SnapZone::LeftHalf => Rect::new(
            work.x() + margin as i32,
            work.y() + margin as i32,
            half.saturating_sub(margin * 2),
            work.height().saturating_sub(margin * 2),
        ),
        SnapZone::RightHalf => Rect::new(
            work.x() + half as i32 + margin as i32,
            work.y() + margin as i32,
            work.width().saturating_sub(half + margin * 2),
            work.height().saturating_sub(margin * 2),
        ),
        SnapZone::Maximize => inset_rect(work, margin as i32),
    };
    if rect.width() < 4 || rect.height() < 4 {
        return Ok(());
    }

    shapes.panel(
        canvas,
        rect,
        14,
        Color::RGBA(96, 165, 250, 38),
        Color::RGBA(147, 197, 253, 200),
    )?;
    shapes.panel(
        canvas,
        inset_rect(rect, 4),
        11,
        Color::RGBA(96, 165, 250, 12),
        Color::RGBA(255, 255, 255, 28),
    )?;

    let label = format!("{} · release to apply", zone.label());
    let (label_width, label_height) = text.measure(&label, 11.5);
    let pill = Rect::new(
        rect.x() + (rect.width() as i32 - label_width as i32 - 24) / 2,
        rect.y() + rect.height() as i32 / 2 - (label_height as i32 + 12) / 2,
        label_width + 24,
        label_height + 12,
    );
    shapes.panel(
        canvas,
        pill,
        10,
        Color::RGBA(15, 23, 37, 236),
        Color::RGBA(147, 197, 253, 180),
    )?;
    let _ = text.draw(
        creator,
        canvas,
        &label,
        11.5,
        pill.x() + 12,
        pill.y() + 5,
        Color::RGB(233, 239, 247),
    );
    Ok(())
}

fn make_wallpaper<'a>(
    creator: &'a TextureCreator<WindowContext>,
    width: u32,
    height: u32,
) -> Result<Texture<'a>, String> {
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    for y in 0..height {
        let fy = y as f32 / height as f32;
        for x in 0..width {
            let fx = x as f32 / width as f32;

            let base_r = 9.0 + 9.0 * (1.0 - fy);
            let base_g = 14.0 + 10.0 * (1.0 - fy);
            let base_b = 24.0 + 18.0 * (1.0 - fy);

            let d1 = ((fx - 0.18).powi(2) + (fy - 0.10).powi(2)).sqrt();
            let g1 = (1.0 - d1 / 0.72).max(0.0).powi(2);
            let d2 = ((fx - 0.88).powi(2) + (fy - 0.82).powi(2)).sqrt();
            let g2 = (1.0 - d2 / 0.66).max(0.0).powi(2);
            let vignette = 1.0 - 0.22 * ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt();

            let r = (base_r + 34.0 * g1 + 8.0 * g2) * vignette;
            let g = (base_g + 62.0 * g1 + 52.0 * g2) * vignette;
            let b = (base_b + 108.0 * g1 + 74.0 * g2) * vignette;

            let offset = ((y * width + x) * 4) as usize;
            rgba[offset] = r.clamp(0.0, 255.0) as u8;
            rgba[offset + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[offset + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[offset + 3] = 255;
        }
    }

    let mut texture = creator
        .create_texture_static(PixelFormatEnum::RGBA32, width, height)
        .map_err(|error| error.to_string())?;
    texture
        .update(None, &rgba, (width * 4) as usize)
        .map_err(|error| error.to_string())?;
    Ok(texture)
}

fn draw_app<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    app: &AppWindow<'a>,
    focused: bool,
    mouse: (i32, i32),
) -> Result<(), String> {
    let rect = app.rect;
    let radius = WINDOW_RADIUS;

    // Layered shadow: the focused window gets a deeper, softer drop shadow and
    // a faint accent glow so the active window reads instantly.
    if focused {
        shapes.fill_rounded(
            canvas,
            Rect::new(
                rect.x() - 10,
                rect.y() + 14,
                rect.width() + 20,
                rect.height() + 16,
            ),
            radius + 10,
            Color::RGBA(0, 0, 0, 42),
        )?;
        shapes.fill_rounded(
            canvas,
            Rect::new(
                rect.x() - 4,
                rect.y() + 7,
                rect.width() + 8,
                rect.height() + 9,
            ),
            radius + 4,
            Color::RGBA(0, 0, 0, 86),
        )?;
        for (pad, alpha) in [(6u32, 22u8), (3, 34)] {
            shapes.fill_rounded(
                canvas,
                Rect::new(
                    rect.x() - pad as i32,
                    rect.y() - pad as i32,
                    rect.width() + pad * 2,
                    rect.height() + pad * 2,
                ),
                radius + pad,
                Color::RGBA(96, 165, 250, alpha),
            )?;
        }
    } else {
        shapes.fill_rounded(
            canvas,
            Rect::new(rect.x() + 3, rect.y() + 8, rect.width(), rect.height()),
            radius,
            Color::RGBA(0, 0, 0, 72),
        )?;
    }

    let border = if focused {
        Color::RGB(96, 165, 250)
    } else {
        Color::RGB(47, 60, 80)
    };
    shapes.panel(canvas, rect, radius, Color::RGB(15, 22, 36), border)?;

    // Title bar: rounded top, squared bottom, with a hairline highlight.
    let title_color = if focused {
        Color::RGB(32, 43, 62)
    } else {
        Color::RGB(22, 30, 44)
    };
    shapes.fill_rounded(
        canvas,
        Rect::new(rect.x() + 1, rect.y() + 1, rect.width() - 2, TITLE_HEIGHT),
        radius - 1,
        title_color,
    )?;
    canvas.set_draw_color(title_color);
    canvas.fill_rect(Rect::new(
        rect.x() + 1,
        rect.y() + TITLE_HEIGHT as i32 / 2,
        rect.width() - 2,
        TITLE_HEIGHT / 2,
    ))?;
    canvas.set_draw_color(Color::RGBA(255, 255, 255, if focused { 18 } else { 9 }));
    canvas.fill_rect(Rect::new(
        rect.x() + radius as i32,
        rect.y() + 2,
        rect.width().saturating_sub(radius * 2),
        1,
    ))?;
    canvas.set_draw_color(Color::RGBA(148, 163, 184, 30));
    canvas.fill_rect(Rect::new(
        rect.x() + 1,
        rect.y() + TITLE_HEIGHT as i32 - 1,
        rect.width().saturating_sub(2),
        1,
    ))?;
    if focused {
        canvas.set_draw_color(Color::RGBA(96, 165, 250, 70));
        canvas.fill_rect(Rect::new(
            rect.x() + 14,
            rect.y() + TITLE_HEIGHT as i32 - 2,
            rect.width().saturating_sub(28),
            2,
        ))?;
    }

    let icon = Rect::new(rect.x() + 12, rect.y() + 10, 20, 20);
    draw_badge(
        canvas,
        creator,
        text,
        shapes,
        icon,
        app.color,
        &app.initial,
        12.0,
    )?;

    let max_title = ((rect.width() as i32 - 150) / 7).clamp(8, 40) as usize;
    let title = clipped(&app.title, max_title);
    let _ = text.draw(
        creator,
        canvas,
        &title,
        13.5,
        rect.x() + 40,
        rect.y() + 4,
        if focused {
            Color::RGB(233, 239, 247)
        } else {
            Color::RGB(183, 194, 210)
        },
    );
    let max_package = ((rect.width() as i32 - 150) / 4).clamp(8, 64) as usize;
    let package = clipped(&app.package, max_package);
    let _ = text.draw(
        creator,
        canvas,
        &package,
        8.5,
        rect.x() + 40,
        rect.y() + 23,
        if focused {
            Color::RGB(125, 141, 163)
        } else {
            Color::RGB(91, 105, 126)
        },
    );

    for (button, color, glyph) in [
        (app.close_rect(), Color::RGB(239, 68, 68), "×"),
        (app.minimize_rect(), Color::RGB(245, 158, 11), "−"),
        (app.maximize_rect(), Color::RGB(34, 197, 94), "+"),
    ] {
        let hovered = button.contains_point(mouse);
        let base = if focused {
            color
        } else {
            desaturate(color, 0.45)
        };
        if hovered {
            shapes.fill_rounded(
                canvas,
                Rect::new(button.x() + 1, button.y() + 1, 18, 18),
                9,
                Color::RGBA(255, 255, 255, 32),
            )?;
        }
        let dot = if hovered { lighten(base, 0.12) } else { base };
        shapes.fill_rounded(
            canvas,
            Rect::new(button.x() + 4, button.y() + 4, 12, 12),
            6,
            dot,
        )?;
        if hovered {
            let (width, height) = text.measure(glyph, 9.0);
            let _ = text.draw(
                creator,
                canvas,
                glyph,
                9.0,
                button.x() + 10 - width as i32 / 2,
                button.y() + 10 - height as i32 / 2,
                Color::RGBA(35, 25, 30, 230),
            );
        }
    }

    let content = app.content_rect();
    let well = Rect::new(
        content.x() + 2,
        content.y(),
        content.width().saturating_sub(4),
        content.height().saturating_sub(2),
    );
    shapes.panel(
        canvas,
        well,
        11,
        Color::RGB(6, 9, 14),
        Color::RGBA(255, 255, 255, 14),
    )?;

    let session_ended = app
        .thread
        .as_ref()
        .is_some_and(|thread| thread.is_finished());
    if let Some(texture) = &app.texture {
        let destination = app.video_rect();
        canvas.copy(texture, None, Some(destination))?;
        if session_ended {
            shapes.panel(
                canvas,
                destination,
                0,
                Color::RGBA(6, 10, 18, 185),
                Color::RGBA(0, 0, 0, 0),
            )?;
            let title = "Session ended";
            let hint = "Open the app from the dock or launcher to reconnect";
            let (title_w, _) = text.measure(title, 15.0);
            let (hint_w, _) = text.measure(hint, 11.0);
            let cx = destination.x() + (destination.width() as i32 - title_w as i32) / 2;
            let cy = destination.y() + destination.height() as i32 / 2;
            let _ = text.draw(
                creator,
                canvas,
                title,
                15.0,
                cx,
                cy - 12,
                Color::RGB(232, 238, 249),
            );
            let _ = text.draw(
                creator,
                canvas,
                hint,
                11.0,
                destination.x() + (destination.width() as i32 - hint_w as i32) / 2,
                cy + 12,
                Color::RGB(148, 163, 184),
            );
        }
    } else {
        let message = format!("Connecting to {}…", app.title);
        let (message_width, _) = text.measure(&message, 13.0);
        let _ = text.draw(
            creator,
            canvas,
            &message,
            13.0,
            content.x() + (content.width() as i32 - message_width as i32) / 2,
            content.y() + content.height() as i32 / 2 - 8,
            Color::RGB(100, 116, 139),
        );
    }

    // Subtle resize grip (the actual 8-direction hit zone is larger).
    canvas.set_draw_color(Color::RGBA(148, 163, 184, 80));
    for offset in [0, 4, 8] {
        canvas.fill_rect(Rect::new(
            rect.right() - 8 - offset,
            rect.bottom() - 5,
            3,
            1,
        ))?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_badge<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    rect: Rect,
    color: Color,
    initial: &str,
    size: f32,
) -> Result<(), String> {
    let radius = (rect.height() / 2).clamp(4, 8);
    shapes.fill_rounded(canvas, rect, radius, shade(color, 0.55))?;
    if rect.width() > 2 && rect.height() > 2 {
        shapes.fill_rounded(
            canvas,
            Rect::new(
                rect.x() + 1,
                rect.y() + 1,
                rect.width() - 2,
                rect.height() - 2,
            ),
            radius.saturating_sub(1),
            color,
        )?;
    }
    let gloss_height = (rect.height() as f32 * 0.42).max(2.0) as u32;
    if rect.width() > 6 && rect.height() > 6 {
        shapes.fill_rounded(
            canvas,
            Rect::new(rect.x() + 2, rect.y() + 2, rect.width() - 4, gloss_height),
            radius.saturating_sub(2).max(1),
            lighten(color, 0.18),
        )?;
    }
    let (width, height) = text.measure(initial, size);
    let x = rect.x() + (rect.width() as i32 - width as i32) / 2;
    let y = rect.y() + (rect.height() as i32 - height as i32) / 2;
    let _ = text.draw(
        creator,
        canvas,
        initial,
        size,
        x + 1,
        y + 1,
        Color::RGBA(0, 0, 0, 80),
    );
    let _ = text.draw(creator, canvas, initial, size, x, y, Color::WHITE);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_dock<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    apps: &[AppWindow<'a>],
    icons: &IconStore<'a>,
    focused: Option<usize>,
    width: u32,
    height: u32,
    last_mouse: (i32, i32),
    dock: &DockAnim,
) -> Result<(), String> {
    let slots = apps.len() + 1;
    let panel = dock_panel(slots, width, height);

    shapes.fill_rounded(
        canvas,
        Rect::new(panel.x() + 4, panel.y() + 8, panel.width(), panel.height()),
        22,
        Color::RGBA(0, 0, 0, 110),
    )?;
    shapes.panel(
        canvas,
        panel,
        22,
        Color::RGBA(16, 22, 34, 242),
        Color::RGBA(148, 163, 184, 80),
    )?;
    canvas.set_draw_color(Color::RGBA(255, 255, 255, 18));
    canvas.fill_rect(Rect::new(
        panel.x() + 22,
        panel.y() + 1,
        panel.width().saturating_sub(44),
        1,
    ))?;

    // Separator between the app icons and the app-library button.
    let plus_base = dock_plus_rect(apps.len(), width, height);
    let gap = dock_gap(slots, width);
    let separator_x = plus_base.x() - gap as i32 / 2 - 1;
    if separator_x > panel.x() + 12 {
        canvas.set_draw_color(Color::RGBA(148, 163, 184, 50));
        canvas.fill_rect(Rect::new(
            separator_x,
            panel.y() + 16,
            1,
            panel.height().saturating_sub(32),
        ))?;
    }

    for (index, app) in apps.iter().enumerate() {
        let base = dock_icon_rect(index, slots, width, height);
        let scale = dock.scale_for(app.id);
        let icon = dock_icon_visual(base, scale);
        let radius = (icon.height() / 2).clamp(8, 14);
        let hover = dock.label_for(app.id);

        if hover > 0.02 {
            let pad = 6 + ((scale - 1.0) * 20.0) as i32;
            shapes.fill_rounded(
                canvas,
                Rect::new(
                    icon.x() - pad,
                    icon.y() - pad,
                    icon.width() + (pad * 2) as u32,
                    icon.height() + (pad * 2) as u32,
                ),
                radius + 4,
                Color::RGBA(255, 255, 255, (hover.clamp(0.0, 1.0) * 22.0) as u8),
            )?;
        }

        shapes.fill_rounded(
            canvas,
            Rect::new(icon.x() + 3, icon.y() + 6, icon.width(), icon.height()),
            radius,
            Color::RGBA(0, 0, 0, 80),
        )?;

        let active = focused == Some(app.id);
        if active {
            shapes.fill_rounded(
                canvas,
                Rect::new(
                    icon.x() - 2,
                    icon.y() - 2,
                    icon.width() + 4,
                    icon.height() + 4,
                ),
                radius + 2,
                Color::RGBA(147, 197, 253, 170),
            )?;
        }

        if let Some(texture) = icons.get(&app.package) {
            // Subtle rounded tile behind the icon (transparent icon corners).
            shapes.panel(
                canvas,
                icon,
                radius,
                Color::RGBA(255, 255, 255, 14),
                Color::RGBA(255, 255, 255, 26),
            )?;
            let inner = Rect::new(
                icon.x() + 1,
                icon.y() + 1,
                icon.width() - 2,
                icon.height() - 2,
            );
            canvas.copy(texture, None, Some(inner))?;
            if app.minimized {
                shapes.fill_rounded(canvas, icon, radius, Color::RGBA(8, 12, 20, 120))?;
            }
        } else {
            let color = if app.minimized {
                desaturate(app.color, 0.62)
            } else {
                app.color
            };
            let badge = if active {
                Rect::new(
                    icon.x() + 1,
                    icon.y() + 1,
                    icon.width().saturating_sub(2),
                    icon.height().saturating_sub(2),
                )
            } else {
                icon
            };
            draw_badge(
                canvas,
                creator,
                text,
                shapes,
                badge,
                color,
                &app.initial,
                18.0,
            )?;
        }

        // Running indicator: bright when visible, dim when minimized.
        let (indicator_width, indicator_color) = if active {
            (9u32, Color::RGBA(147, 197, 253, 255))
        } else if app.minimized {
            (4, Color::RGBA(148, 163, 184, 120))
        } else {
            (4, Color::RGBA(148, 163, 184, 200))
        };
        shapes.fill_rounded(
            canvas,
            Rect::new(
                base.x() + base.width() as i32 / 2 - indicator_width as i32 / 2,
                panel.bottom() - 8,
                indicator_width,
                3,
            ),
            2,
            indicator_color,
        )?;
    }

    // Labels are a second pass so they are never covered by a neighbouring
    // magnified icon.
    for (index, app) in apps.iter().enumerate() {
        let alpha = dock.label_for(app.id);
        if alpha <= 0.02 {
            continue;
        }
        let base = dock_icon_rect(index, slots, width, height);
        let icon = dock_icon_visual(base, dock.scale_for(app.id));
        draw_dock_label(
            canvas,
            creator,
            text,
            shapes,
            &app.title,
            icon.x() + icon.width() as i32 / 2,
            icon.y() - 9,
            alpha,
        )?;
    }

    let plus = dock_icon_visual(plus_base, dock.plus_scale);
    shapes.fill_rounded(
        canvas,
        Rect::new(plus.x() + 3, plus.y() + 6, plus.width(), plus.height()),
        12,
        Color::RGBA(0, 0, 0, 80),
    )?;
    shapes.panel(
        canvas,
        plus,
        12,
        if dock.plus_label > 0.02 {
            Color::RGB(34, 48, 72)
        } else {
            Color::RGB(26, 36, 54)
        },
        Color::RGB(96, 165, 250),
    )?;
    // 2x2 app-grid glyph, matching the catalog icon in the control panel.
    let cell = (plus.width() / 6).clamp(5, 8);
    let cell_gap = (cell / 2).max(3);
    let total = cell * 2 + cell_gap;
    let gx = plus.x() + (plus.width() as i32 - total as i32) / 2;
    let gy = plus.y() + (plus.height() as i32 - total as i32) / 2;
    for (dx, dy) in [(0i32, 0i32), (1, 0), (0, 1), (1, 1)] {
        shapes.fill_rounded(
            canvas,
            Rect::new(
                gx + dx * (cell + cell_gap) as i32,
                gy + dy * (cell + cell_gap) as i32,
                cell,
                cell,
            ),
            2,
            Color::RGB(147, 197, 253),
        )?;
    }
    if dock.plus_label > 0.02 {
        draw_dock_label(
            canvas,
            creator,
            text,
            shapes,
            "App Library",
            plus.x() + plus.width() as i32 / 2,
            plus.y() - 9,
            dock.plus_label,
        )?;
    }

    let _ = last_mouse;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_dock_label<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    label: &str,
    center_x: i32,
    bottom_y: i32,
    alpha: f32,
) -> Result<(), String> {
    let alpha = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
    let label = clipped(label, 22);
    let (text_width, text_height) = text.measure(&label, 10.5);
    let width = text_width + 16;
    let height = text_height + 8;
    let rect = Rect::new(
        center_x - width as i32 / 2,
        bottom_y - height as i32,
        width,
        height,
    );
    shapes.panel(
        canvas,
        rect,
        8,
        Color::RGBA(17, 24, 39, alpha.saturating_sub(12)),
        Color::RGBA(148, 163, 184, alpha / 3),
    )?;
    let _ = text.draw(
        creator,
        canvas,
        &label,
        10.5,
        rect.x() + 8,
        rect.y() + 4,
        Color::RGBA(233, 239, 247, alpha),
    );
    Ok(())
}

#[derive(Clone, Copy)]
struct LauncherGrid {
    columns: usize,
    rows: usize,
    page_size: usize,
    cell_width: u32,
    cell_height: u32,
    icon_size: u32,
    origin_x: i32,
    origin_y: i32,
}

fn launcher_grid(width: u32, height: u32) -> LauncherGrid {
    let columns = ((width.saturating_sub(80)) / 170).clamp(4, 7) as usize;
    let rows = ((height.saturating_sub(LAUNCHER_GRID_TOP + LAUNCHER_GRID_BOTTOM)) / 132).clamp(2, 5)
        as usize;
    let columns_u = columns as u32;
    let rows_u = rows as u32;
    let cell_width = ((width.saturating_sub(120)) / columns_u).clamp(112, 176);
    let cell_height = ((height.saturating_sub(LAUNCHER_GRID_TOP + LAUNCHER_GRID_BOTTOM)) / rows_u)
        .clamp(112, 150);
    let icon_size = cell_width
        .saturating_sub(36)
        .min(cell_height.saturating_sub(56))
        .clamp(56, 84);
    let total_width = columns_u * cell_width;
    LauncherGrid {
        columns,
        rows,
        page_size: columns * rows,
        cell_width,
        cell_height,
        icon_size,
        origin_x: (width as i32 - total_width as i32) / 2,
        origin_y: LAUNCHER_GRID_TOP as i32,
    }
}

fn launcher_cell_rect(grid: &LauncherGrid, index_in_page: usize) -> Rect {
    let column = index_in_page % grid.columns;
    let row = index_in_page / grid.columns;
    Rect::new(
        grid.origin_x + (column as u32 * grid.cell_width) as i32,
        grid.origin_y + (row as u32 * grid.cell_height) as i32,
        grid.cell_width,
        grid.cell_height,
    )
}

fn launcher_icon_rect(grid: &LauncherGrid, cell: Rect) -> Rect {
    let size = grid.icon_size;
    let extra = cell.height().saturating_sub(size + 58);
    let x = cell.x() + (cell.width() as i32 - size as i32) / 2;
    let y = cell.y() + 8 + (extra / 2) as i32;
    Rect::new(x, y, size, size)
}

fn launcher_search_rect(width: u32, height: u32) -> Rect {
    let _ = height;
    let search_width = 440u32.min(width.saturating_sub(40));
    Rect::new(((width - search_width) / 2) as i32, 34, search_width, 42)
}

fn launcher_clear_rect(width: u32, height: u32) -> Rect {
    let search = launcher_search_rect(width, height);
    Rect::new(search.right() - 34, search.y() + 8, 26, 26)
}

fn launcher_close_rect(width: u32, height: u32) -> Rect {
    let _ = height;
    Rect::new(width as i32 - 60, 28, 30, 30)
}

fn launcher_chip_rects(
    text: &TextRenderer,
    launcher: &Launcher,
    width: u32,
    height: u32,
) -> Vec<(LauncherFilter, Rect)> {
    let items: Vec<(LauncherFilter, String)> = [
        LauncherFilter::All,
        LauncherFilter::User,
        LauncherFilter::System,
    ]
    .into_iter()
    .map(|filter| {
        (
            filter,
            format!("{} {}", filter.label(), launcher.count(filter)),
        )
    })
    .collect();
    let widths: Vec<u32> = items
        .iter()
        .map(|(_, label)| text.measure(label, 10.5).0 + 22)
        .collect();
    let gap = 8u32;
    let total = widths.iter().sum::<u32>() + gap * (items.len().saturating_sub(1) as u32);
    let mut x = ((width.saturating_sub(total)) / 2) as i32;
    let y = 90;
    let _ = height;
    let mut rects = Vec::with_capacity(items.len());
    for ((filter, _), width) in items.into_iter().zip(widths) {
        let rect = Rect::new(x, y, width, 26);
        rects.push((filter, rect));
        x = rect.right() + gap as i32;
    }
    rects
}

fn launcher_page_count(filtered_len: usize, page_size: usize) -> usize {
    if filtered_len == 0 {
        1
    } else {
        filtered_len.div_ceil(page_size.max(1))
    }
}

fn launcher_current_page(launcher: &Launcher, page_size: usize) -> usize {
    if launcher.filtered.is_empty() {
        0
    } else {
        launcher.selected / page_size.max(1)
    }
}

fn launcher_page_dot_rects(pages: usize, width: u32, height: u32) -> Vec<Rect> {
    let slot = 18u32;
    let total = pages as u32 * slot;
    let start_x = ((width.saturating_sub(total)) / 2) as i32;
    let y = height.saturating_sub(44) as i32;
    (0..pages)
        .map(|index| Rect::new(start_x + (index as u32 * slot) as i32, y, slot, slot))
        .collect()
}

fn launcher_page_dot_at(
    launcher: &Launcher,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Option<usize> {
    let grid = launcher_grid(width, height);
    let pages = launcher_page_count(launcher.filtered.len(), grid.page_size);
    if pages <= 1 {
        return None;
    }
    launcher_page_dot_rects(pages, width, height)
        .into_iter()
        .position(|rect| rect.contains_point((x, y)))
}

fn launcher_cell_at(launcher: &Launcher, x: i32, y: i32, width: u32, height: u32) -> Option<usize> {
    let grid = launcher_grid(width, height);
    let page = launcher_current_page(launcher, grid.page_size);
    let page_start = page * grid.page_size;
    let page_len = launcher
        .filtered
        .len()
        .saturating_sub(page_start)
        .min(grid.page_size);
    for index in 0..page_len {
        let cell = launcher_cell_rect(&grid, index);
        if cell.contains_point((x, y)) {
            return Some(page_start + index);
        }
    }
    None
}

fn wrap_label(label: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(4);
    let chars: Vec<char> = label.chars().collect();
    if chars.len() <= max_chars {
        return vec![label.to_string()];
    }
    let mut cut = max_chars;
    if let Some(space) = chars[..max_chars].iter().rposition(|ch| *ch == ' ') {
        if space >= max_chars / 2 {
            cut = space;
        }
    }
    let first: String = chars[..cut].iter().collect();
    let rest: Vec<char> = chars[cut..]
        .iter()
        .copied()
        .skip_while(|ch| *ch == ' ')
        .collect();
    let mut second: String = rest.iter().take(max_chars).collect();
    if rest.len() > max_chars {
        second = rest.iter().take(max_chars.saturating_sub(1)).collect();
        second.push('…');
    }
    let mut lines = vec![first];
    if !second.is_empty() {
        lines.push(second);
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn open_package<'a>(
    options: &DesktopOptions,
    view_width: u32,
    view_height: u32,
    apps: &mut Vec<AppWindow<'a>>,
    launcher: &mut Launcher,
    package: &str,
    frame_tx: &Sender<(usize, Frame)>,
    next_z: &mut u32,
    focused: &mut Option<usize>,
    audio_owner: &mut Option<usize>,
    audio_available: &mut bool,
    audio_subsystem: Option<&AudioSubsystem>,
) -> Result<(), String> {
    if let Some(index) = apps.iter().position(|app| app.package == package) {
        let finished = apps[index]
            .thread
            .as_ref()
            .is_some_and(|thread| thread.is_finished());
        if !finished {
            let app = &mut apps[index];
            *next_z += 1;
            app.z = *next_z;
            app.minimized = false;
            *focused = Some(app.id);
            launcher.open = false;
            return Ok(());
        }
        // The previous session ended (device unplugged, server crash): drop it
        // and fall through to start a fresh session for the same package.
        let mut removed = apps.remove(index);
        if *focused == Some(removed.id) {
            *focused = topmost_visible(apps);
        }
        if *audio_owner == Some(removed.id) {
            *audio_owner = None;
        }
        removed.shutdown();
    }

    let id = apps.iter().map(|app| app.id).max().unwrap_or(0) + 1;
    let mut app = start_app(
        options,
        package,
        id,
        frame_tx.clone(),
        audio_owner,
        audio_available,
        audio_subsystem,
    )
    .map_err(|error| error.to_string())?;
    if let Some(label) = launcher.label_for(package) {
        app.title = label;
    }

    let work = work_area(view_width, view_height);
    let offset = 40 * (apps.len() as i32 % 8);
    let aspect = if app.display_height == 0 {
        1.6
    } else {
        app.display_width as f32 / app.display_height as f32
    };
    let width = 680u32
        .min(work.width().saturating_sub(80))
        .max(MIN_WINDOW_WIDTH.min(work.width()))
        .min(work.width());
    let height = ((width as f32 / aspect) as u32 + TITLE_HEIGHT)
        .min(work.height().saturating_sub(40))
        .max(MIN_WINDOW_HEIGHT.min(work.height()))
        .min(work.height());
    let max_x = work.right().saturating_sub(width as i32).max(work.x());
    let max_y = work.bottom().saturating_sub(height as i32).max(work.y());
    let x = (work.x() + 70 + offset).clamp(work.x(), max_x);
    let y = (work.y() + 50 + offset).clamp(work.y(), max_y);
    app.rect = Rect::new(x, y, width, height);

    *next_z += 1;
    app.z = *next_z;
    app.minimized = false;
    app.maximized = false;
    request_display_resize(&mut app);
    apps.push(app);
    *focused = Some(id);
    launcher.open = false;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_launcher<'a>(
    canvas: &mut Canvas<Window>,
    creator: &'a TextureCreator<WindowContext>,
    text: &mut TextRenderer<'a>,
    shapes: &mut Shapes<'a>,
    launcher: &Launcher,
    apps: &[AppWindow<'a>],
    width: u32,
    height: u32,
    mouse: (i32, i32),
    caret_on: bool,
    icons: &IconStore<'a>,
    wallpaper: &Texture<'a>,
) -> Result<(), String> {
    // Launchpad-style frosted backdrop: wallpaper dimmed rather than hidden.
    canvas.copy(wallpaper, None, Some(Rect::new(0, 0, width, height)))?;
    canvas.set_draw_color(Color::RGBA(6, 10, 18, 168));
    canvas.fill_rect(Rect::new(0, 0, width, height))?;

    // Top-left app count.
    let count_label = format!(
        "{} apps · {} shown",
        launcher.entries.len(),
        launcher.filtered.len()
    );
    let _ = text.draw(
        creator,
        canvas,
        &count_label,
        10.5,
        24,
        44,
        Color::RGBA(203, 213, 225, 170),
    );

    // Close button (top-right).
    let close = launcher_close_rect(width, height);
    let close_hovered = close.contains_point(mouse);
    shapes.fill_rounded(
        canvas,
        close,
        15,
        if close_hovered {
            Color::RGBA(255, 255, 255, 46)
        } else {
            Color::RGBA(255, 255, 255, 20)
        },
    )?;
    let (x_width, x_height) = text.measure("×", 17.0);
    let _ = text.draw(
        creator,
        canvas,
        "×",
        17.0,
        close.x() + (close.width() as i32 - x_width as i32) / 2,
        close.y() + (close.height() as i32 - x_height as i32) / 2,
        Color::RGBA(233, 239, 247, 220),
    );

    // Search field (centered, pill-shaped).
    let search = launcher_search_rect(width, height);
    shapes.panel(
        canvas,
        search,
        21,
        Color::RGBA(12, 18, 31, 226),
        if caret_on {
            Color::RGB(96, 165, 250)
        } else {
            Color::RGBA(148, 163, 184, 90)
        },
    )?;
    let placeholder = launcher.query.is_empty();
    let display = if placeholder {
        Cow::Borrowed("Search apps")
    } else {
        clipped(&launcher.query, 48)
    };
    let text_color = if placeholder {
        Color::RGBA(148, 163, 184, 190)
    } else {
        Color::RGB(240, 246, 255)
    };
    let _ = text.draw(
        creator,
        canvas,
        &display,
        14.0,
        search.x() + 20,
        search.y() + 10,
        text_color,
    );
    if caret_on {
        let caret_text: &str = if placeholder { "" } else { &display };
        let (caret_width, _) = text.measure(caret_text, 14.0);
        let caret_x = (search.x() + 21 + caret_width as i32).min(search.right() - 46);
        canvas.set_draw_color(Color::RGB(147, 197, 253));
        canvas.fill_rect(Rect::new(caret_x, search.y() + 10, 1, 21))?;
    }
    if !placeholder {
        let clear = launcher_clear_rect(width, height);
        let clear_hover = clear.contains_point(mouse);
        shapes.fill_rounded(
            canvas,
            clear,
            13,
            if clear_hover {
                Color::RGB(51, 65, 85)
            } else {
                Color::RGB(30, 41, 59)
            },
        )?;
        let (cw, ch) = text.measure("×", 14.0);
        let _ = text.draw(
            creator,
            canvas,
            "×",
            14.0,
            clear.x() + (clear.width() as i32 - cw as i32) / 2,
            clear.y() + (clear.height() as i32 - ch as i32) / 2,
            Color::RGB(203, 213, 225),
        );
    }

    // Filter pills under the search field.
    for (filter, rect) in launcher_chip_rects(text, launcher, width, height) {
        let active = launcher.filter == filter;
        let hovered = rect.contains_point(mouse);
        let fill = if active {
            Color::RGBA(59, 130, 246, 230)
        } else if hovered {
            Color::RGBA(51, 65, 85, 210)
        } else {
            Color::RGBA(17, 25, 40, 200)
        };
        let border = if active {
            Color::RGBA(147, 197, 253, 220)
        } else {
            Color::RGBA(148, 163, 184, 70)
        };
        shapes.panel(canvas, rect, 13, fill, border)?;
        let label = format!("{} {}", filter.label(), launcher.count(filter));
        let (label_width, label_height) = text.measure(&label, 10.5);
        let _ = text.draw(
            creator,
            canvas,
            &label,
            10.5,
            rect.x() + (rect.width() as i32 - label_width as i32) / 2,
            rect.y() + (rect.height() as i32 - label_height as i32) / 2,
            if active {
                Color::RGB(255, 255, 255)
            } else {
                Color::RGB(190, 203, 222)
            },
        );
    }

    let grid = launcher_grid(width, height);
    let page = launcher_current_page(launcher, grid.page_size);
    let page_start = page * grid.page_size;
    let page_len = launcher
        .filtered
        .len()
        .saturating_sub(page_start)
        .min(grid.page_size);
    let label_chars = ((grid.cell_width.saturating_sub(4)) / 7).max(6) as usize;

    for index_in_page in 0..page_len {
        let global_index = page_start + index_in_page;
        let selected = launcher.selected == global_index;
        let entry = &launcher.entries[launcher.filtered[global_index]];
        let cell = launcher_cell_rect(&grid, index_in_page);
        let hovered = cell.contains_point(mouse);
        if selected || hovered {
            shapes.panel(
                canvas,
                cell,
                20,
                Color::RGBA(255, 255, 255, if selected { 26 } else { 14 }),
                Color::RGBA(255, 255, 255, if selected { 52 } else { 24 }),
            )?;
        }

        let base_icon = launcher_icon_rect(&grid, cell);
        let icon_rect = if selected {
            Rect::new(
                base_icon.x() - 2,
                base_icon.y() - 2,
                base_icon.width() + 4,
                base_icon.height() + 4,
            )
        } else {
            base_icon
        };
        if let Some(texture) = icons.get(&entry.package) {
            let radius = (icon_rect.height() / 5).clamp(12, 18);
            shapes.panel(
                canvas,
                icon_rect,
                radius,
                Color::RGBA(255, 255, 255, 16),
                Color::RGBA(255, 255, 255, 30),
            )?;
            canvas.copy(
                texture,
                None,
                Some(Rect::new(
                    icon_rect.x() + 2,
                    icon_rect.y() + 2,
                    icon_rect.width() - 4,
                    icon_rect.height() - 4,
                )),
            )?;
        } else {
            let first = entry.label.chars().next().unwrap_or('?');
            let mut initial_buf = [0u8; 4];
            let initial = first.encode_utf8(&mut initial_buf);
            draw_badge(
                canvas,
                creator,
                text,
                shapes,
                icon_rect,
                app_color(&entry.package),
                initial,
                (grid.icon_size as f32 * 0.34).max(18.0),
            )?;
        }

        let running = apps.iter().any(|app| app.package == entry.package);
        if running {
            shapes.fill_rounded(
                canvas,
                Rect::new(
                    base_icon.x() + base_icon.width() as i32 / 2 - 3,
                    base_icon.bottom() + 3,
                    6,
                    6,
                ),
                3,
                Color::RGB(125, 211, 252),
            )?;
        }

        let lines = wrap_label(&entry.label, label_chars);
        let label_y = base_icon.bottom() + 12;
        for (line_index, line) in lines.iter().take(2).enumerate() {
            let (line_width, _) = text.measure(line, 11.5);
            let _ = text.draw(
                creator,
                canvas,
                line,
                11.5,
                cell.x() + (cell.width() as i32 - line_width as i32) / 2,
                label_y + (line_index as i32) * 15,
                if selected {
                    Color::RGB(255, 255, 255)
                } else {
                    Color::RGB(226, 232, 240)
                },
            );
        }
    }

    if launcher.filtered.is_empty() {
        let center_x = width as i32 / 2;
        let center_y = grid.origin_y + ((grid.rows as u32 * grid.cell_height) / 2) as i32 - 40;
        let icon = Rect::new(center_x - 28, center_y - 64, 56, 56);
        shapes.fill_rounded(canvas, icon, 16, Color::RGBA(255, 255, 255, 22))?;
        let (mark_width, mark_height) = text.measure("?", 26.0);
        let _ = text.draw(
            creator,
            canvas,
            "?",
            26.0,
            icon.x() + (icon.width() as i32 - mark_width as i32) / 2,
            icon.y() + (icon.height() as i32 - mark_height as i32) / 2,
            Color::RGB(190, 203, 222),
        );
        let (title, subtitle) = if launcher.entries.is_empty() {
            (
                "No Android apps found",
                "Check the ADB connection and try again.".to_string(),
            )
        } else if !launcher.query.is_empty() {
            (
                "No matching apps",
                format!("Nothing matches “{}”. Try another name.", launcher.query),
            )
        } else {
            (
                "Nothing in this category",
                "Switch the filter above to see other apps.".to_string(),
            )
        };
        let (title_width, title_height) = text.measure(title, 16.0);
        let _ = text.draw(
            creator,
            canvas,
            title,
            16.0,
            center_x - title_width as i32 / 2,
            icon.bottom() + 16,
            Color::RGB(233, 239, 247),
        );
        let (subtitle_width, _) = text.measure(&subtitle, 11.5);
        let _ = text.draw(
            creator,
            canvas,
            &subtitle,
            11.5,
            center_x - subtitle_width as i32 / 2,
            icon.bottom() + 16 + title_height as i32 + 10,
            Color::RGBA(148, 163, 184, 210),
        );
    }

    // Page dots.
    let pages = launcher_page_count(launcher.filtered.len(), grid.page_size);
    if pages > 1 {
        for (index, slot) in launcher_page_dot_rects(pages, width, height)
            .into_iter()
            .enumerate()
        {
            let active = index == page;
            let size = if active { 10 } else { 8 };
            shapes.fill_rounded(
                canvas,
                Rect::new(
                    slot.x() + (slot.width() as i32 - size as i32) / 2,
                    slot.y() + (slot.height() as i32 - size as i32) / 2,
                    size,
                    size,
                ),
                size / 2,
                if active {
                    Color::RGB(147, 197, 253)
                } else {
                    Color::RGBA(226, 232, 240, 90)
                },
            )?;
        }
    }

    let hint = "↑↓←→ select · Enter open · Tab filter · Esc close";
    let (hint_width, _) = text.measure(hint, 10.0);
    let _ = text.draw(
        creator,
        canvas,
        hint,
        10.0,
        width as i32 - 24 - hint_width as i32,
        height as i32 - 34,
        Color::RGBA(148, 163, 184, 170),
    );

    if let Some(error) = &launcher.error {
        let message = clipped(error, 84);
        let (message_width, _) = text.measure(&message, 11.0);
        let _ = text.draw(
            creator,
            canvas,
            &message,
            11.0,
            (width as i32 - message_width as i32) / 2,
            height as i32 - 66,
            Color::RGB(248, 113, 113),
        );
    }

    Ok(())
}

fn dock_panel(count: usize, width: u32, height: u32) -> Rect {
    let slots = count.max(1) as u32;
    let ideal = slots * ICON_SIZE + slots.saturating_sub(1) * ICON_GAP + 24;
    let panel_width = ideal
        .min(width.saturating_sub(40).max(ICON_SIZE + 24))
        .min(width);
    let panel_height = DOCK_PANEL_HEIGHT;
    let x = ((width.saturating_sub(panel_width)) / 2) as i32;
    let y = height.saturating_sub(DOCK_HEIGHT) as i32 + ((DOCK_HEIGHT - panel_height) / 2) as i32;
    Rect::new(x, y, panel_width, panel_height)
}

fn dock_gap(slots: usize, width: u32) -> u32 {
    let slots = slots.max(1) as u32;
    let panel = dock_panel(slots as usize, width, 0);
    let span = panel.width().saturating_sub(24 + slots * ICON_SIZE);
    if slots <= 1 {
        ICON_GAP
    } else {
        (span / (slots - 1)).min(ICON_GAP)
    }
}

fn dock_icon_rect(index: usize, slots: usize, width: u32, height: u32) -> Rect {
    let panel = dock_panel(slots, width, height);
    let gap = dock_gap(slots, width);
    let x = panel.x() + 12 + (index as u32 * (ICON_SIZE + gap)) as i32;
    let y = panel.y() + ((panel.height() - ICON_SIZE) / 2) as i32;
    Rect::new(x, y, ICON_SIZE, ICON_SIZE)
}

fn dock_icon_visual(base: Rect, scale: f32) -> Rect {
    let scale = scale.max(1.0);
    let width = (base.width() as f32 * scale).round() as u32;
    let height = (base.height() as f32 * scale).round() as u32;
    let center_x = base.x() + base.width() as i32 / 2;
    let lift = ((scale - 1.0) * 16.0).round() as i32;
    Rect::new(
        center_x - width as i32 / 2,
        base.bottom() - height as i32 - lift,
        width,
        height,
    )
}

fn dock_plus_rect(count: usize, width: u32, height: u32) -> Rect {
    dock_icon_rect(count, count + 1, width, height)
}

fn dock_hit(
    apps: &[AppWindow<'_>],
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    anim: &DockAnim,
) -> Option<usize> {
    let slots = apps.len() + 1;
    apps.iter()
        .enumerate()
        .find(|(index, app)| {
            let base = dock_icon_rect(*index, slots, width, height);
            let visual = dock_icon_visual(base, anim.scale_for(app.id));
            let hit = Rect::new(
                visual.x() - 2,
                visual.y() - 4,
                visual.width() + 4,
                visual.height() + 8,
            );
            hit.contains_point((x, y))
        })
        .map(|(index, _)| index)
}

fn dock_plus_hit(count: usize, x: i32, y: i32, width: u32, height: u32, anim: &DockAnim) -> bool {
    let base = dock_plus_rect(count, width, height);
    let visual = dock_icon_visual(base, anim.plus_scale);
    let hit = Rect::new(
        visual.x() - 2,
        visual.y() - 4,
        visual.width() + 4,
        visual.height() + 8,
    );
    hit.contains_point((x, y))
}

fn topmost_visible(apps: &[AppWindow<'_>]) -> Option<usize> {
    apps.iter()
        .filter(|app| !app.minimized)
        .max_by_key(|app| app.z)
        .map(|app| app.id)
}

fn focus(apps: &mut [AppWindow<'_>], id: usize, focused: &mut Option<usize>, next_z: &mut u32) {
    if let Some(app) = apps.iter_mut().find(|app| app.id == id) {
        *next_z += 1;
        app.z = *next_z;
        app.minimized = false;
        *focused = Some(id);
    }
}

fn cycle_focus(apps: &mut [AppWindow<'_>], focused: &mut Option<usize>, next_z: &mut u32) {
    if apps.is_empty() {
        return;
    }
    let current = focused.unwrap_or(apps[0].id);
    let index = apps.iter().position(|app| app.id == current).unwrap_or(0);
    let next = apps[(index + 1) % apps.len()].id;
    if let Some(app) = apps.iter_mut().find(|app| app.id == next) {
        *next_z += 1;
        app.z = *next_z;
        app.minimized = false;
    }
    *focused = Some(next);
}

fn close_app(
    apps: &mut Vec<AppWindow<'_>>,
    id: usize,
    focused: &mut Option<usize>,
    audio_owner: &mut Option<usize>,
) {
    if let Some(index) = apps.iter().position(|app| app.id == id) {
        let mut removed = apps.remove(index);
        removed.shutdown();
        if *focused == Some(id) {
            *focused = topmost_visible(apps);
        }
        // Release device audio so the next app opened can own it.
        if *audio_owner == Some(id) {
            *audio_owner = None;
        }
    }
}

fn snap_half(app: &mut AppWindow<'_>, left: bool, width: u32, height: u32) {
    let work = work_area(width, height);
    let restore = app
        .snap_restore
        .or(if app.maximized {
            app.restore_rect
        } else {
            Some(app.rect)
        })
        .unwrap_or(app.rect);
    let half = work.width() / 2;
    app.rect = if left {
        Rect::new(work.x(), work.y(), half, work.height())
    } else {
        Rect::new(
            work.x() + half as i32,
            work.y(),
            work.width() - half,
            work.height(),
        )
    };
    app.snap_restore = Some(restore);
    app.restore_rect = None;
    app.maximized = false;
}

fn toggle_maximize(app: &mut AppWindow<'_>, width: u32, height: u32) {
    app.snap_restore = None;
    if app.maximized {
        if let Some(restore) = app.restore_rect.take() {
            app.rect = restore;
        }
        app.maximized = false;
    } else {
        app.restore_rect = Some(app.rect);
        app.rect = work_area(width, height);
        app.maximized = true;
    }
}

fn snap_zone_at(x: i32, y: i32, width: u32, height: u32) -> Option<SnapZone> {
    let work = work_area(width, height);
    if x <= SNAP_EDGE {
        Some(SnapZone::LeftHalf)
    } else if x >= width as i32 - SNAP_EDGE {
        Some(SnapZone::RightHalf)
    } else if y <= work.y() + 6 || y <= SNAP_EDGE {
        Some(SnapZone::Maximize)
    } else {
        None
    }
}

fn work_area(width: u32, height: u32) -> Rect {
    Rect::new(
        0,
        STATUS_HEIGHT as i32,
        width,
        height.saturating_sub(STATUS_HEIGHT + DOCK_HEIGHT),
    )
}

fn clamp_windows(apps: &mut [AppWindow<'_>], width: u32, height: u32) {
    let work = work_area(width, height);
    for app in apps.iter_mut() {
        if app.maximized {
            app.rect = work;
            continue;
        }
        let window_width = app.rect.width().min(work.width()).max(1);
        let window_height = app.rect.height().min(work.height()).max(1);
        let x = app
            .rect
            .x()
            .clamp(work.x(), (work.right() - window_width as i32).max(work.x()));
        let y = app.rect.y().clamp(
            work.y(),
            (work.bottom() - window_height as i32).max(work.y()),
        );
        app.rect = Rect::new(x, y, window_width, window_height);
    }
}

fn resize_edge_at(app: &AppWindow<'_>, x: i32, y: i32) -> Option<ResizeEdge> {
    if app.minimized || app.maximized || !app.rect.contains_point((x, y)) {
        return None;
    }

    let border = 7;
    let left = x <= app.rect.x() + border;
    let right = x >= app.rect.right() - border;
    let top = y <= app.rect.y() + border;
    let bottom = y >= app.rect.bottom() - border;

    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeEdge::TopLeft),
        (_, true, true, _) => Some(ResizeEdge::TopRight),
        (true, _, _, true) => Some(ResizeEdge::BottomLeft),
        (_, true, _, true) => Some(ResizeEdge::BottomRight),
        (true, _, _, _) => Some(ResizeEdge::Left),
        (_, true, _, _) => Some(ResizeEdge::Right),
        (_, _, true, _) => Some(ResizeEdge::Top),
        (_, _, _, true) => Some(ResizeEdge::Bottom),
        _ => None,
    }
}

fn app_at(apps: &[AppWindow<'_>], x: i32, y: i32) -> Option<usize> {
    let mut order: Vec<usize> = (0..apps.len()).collect();
    order.sort_by_key(|index| std::cmp::Reverse(apps[*index].z));
    order
        .into_iter()
        .find(|index| !apps[*index].minimized && apps[*index].rect.contains_point((x, y)))
}

/// Ask the scrcpy server to resize the Android virtual display to match the
/// app window's video area, so the Android UI reflows instead of only scaling.
fn request_display_resize(app: &mut AppWindow<'_>) {
    let area = app.video_area();
    if area.width() == 0 || area.height() == 0 {
        return;
    }
    let width = area.width().clamp(64, 4096) as u16;
    let height = area.height().clamp(64, 4096) as u16;
    // Compare against the last *requested* size, not the last decoded frame:
    // the server is debounced, so a fast resize A -> B can arrive before A's
    // frames, and B must still be sent.
    if app.requested_display_size == Some((width, height)) {
        return;
    }
    app.requested_display_size = Some((width, height));
    app.send_input(InputCommand::ResizeDisplay { width, height });
}

fn map_to_app(x: i32, y: i32, app: &AppWindow<'_>) -> (i32, i32) {
    let video = app.video_rect();
    if video.width() == 0 || video.height() == 0 {
        return (0, 0);
    }
    let rx = (x - video.x()) as f32 / video.width() as f32;
    let ry = (y - video.y()) as f32 / video.height() as f32;
    (
        (rx * app.display_width as f32).clamp(0.0, app.display_width as f32 - 1.0) as i32,
        (ry * app.display_height as f32).clamp(0.0, app.display_height as f32 - 1.0) as i32,
    )
}

fn fit_inside(container: Rect, width: u32, height: u32) -> Rect {
    if width == 0 || height == 0 {
        return container;
    }
    let scale =
        (container.width() as f32 / width as f32).min(container.height() as f32 / height as f32);
    let w = (width as f32 * scale).max(1.0) as u32;
    let h = (height as f32 * scale).max(1.0) as u32;
    let x = container.x() + (container.width().saturating_sub(w) / 2) as i32;
    let y = container.y() + (container.height().saturating_sub(h) / 2) as i32;
    Rect::new(x, y, w, h)
}

fn mouse_button_mask(button: MouseButton) -> Option<i32> {
    match button {
        MouseButton::Left => Some(BUTTON_PRIMARY),
        MouseButton::Right => Some(BUTTON_SECONDARY),
        MouseButton::Middle => Some(BUTTON_TERTIARY),
        _ => None,
    }
}

fn title_for(package: &str) -> String {
    package_label(package)
}

fn package_label(package: &str) -> String {
    let last = package.rsplit('.').next().unwrap_or(package);
    let mut spaced = String::with_capacity(last.len() + 4);
    let mut previous_lower = false;
    for character in last.chars() {
        if character == '_' || character == '-' {
            if !spaced.ends_with(' ') {
                spaced.push(' ');
            }
            previous_lower = false;
            continue;
        }
        if character.is_ascii_uppercase() && previous_lower && !spaced.ends_with(' ') {
            spaced.push(' ');
        }
        spaced.push(character);
        previous_lower = character.is_ascii_lowercase() || character.is_ascii_digit();
    }

    let mut result = String::with_capacity(spaced.len());
    let mut capitalize = true;
    for character in spaced.chars() {
        if character == ' ' {
            result.push(character);
            capitalize = true;
        } else if capitalize {
            result.extend(character.to_uppercase());
            capitalize = false;
        } else {
            result.push(character);
        }
    }
    if result.is_empty() {
        "App".to_string()
    } else {
        result
    }
}

fn initial_for(package: &str) -> String {
    package_label(package)
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string()
}

fn clipped(text: &str, max: usize) -> Cow<'_, str> {
    if text.chars().count() <= max {
        Cow::Borrowed(text)
    } else {
        let mut result = String::with_capacity(max + 3);
        result.extend(text.chars().take(max.saturating_sub(1)));
        result.push('…');
        Cow::Owned(result)
    }
}

fn inset_rect(rect: Rect, amount: i32) -> Rect {
    let width = rect.width().saturating_sub((amount * 2).max(0) as u32);
    let height = rect.height().saturating_sub((amount * 2).max(0) as u32);
    Rect::new(rect.x() + amount, rect.y() + amount, width, height)
}

fn approach(current: f32, target: f32, dt: f32, speed: f32) -> f32 {
    let factor = 1.0 - (-dt * speed).exp();
    current + (target - current) * factor
}

fn lighten(color: Color, amount: f32) -> Color {
    let amount = amount.clamp(0.0, 1.0);
    Color::RGBA(
        (color.r as f32 + (255.0 - color.r as f32) * amount) as u8,
        (color.g as f32 + (255.0 - color.g as f32) * amount) as u8,
        (color.b as f32 + (255.0 - color.b as f32) * amount) as u8,
        color.a,
    )
}

fn shade(color: Color, factor: f32) -> Color {
    let factor = factor.clamp(0.0, 1.0);
    Color::RGBA(
        (color.r as f32 * factor) as u8,
        (color.g as f32 * factor) as u8,
        (color.b as f32 * factor) as u8,
        color.a,
    )
}

fn desaturate(color: Color, amount: f32) -> Color {
    let amount = amount.clamp(0.0, 1.0);
    let luminance = color.r as f32 * 0.299 + color.g as f32 * 0.587 + color.b as f32 * 0.114;
    Color::RGBA(
        (color.r as f32 + (luminance - color.r as f32) * amount) as u8,
        (color.g as f32 + (luminance - color.g as f32) * amount) as u8,
        (color.b as f32 + (luminance - color.b as f32) * amount) as u8,
        color.a,
    )
}

fn capture_app_snapshot(
    canvas: &mut Canvas<Window>,
    apps: &[AppWindow<'_>],
    package: &str,
) -> Result<Vec<u8>, String> {
    let app = apps
        .iter()
        .find(|app| app.package == package && !app.minimized)
        .ok_or_else(|| format!("no visible window for {package}"))?;
    let rect = app.video_rect();
    if rect.width() == 0 || rect.height() == 0 {
        return Err("window has no visible content".to_string());
    }
    let pixels = canvas
        .read_pixels(Some(rect), PixelFormatEnum::RGBA32)
        .map_err(|error| format!("snapshot readback failed: {error}"))?;
    let expected = rect.width() as usize * rect.height() as usize * 4;
    if pixels.len() < expected {
        return Err("snapshot readback was too short".to_string());
    }
    let frame = Frame {
        width: rect.width() as usize,
        height: rect.height() as usize,
        data: pixels[..expected].to_vec(),
    };
    crate::decoder::encode_png(&frame).map_err(|error| error.to_string())
}

fn capture_canvas(canvas: &mut Canvas<Window>, path: &Path) -> Result<(), String> {
    let (width, height) = canvas.window().size();
    let pixels = canvas
        .read_pixels(None, PixelFormatEnum::RGBA32)
        .map_err(|error| error.to_string())?;
    let row = width as usize * 4;
    let stride = pixels.len() / height.max(1) as usize;
    if stride < row {
        return Err("render target readback returned a short buffer".to_string());
    }
    let mut data = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        let start = y * stride;
        data.extend_from_slice(&pixels[start..start + row]);
    }
    let frame = Frame {
        width: width as usize,
        height: height as usize,
        data,
    };
    save_png(&frame, path).map_err(|error| error.to_string())?;
    println!("screenshot: {}", path.display());
    Ok(())
}

fn app_color(package: &str) -> Color {
    let mut hash: u32 = 2166136261;
    for byte in package.bytes() {
        hash ^= byte as u32;
        hash = hash.wrapping_mul(16777619);
    }
    Color::RGB(
        70 + ((hash >> 2) & 0x7f) as u8,
        80 + ((hash >> 10) & 0x7f) as u8,
        110 + ((hash >> 18) & 0x7f) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_labels_are_readable() {
        assert_eq!(package_label("com.android.settings"), "Settings");
        assert_eq!(package_label("com.example.my_app"), "My App");
        assert_eq!(package_label("com.example.MainActivity"), "Main Activity");
        assert_eq!(initial_for("com.google.android.deskclock"), "D");
    }

    #[test]
    fn launcher_formats_versions_and_filters_entries() {
        assert_eq!(format_version("1.2.3", 42), "v1.2.3 (42)");
        assert_eq!(format_version("v2.0", 0), "v2.0");
        assert_eq!(format_version("", 7), "(7)");
        assert_eq!(format_version("", 0), "");

        let metas = vec![
            crate::appmeta::AppMeta {
                package: "com.example.zeta".into(),
                label: "Zeta".into(),
                version_name: "1.0".into(),
                version_code: 1,
                system: false,
                icon: None,
            },
            crate::appmeta::AppMeta {
                package: "com.android.settings".into(),
                label: "Settings".into(),
                version_name: "13".into(),
                version_code: 33,
                system: true,
                icon: None,
            },
        ];
        let mut launcher = Launcher::new(vec!["com.example.zeta".into()]);
        launcher.apply_metadata(metas);
        assert_eq!(launcher.entries.len(), 2);
        assert_eq!(launcher.entries[0].label, "Settings");
        assert_eq!(launcher.count(LauncherFilter::All), 2);
        assert_eq!(launcher.count(LauncherFilter::User), 1);
        launcher.set_filter(LauncherFilter::User);
        assert_eq!(launcher.filtered.len(), 1);
        assert_eq!(
            launcher.selected_package().as_deref(),
            Some("com.example.zeta")
        );
        launcher.set_query("nomatch".into());
        assert!(launcher.filtered.is_empty());
    }

    #[test]
    fn launcher_grid_metrics_and_navigation() {
        let grid = launcher_grid(1440, 900);
        assert_eq!(grid.columns, 7);
        assert_eq!(grid.rows, 5);
        assert_eq!(grid.page_size, 35);
        assert!(grid.icon_size >= 56 && grid.icon_size <= 84);

        let metas = (0..10)
            .map(|index| crate::appmeta::AppMeta {
                package: format!("com.example.app{index:02}"),
                label: format!("App {index:02}"),
                version_name: String::new(),
                version_code: 0,
                system: false,
                icon: None,
            })
            .collect();
        let mut launcher = Launcher::new(Vec::new());
        launcher.apply_metadata(metas);
        assert_eq!(launcher.filtered.len(), 10);
        launcher.move_grid(0, 1, 4, 2, 8);
        assert_eq!(launcher.selected, 4);
        launcher.move_grid(1, 0, 4, 2, 8);
        assert_eq!(launcher.selected, 5);
        launcher.move_grid(1, 0, 4, 2, 8);
        launcher.move_grid(1, 0, 4, 2, 8);
        assert_eq!(launcher.selected, 7);
        launcher.move_grid(1, 0, 4, 2, 8);
        assert_eq!(
            launcher.selected, 8,
            "right at page edge moves to next page"
        );
        launcher.change_page(-1, 8);
        assert_eq!(launcher.selected, 0);
        launcher.set_page(1, 8);
        assert_eq!(launcher.selected, 8);
    }

    #[test]
    fn wraps_long_launcher_labels_to_two_lines() {
        assert_eq!(wrap_label("Settings", 20), vec!["Settings"]);
        let lines = wrap_label("Google Play Services", 10);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "Google");
        assert_eq!(lines[1], "Play Serv…");
        let lines = wrap_label("中文应用名称测试非常非常长", 6);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
    }

    #[test]
    fn work_area_reserves_status_and_dock() {
        let work = work_area(1440, 900);
        assert_eq!(work.y(), STATUS_HEIGHT as i32);
        assert_eq!(work.height(), 900 - STATUS_HEIGHT - DOCK_HEIGHT);
    }

    #[test]
    fn snap_zones_are_clear() {
        assert_eq!(snap_zone_at(2, 400, 1440, 900), Some(SnapZone::LeftHalf));
        assert_eq!(
            snap_zone_at(1438, 400, 1440, 900),
            Some(SnapZone::RightHalf)
        );
        assert_eq!(snap_zone_at(720, 31, 1440, 900), Some(SnapZone::Maximize));
        assert_eq!(snap_zone_at(720, 400, 1440, 900), None);
    }

    #[test]
    fn clipping_is_borrowed_until_needed() {
        assert!(matches!(clipped("short", 16), Cow::Borrowed(_)));
        assert_eq!(clipped("a longer title", 6), "a lon…");
    }
}
