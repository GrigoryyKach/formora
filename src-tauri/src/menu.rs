//! The drag menu: showing the window under the pointer, feeding it the files that are dragged over it, and
//! reacting to what the Windows hooks report.
//!
//! The window is the drop target (Tauri registers an `IDropTarget` that offers `DROPEFFECT_COPY` only, so a
//! drop can never turn into a move that deletes the source). Rust keeps the truth about the dragged files; the page
//! only draws the ring and tells which segment the pointer is on.

use crate::config;
use crate::formats::{self, Kind};
use crate::state::{self, shared};
use serde::Serialize;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Theme, WebviewUrl, WebviewWindowBuilder};

/// Window size in logical pixels: room for two rings, the caption above them and a shadow.
pub const W: f64 = 560.0;
pub const H: f64 = 620.0;
/// Distance from the ring centre after which the menu hides (logical pixels).
pub const HIDE_RADIUS: f64 = 300.0;

#[derive(Serialize, Clone)]
pub struct FileInfo {
    pub path: String,
    pub name: String,
    pub kind: Option<Kind>,
}

#[derive(Serialize, Clone, Default)]
pub struct Lists {
    pub files: Vec<FileInfo>,
    pub kind: Option<Kind>,
    pub targets: Vec<&'static str>,
    pub edits: Vec<&'static str>,
}

pub fn lists_for(files: &[PathBuf]) -> Lists {
    Lists {
        files: files
            .iter()
            .map(|f| FileInfo { path: f.to_string_lossy().into_owned(), name: f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), kind: formats::kind_of(f) })
            .collect(),
        kind: formats::common_kind(files),
        targets: formats::targets_for(files),
        edits: formats::edits_for(files),
    }
}

/// Only existing files count; folders and missing paths are dropped.
pub fn only_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| p.is_file()).cloned().collect()
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MenuInit {
    pub lang: String,
    pub theme: String,
    pub cx: f64,
    pub cy: f64,
    pub scale: f64,
    pub lists: Lists,
    pub shown_ms: Option<u128>,
}

pub fn init_payload(app: &AppHandle) -> MenuInit {
    let c = state::cfg(app);
    let s = shared(app);
    let m = s.menu.lock().unwrap_or_else(|e| e.into_inner());
    MenuInit { lang: c.language.unwrap_or_else(|| "en".into()), theme: c.theme, cx: m.center.0, cy: m.center.1, scale: m.scale, lists: lists_for(&m.files), shown_ms: m.shown_ms }
}

fn webview_dir() -> PathBuf {
    config::data_dir().join("webview")
}

fn build_window(app: &AppHandle, visible: bool) -> Result<tauri::WebviewWindow, tauri::Error> {
    let mut b = WebviewWindowBuilder::new(app, "menu", WebviewUrl::App("index.html?w=menu".into()))
        .title("Formora menu")
        .inner_size(W, H)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focusable(false)
        .focused(false)
        .visible(visible)
        .data_directory(webview_dir());
    match state::cfg(app).theme.as_str() {
        "dark" => b = b.theme(Some(Theme::Dark)),
        "light" => b = b.theme(Some(Theme::Light)),
        _ => {}
    }
    b.build()
}

/// Keeps one hidden menu window ready when the setting asks for it (faster to show, one WebView2 process stays).
pub fn prewarm(app: &AppHandle) {
    if !state::cfg(app).menu_prewarm || app.get_webview_window("menu").is_some() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Ok(w) = build_window(&app, false) {
            let _ = w.set_position(PhysicalPosition::new(-32000, -32000));
        }
    });
}

