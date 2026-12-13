//! The drag menu: where the ring appears, what it offers for the dragged files, and what the Windows hooks report.
//!
//! The ring itself is a native window (`ring_win`) drawn by `ring`; it is the drop target. Nothing here needs a WebView.

use crate::formats::{self, Kind};
use crate::ring::{Scene, Seg};
#[cfg_attr(not(windows), allow(unused_imports))]
use crate::state::{self, shared};
use serde::Serialize;
use std::path::PathBuf;
#[cfg_attr(not(windows), allow(unused_imports))]
use std::time::Duration;
use std::time::Instant;
use tauri::AppHandle;

pub use crate::ring::{H, W};
/// Distance from the ring centre after which the menu hides (logical pixels).
pub const HIDE_RADIUS: f32 = 300.0;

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

/// Shows the ring centred on the physical point (x, y). `files` is only for the debug command:
/// a real drag delivers its files when the pointer enters the ring window.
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
    let (pw, ph) = ((W as f64 * scale).ceil() as i32, (H as f64 * scale).ceil() as i32);
    // Keep the whole window on the monitor; the ring is then drawn where the pointer is inside the window.
    let left = (x - pw / 2).clamp(mx, (mx + mw - pw).max(mx));
    let top = (y - ph / 2).clamp(my, (my + mh - ph).max(my));
    let raw = ((x - left) as f32 / scale as f32, (y - top) as f32 / scale as f32);
    {
        let mut m = s.menu.lock().unwrap_or_else(|e| e.into_inner());
        m.visible = true;
        m.generation += 1;
        m.rect = (left, top, left + pw, top + ph);
        m.scale = scale;
        m.triggered_at = Some(at);
        m.shown_ms = None;
    }
    #[cfg(windows)]
    {
        crate::hook_win::set_radius((HIDE_RADIUS as f64 * scale) as i32);
        crate::ring_win::show(crate::ring_win::ShowArgs { left, top, scale: scale as f32, raw, files, at, dark: crate::windows::is_dark(app), lang: state::lang(app) });
    }
    #[cfg(not(windows))]
    let _ = (raw, files);
}

/// Hides the ring.
pub fn close(app: &AppHandle) {
    let s = shared(app);
    let was = {
        let mut m = s.menu.lock().unwrap_or_else(|e| e.into_inner());
        let was = m.visible;
        m.visible = false;
        was
    };
    if was {
        #[cfg(windows)]
        crate::ring_win::hide();
        crate::windows::trim_memory_later(app);
    }
}

pub fn is_visible(app: &AppHandle) -> bool {
    shared(app).menu.lock().map(|m| m.visible).unwrap_or(false)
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
        HookMsg::Mode => crate::ring_win::toggle_mode(),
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

// ───────────────────────────── what the ring shows ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Convert,
    Edit,
}

/// Convert, unless the files can only be edited.
pub fn start_mode(l: &Lists) -> Mode {
    if l.targets.is_empty() && !l.edits.is_empty() { Mode::Edit } else { Mode::Convert }
}

pub fn has_items(l: &Lists, mode: Mode) -> bool {
    match mode {
        Mode::Convert => !l.targets.is_empty(),
        Mode::Edit => !l.edits.is_empty(),
    }
}

fn edit_label(lang: &str, id: &str, kind: Option<Kind>) -> String {
    let key = match (id, kind) {
        ("crop", Some(Kind::Video)) => "edit.cropVideo",
        ("crop", _) => "edit.crop",
        ("resize", _) => "edit.resize",
        ("compress", _) => "edit.compress",
        ("trim", _) => "edit.trim",
        ("gif", _) => "edit.gif",
        _ => return id.to_string(),
    };
    crate::strings::tr(lang, key).to_string()
}

pub fn segments(l: &Lists, mode: Mode, lang: &str) -> Vec<Seg> {
    match mode {
        Mode::Convert => l
            .targets
            .iter()
            .map(|id| {
                if *id == "audio" {
                    Seg { id: id.to_string(), label: crate::strings::tr(lang, "target.audio").to_string(), icon: Some("audio") }
                } else {
                    Seg { id: id.to_string(), label: id.to_uppercase(), icon: None }
                }
            })
            .collect(),
        Mode::Edit => l
            .edits
            .iter()
            .map(|id| Seg {
                id: id.to_string(),
                label: edit_label(lang, id, l.kind),
                icon: Some(match *id {
                    "crop" => "crop",
                    "resize" => "resize",
                    "compress" => "compress",
                    "trim" => "trim",
                    "gif" => "gif",
                    _ => "pencil",
                }),
            })
            .collect(),
    }
}

/// The line above the ring: what dropping here would do.
pub fn caption(l: &Lists, mode: Mode, active: Option<&str>, lang: &str) -> String {
    use crate::strings::tr;
    if l.files.is_empty() {
        return tr(lang, "menu.waiting").into();
    }
    match (active, mode) {
        (Some("center"), Mode::Convert) => tr(lang, "menu.toEdit").into(),
        (Some("center"), Mode::Edit) => tr(lang, "menu.toConvert").into(),
        (Some("audio"), Mode::Convert) => tr(lang, "menu.dropAudio").into(),
        (Some(id), Mode::Convert) => tr(lang, "menu.dropConvert").replace("{fmt}", &id.to_uppercase()),
        (Some(id), Mode::Edit) => tr(lang, "menu.dropEdit").replace("{action}", &edit_label(lang, id, l.kind)),
        (None, Mode::Convert) if l.targets.is_empty() => tr(lang, "menu.noTargets").into(),
        (None, Mode::Edit) if l.edits.is_empty() => tr(lang, "menu.noEdits").into(),
        (None, Mode::Convert) => tr(lang, "menu.hintConvert").into(),
        (None, Mode::Edit) => tr(lang, "menu.hintEdit").into(),
    }
}

/// Everything the picture needs, for the ring centred at (cx, cy).
pub fn scene(l: &Lists, mode: Mode, active: Option<&str>, lang: &str, dark: bool, cx: f32, cy: f32) -> Scene {
    let (icon, label) = match mode {
        Mode::Convert => ("convert", crate::strings::tr(lang, "mode.convert")),
        Mode::Edit => ("pencil", crate::strings::tr(lang, "mode.edit")),
    };
    Scene { segs: segments(l, mode, lang), center_icon: icon, center_label: label.to_string(), caption: caption(l, mode, active, lang), active: active.map(str::to_string), cx, cy, dark }
}

/// Where the ring centre goes inside the picture for a pointer at `raw` (logical pixels in the picture):
/// near a screen edge the picture cannot be centred on the pointer, so the ring moves inside it and is never cut off.
pub fn clamp_center(raw: (f32, f32), segments: usize) -> (f32, f32) {
    let outer = crate::ring::outer_radius(segments);
    let (lo_x, hi_x) = (outer + 10.0, W - outer - 10.0);
    let (lo_y, hi_y) = (outer + 44.0, H - outer - 10.0);
    (raw.0.clamp(lo_x, hi_x.max(lo_x)), raw.1.clamp(lo_y, hi_y.max(lo_y)))
}
