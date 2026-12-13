//! Shared application state, kept in Tauri's managed state and reached from every thread through the `AppHandle`.

use crate::config::{self, Config};
use crate::ffmpeg::Tools;
use crate::formats::Kind;
use crate::queue::Queue;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Mutex, RwLock};
use std::time::Instant;
use tauri::{AppHandle, Manager};

pub const TOOL_ID: &str = "formora";
pub const REPO: &str = "GrigoryyKach/formora";
pub const SUPPORT_URL: &str = "https://donatello.to/MicsGame";

/// What the menu is showing right now.
#[derive(Default)]
pub struct MenuState {
    pub visible: bool,
    pub files: Vec<PathBuf>,
    /// Physical pixels: window rectangle (left, top, right, bottom) for the "released over the menu" check.
    pub rect: (i32, i32, i32, i32),
    pub generation: u64,
    pub triggered_at: Option<Instant>,
    /// Ring centre inside the window, logical pixels, and the scale factor of the monitor it is on.
    pub center: (f64, f64),
    pub scale: f64,
    /// Time from the trigger to the window being shown and to the first picture (milliseconds), for measuring.
    pub shown_ms: Option<u128>,
}

/// An editor window: what it was opened for and what it keeps in memory.
pub struct Session {
    pub files: Vec<PathBuf>,
    pub tool: String,
    pub kind: Option<Kind>,
    /// Oriented original of a picture, kept so previews, estimates and saving do not decode it again.
    pub image: Option<std::sync::Arc<image::DynamicImage>>,
    /// Files made for this window (thumbnails, proxy) removed when it closes.
    pub temp: Vec<PathBuf>,
    /// Stops the background work of this window when it closes.
    pub stop: std::sync::Arc<AtomicBool>,
    pub pids: std::sync::Arc<AtomicU32>,
}

/// Work waiting for the user to install FFmpeg.
#[derive(Clone, Debug)]
pub enum Pending {
    Convert { files: Vec<PathBuf>, target: String },
    Edit { files: Vec<PathBuf>, tool: String },
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    /// idle, downloading, verifying, extracting, done, failed
    pub phase: String,
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
}

pub struct Shared {
    pub cfg: RwLock<Config>,
    pub tools: Mutex<Option<Tools>>,
    pub menu: Mutex<MenuState>,
    pub sessions: Mutex<HashMap<String, Session>>,
    pub pending: Mutex<Vec<Pending>>,
    pub download: Mutex<Download>,
    pub queue: Queue,
    pub oneshot: AtomicBool,
    pub hook_thread: AtomicU32,
    pub editor_seq: AtomicU32,
    /// Tag of a newer release found by the startup check.
    pub update_tag: Mutex<Option<String>>,
    pub started: Instant,
}

impl Shared {
    pub fn new(cfg: Config, oneshot: bool) -> Self {
        Self {
            cfg: RwLock::new(cfg),
            tools: Mutex::new(None),
            menu: Mutex::new(MenuState::default()),
            sessions: Mutex::new(HashMap::new()),
            pending: Mutex::new(Vec::new()),
            download: Mutex::new(Download { phase: "idle".into(), ..Default::default() }),
            queue: Queue::default(),
            oneshot: AtomicBool::new(oneshot),
            hook_thread: AtomicU32::new(0),
            editor_seq: AtomicU32::new(1),
            update_tag: Mutex::new(None),
            started: Instant::now(),
        }
    }
}

pub fn shared(app: &AppHandle) -> tauri::State<'_, Shared> {
    app.state::<Shared>()
}

pub fn cfg(app: &AppHandle) -> Config {
    shared(app).cfg.read().map(|c| c.clone()).unwrap_or_default()
}

/// The language in use: the setting, else English.
pub fn lang(app: &AppHandle) -> String {
    cfg(app).language.unwrap_or_else(|| "en".into())
}

/// FFmpeg as currently located (the result is cached; `refresh_tools` looks again).
pub fn tools(app: &AppHandle) -> Option<Tools> {
    let s = shared(app);
    if let Some(t) = s.tools.lock().ok().and_then(|g| g.clone()) {
        if t.ffmpeg.is_file() {
            return Some(t);
        }
    }
    refresh_tools(app)
}

pub fn refresh_tools(app: &AppHandle) -> Option<Tools> {
    let c = cfg(app);
    let found = crate::ffmpeg::locate(&c.ffmpeg_path, &config::data_dir());
    if let Ok(mut g) = shared(app).tools.lock() {
        *g = found.clone();
    }
    found
}
