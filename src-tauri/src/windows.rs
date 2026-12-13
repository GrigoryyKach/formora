//! Creating and destroying the app's windows. Every window is made when it is needed and destroyed when it is
//! closed, so while nothing is open no WebView2 process exists. All windows load the same page with a different
//! `w=` query (menu, panel, settings, editor, progress, ffmpeg).

use crate::config;
use crate::formats;
use crate::state::{self, shared, Pending, Session};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use tauri::webview::Color;
use tauri::{AppHandle, Manager, PhysicalPosition, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// True when the system is set to dark mode (Windows: the apps theme; elsewhere light is assumed).
pub fn system_dark() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
            .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
            .map(|v| v == 0)
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn is_dark(app: &AppHandle) -> bool {
    match state::cfg(app).theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => system_dark(),
    }
}

/// Window colour before the page paints, so a dark theme does not flash white.
fn bg(app: &AppHandle) -> Color {
    if is_dark(app) { Color(20, 20, 21, 255) } else { Color(250, 250, 250, 255) }
}

fn forced_theme(app: &AppHandle) -> Option<Theme> {
    match state::cfg(app).theme.as_str() {
        "dark" => Some(Theme::Dark),
        "light" => Some(Theme::Light),
        _ => None,
    }
}

/// One shared WebView2 profile folder inside the data folder, so a test run leaves nothing elsewhere.
fn webview_dir() -> PathBuf {
    config::data_dir().join("webview")
}

fn url(view: &str) -> WebviewUrl {
    WebviewUrl::App(format!("index.html?w={view}").into())
}

fn focus_existing(app: &AppHandle, label: &str) -> bool {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        true
    } else {
        false
    }
}

fn normal_window(app: &AppHandle, label: &str, view: &str, title: &str, size: (f64, f64), min: (f64, f64)) -> Result<WebviewWindow, tauri::Error> {
    let mut b = WebviewWindowBuilder::new(app, label, url(view))
        .title(title)
        .inner_size(size.0, size.1)
        .min_inner_size(min.0, min.1)
        .decorations(false)
        .center()
        .background_color(bg(app))
        .data_directory(webview_dir());
    if let Some(t) = forced_theme(app) {
        b = b.theme(Some(t));
    }
    b.build()
}

pub fn open_settings(app: &AppHandle) {
    if focus_existing(app, "settings") {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = normal_window(&app, "settings", "settings", "Formora", (600.0, 760.0), (520.0, 520.0));
    });
}

pub fn open_panel(app: &AppHandle) {
    if focus_existing(app, "panel") {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = normal_window(&app, "panel", "panel", "Formora", (520.0, 700.0), (420.0, 560.0));
    });
}

pub fn open_ffmpeg_dialog(app: &AppHandle) {
    if focus_existing(app, "ffmpeg") {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = normal_window(&app, "ffmpeg", "ffmpeg", "Formora", (460.0, 300.0), (400.0, 260.0));
    });
}

/// The small window with the running jobs and the recent results, in the bottom-right corner of the screen.
pub fn open_progress(app: &AppHandle) {
    if app.get_webview_window("progress").is_some() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if app.get_webview_window("progress").is_some() {
            return;
        }
        let mut b = WebviewWindowBuilder::new(&app, "progress", url("progress"))
            .title("Formora")
            .inner_size(380.0, 260.0)
            // Not `resizable(false)`: that leaves a white strip where the invisible frame is. Min and max size pin it instead.
            .min_inner_size(380.0, 260.0)
            .max_inner_size(380.0, 260.0)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(false)
            .background_color(bg(&app))
            .data_directory(webview_dir());
        if let Some(t) = forced_theme(&app) {
            b = b.theme(Some(t));
        }
        if let Ok(w) = b.build() {
            if let Ok(Some(m)) = app.primary_monitor() {
                let wa = m.work_area();
                let sf = m.scale_factor();
                let (ww, hh) = ((380.0 * sf) as i32, (260.0 * sf) as i32);
                let margin = (12.0 * sf) as i32;
                let _ = w.set_position(PhysicalPosition::new(wa.position.x + wa.size.width as i32 - ww - margin, wa.position.y + wa.size.height as i32 - hh - margin));
            }
            let _ = w.show();
        }
    });
}