/// Shows the menu with the ring centred on the physical point (x, y). `files` is only for the debug command:
/// a real drag delivers its files when the pointer enters the window.
pub fn show(app: &AppHandle, x: i32, y: i32, at: Instant, files: Vec<PathBuf>) {
    let s = shared(app);
    if s.menu.lock().map(|m| m.visible).unwrap_or(false) {
        return;
    }
    let mon = app.monitor_from_point(x as f64, y as f64).ok().flatten().or_else(|| app.primary_monitor().ok().flatten());
    let (scale, mx, my, mw, mh) = match &mon {
        Some(m) => (m.scale_factor(), m.position().x, m.position().y, m.size().width as i32, m.size().height as i32),
        None => (1.0, 0, 0, 1920, 1080),
    };
    let (pw, ph) = ((W * scale).round() as i32, (H * scale).round() as i32);
    // Keep the whole window on the monitor; the ring is then drawn where the pointer is inside the window.
    let left = (x - pw / 2).clamp(mx, (mx + mw - pw).max(mx));
    let top = (y - ph / 2).clamp(my, (my + mh - ph).max(my));
    // Near a screen edge the window cannot be centred on the pointer; then the ring moves inside the window so
    // that none of it is cut off (the pointer is no longer exactly in the middle, which does not matter).
    let l = lists_for(&files);
    let outer = if l.targets.len() > 8 { 236.0 } else { 160.0 };
    let (lo_x, hi_x) = (outer + 10.0, W - outer - 10.0);
    let (lo_y, hi_y) = (outer + 44.0, H - outer - 10.0);
    let raw = ((x - left) as f64 / scale, (y - top) as f64 / scale);
    let center = (raw.0.clamp(lo_x, hi_x.max(lo_x)), raw.1.clamp(lo_y, hi_y.max(lo_y)));
    {
        let mut m = s.menu.lock().unwrap_or_else(|e| e.into_inner());
        m.visible = true;
        m.generation += 1;
        m.files = files;
        m.rect = (left, top, left + pw, top + ph);
        m.center = center;
        m.scale = scale;
        m.triggered_at = Some(at);
        m.shown_ms = None;
    }
    #[cfg(windows)]
    crate::hook_win::set_radius((HIDE_RADIUS * scale) as i32);

    let existing = app.get_webview_window("menu");
    let prewarmed = existing.is_some() && state::cfg(app).menu_prewarm;
    let win = match existing {
        Some(w) if prewarmed => Ok(w),
        Some(w) => {
            // A window of an earlier drag that is still going away.
            let _ = w.destroy();
            for _ in 0..40 {
                if app.get_webview_window("menu").is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            build_window(app, false)
        }
        None => build_window(app, false),
    };
    let Ok(win) = win else {
        close(app);
        return;
    };
    let _ = win.set_size(PhysicalSize::new(pw as u32, ph as u32));
    let _ = win.set_position(PhysicalPosition::new(left, top));
    let _ = win.show();
    let ms = at.elapsed().as_millis();
    if let Ok(mut m) = s.menu.lock() {
        m.shown_ms = Some(ms);
    }
    if prewarmed {
        let _ = app.emit_to("menu", "menu:reset", init_payload(app));
    }
}

/// Hides the menu: the window is destroyed (or hidden again when one is kept ready).
pub fn close(app: &AppHandle) {
    let s = shared(app);
    if let Ok(mut m) = s.menu.lock() {
        m.visible = false;
        m.files.clear();
    }
    if let Some(w) = app.get_webview_window("menu") {
        if state::cfg(app).menu_prewarm {
            let _ = w.hide();
            let _ = app.emit_to("menu", "menu:hidden", ());
        } else {
            let _ = w.destroy();
        }
    }
}

pub fn is_visible(app: &AppHandle) -> bool {
    shared(app).menu.lock().map(|m| m.visible).unwrap_or(false)
}

// ───────────────────────────── drag events from the window ─────────────────────────────

#[derive(Serialize, Clone, Copy)]
pub struct Pos {
    pub x: f64,
    pub y: f64,
}

pub fn drag_enter(app: &AppHandle, paths: &[PathBuf], pos: (f64, f64)) {
    let files = only_files(paths);
    if let Ok(mut m) = shared(app).menu.lock() {
        m.files = files.clone();
    }
    let _ = app.emit_to("menu", "menu:files", lists_for(&files));
    let _ = app.emit_to("menu", "menu:over", Pos { x: pos.0, y: pos.1 });
}

pub fn drag_over(app: &AppHandle, pos: (f64, f64)) {
    let _ = app.emit_to("menu", "menu:over", Pos { x: pos.0, y: pos.1 });
}

pub fn drag_leave(app: &AppHandle) {
    let _ = app.emit_to("menu", "menu:leave", ());
}

/// The button was released over the window. The page decides which segment it was; if it never answers the
/// menu closes by itself.
pub fn drag_drop(app: &AppHandle, pos: (f64, f64)) {
    let gen = shared(app).menu.lock().map(|m| m.generation).unwrap_or(0);
    let _ = app.emit_to("menu", "menu:drop", Pos { x: pos.0, y: pos.1 });
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        let same = shared(&app2).menu.lock().map(|m| m.visible && m.generation == gen).unwrap_or(false);
        if same {
            close(&app2);
        }
    });
}

// ───────────────────────────── hook messages ─────────────────────────────

#[cfg(windows)]
pub fn start_hooks(app: &AppHandle) {
    use crate::hook_win::{self, HookMsg};
    let (tx, rx) = std::sync::mpsc::channel::<HookMsg>();
    let groups = crate::trigger::required_groups(&state::cfg(app).trigger);
    match hook_win::start(tx, groups) {
        Some(tid) => shared(app).hook_thread.store(tid, std::sync::atomic::Ordering::SeqCst),
        None => return,
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("formora-menu".into())
        .spawn(move || {
            for msg in rx {
                handle(&app, msg);
            }
        })
        .ok();
}

#[cfg(windows)]
fn handle(app: &AppHandle, msg: crate::hook_win::HookMsg) {
    use crate::hook_win::{self, HookMsg};
    match msg {
        HookMsg::Show { x, y, at } => {
            let c = state::cfg(app);
            let blocked = (!c.over_fullscreen && hook_win::foreground_fullscreen()) || hook_win::foreground_exe().is_some_and(|e| c.excluded.iter().any(|x| *x == e));
            if blocked {
                hook_win::refuse();
            } else {
                show(app, x, y, at, Vec::new());
            }
        }
        HookMsg::Hide => close(app),
        HookMsg::Release { x, y } => {
            let (inside, gen) = {
                let s = shared(app);
                let m = s.menu.lock().unwrap_or_else(|e| e.into_inner());
                (m.visible && x >= m.rect.0 && x < m.rect.2 && y >= m.rect.1 && y < m.rect.3, m.generation)
            };
            if inside {
                // A drop is on its way to the window; wait for it, but not forever.
                let app2 = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(900));
                    let same = shared(&app2).menu.lock().map(|m| m.visible && m.generation == gen).unwrap_or(false);
                    if same {
                        close(&app2);
                    }
                });
            } else {
                close(app);
            }
        }
        HookMsg::Mode => {
            let _ = app.emit_to("menu", "menu:mode", ());
        }
    }
}

#[cfg(windows)]
pub fn set_trigger(setting: &str) {
    crate::hook_win::set_groups(crate::trigger::required_groups(setting));
}

#[cfg(not(windows))]
pub fn start_hooks(_app: &AppHandle) {}

#[cfg(not(windows))]
pub fn set_trigger(_setting: &str) {}