/// Opens an editor for `files`. Needs FFmpeg for video and audio: without it the install dialog is shown first
/// and the editor opens when it has been installed.
pub fn open_editor(app: &AppHandle, files: Vec<PathBuf>, tool: &str) {
    if files.is_empty() {
        return;
    }
    let kind = formats::common_kind(&files);
    if crate::queue::needs_ffmpeg(&files, None) && state::tools(app).is_none() {
        shared(app).pending.lock().map(|mut p| p.push(Pending::Edit { files, tool: tool.to_string() })).ok();
        open_ffmpeg_dialog(app);
        return;
    }
    let n = shared(app).editor_seq.fetch_add(1, Ordering::SeqCst);
    let label = format!("editor-{n}");
    let session = Session {
        files: files.clone(),
        tool: tool.to_string(),
        kind,
        image: None,
        temp: Vec::new(),
        stop: Arc::new(AtomicBool::new(false)),
        pids: Arc::new(AtomicU32::new(0)),
    };
    if let Ok(mut s) = shared(app).sessions.lock() {
        s.insert(label.clone(), session);
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        let title = files.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Formora".into());
        // Several files get the small "batch" dialog, one file the full editor.
        let r = if files.len() > 1 {
            normal_window(&app2, &label, "editor", "Formora", (460.0, 420.0), (420.0, 360.0))
        } else {
            normal_window(&app2, &label, "editor", &format!("{title} - Formora"), (1100.0, 720.0), (860.0, 560.0))
        };
        if r.is_err() {
            if let Ok(mut s) = shared(&app2).sessions.lock() {
                s.remove(&label);
            }
        }
    });
}

/// Called when a window is destroyed: frees what an editor kept (thumbnails, proxy) and stops its background work.
pub fn window_destroyed(app: &AppHandle, label: &str) {
    let s = shared(app);
    if label.starts_with("editor") {
        let session = s.sessions.lock().ok().and_then(|mut m| m.remove(label));
        if let Some(sess) = session {
            sess.stop.store(true, Ordering::SeqCst);
            let pid = sess.pids.load(Ordering::SeqCst);
            if pid != 0 {
                crate::ffmpeg::kill_pid(pid);
            }
            for t in sess.temp {
                let _ = std::fs::remove_file(&t);
                let _ = std::fs::remove_dir_all(&t);
            }
        }
    }
    if label == "ffmpeg" {
        // A dialog closed without installing drops the waiting work.
        let downloading = s.download.lock().map(|d| d.phase == "downloading" || d.phase == "verifying" || d.phase == "extracting").unwrap_or(false);
        if !downloading {
            s.pending.lock().map(|mut p| p.clear()).ok();
        }
    }
    // Oneshot runs end with their last window (and a finished queue).
    if s.oneshot.load(Ordering::SeqCst) && app.webview_windows().is_empty() && !s.queue.busy() {
        app.exit(0);
        return;
    }
    trim_memory_later(app);
}

/// Back in the tray: give the pages the windows used back to the system, so the idle process stays small.
/// (The allocator keeps freed memory in the working set otherwise.) Only the working set shrinks; nothing is lost.
pub fn trim_memory_later(app: &AppHandle) {
    #[cfg(windows)]
    {
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            // A hidden menu window kept ready does not count: only visible work keeps the pages in use.
            if app.webview_windows().keys().all(|l| l == "menu") {
                // SAFETY: documented call; -1 means "trim to the minimum".
                unsafe {
                    windows_sys::Win32::System::Threading::SetProcessWorkingSetSize(windows_sys::Win32::System::Threading::GetCurrentProcess(), usize::MAX, usize::MAX);
                }
            }
        });
    }
    #[cfg(not(windows))]
    let _ = app;
}
