//! Commands the pages call (`invoke`), and the actions behind the menu, the panel and the command line.

use crate::config::{self, Config};
use crate::editor;
use crate::ffmpeg::{self, MediaSpec};
use crate::formats::{self, Kind};
use crate::imaging::PhotoSpec;
use crate::menu::{self, Lists, MenuInit};
use crate::queue::{self, JobKind, JobView, NewJob};
use crate::selfupdate::{self, Phase, Release, Route, UpdateError};
use crate::state::{self, shared, Pending, REPO, SUPPORT_URL, TOOL_ID};
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(not(windows))]
use std::process::Stdio;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn paths(files: &[String]) -> Vec<PathBuf> {
    files.iter().map(PathBuf::from).collect()
}

// ───────────────────────────── actions ─────────────────────────────

/// Converts `files` to `target`. Asks to install FFmpeg first when the job needs it and it is missing.
pub fn do_convert(app: &AppHandle, files: Vec<PathBuf>, target: &str) {
    let files = menu::only_files(&files);
    if files.is_empty() || !formats::targets_for(&files).contains(&target) {
        return;
    }
    if queue::needs_ffmpeg(&files, Some(target)) && state::tools(app).is_none() {
        if let Ok(mut p) = shared(app).pending.lock() {
            p.push(Pending::Convert { files, target: target.to_string() });
        }
        crate::windows::open_ffmpeg_dialog(app);
        return;
    }
    if target == "audio" {
        // "Extract audio": the output container depends on the codec of the first audio track, so look at each file first.
        let app2 = app.clone();
        std::thread::spawn(move || extract_audio(&app2, files));
        return;
    }
    let jobs = files.into_iter().map(|src| NewJob { kind: JobKind::Convert { src, target: target.to_string() }, dst: None }).collect();
    queue::enqueue(app, jobs);
}

/// Queues one copy job per video that has sound, named after the codec of its first audio track.
fn extract_audio(app: &AppHandle, files: Vec<PathBuf>) {
    let Some(tools) = state::tools(app) else { return };
    let mut jobs = Vec::new();
    let mut silent = false;
    for src in files {
        match crate::ffmpeg::probe(&tools, &src) {
            Ok(p) => match p.audio {
                Some(a) => jobs.push(NewJob { kind: JobKind::Convert { src, target: crate::ffmpeg::extract_ext(&a.codec).to_string() }, dst: None }),
                None => silent = true,
            },
            Err(_) => jobs.push(NewJob { kind: JobKind::Convert { src, target: "mka".into() }, dst: None }),
        }
    }
    if silent {
        crate::notify::simple(app, crate::strings::tr(&state::lang(app), "toast.noaudio"));
    }
    if !jobs.is_empty() {
        queue::enqueue(app, jobs);
    }
}

/// Everything the command line, the single-instance hand-over and the debug command can ask for.
pub fn handle_args(app: &AppHandle, args: &[String], cwd: Option<&str>) {
    let abs = |s: &String| {
        let p = PathBuf::from(s);
        if p.is_absolute() { p } else { cwd.map(|c| Path::new(c).join(&p)).unwrap_or(p) }
    };
    // `--tool <id>` picks the tool `--edit` opens with (default: the first one for the file kind).
    let tool_arg = args.iter().position(|a| a == "--tool").and_then(|p| args.get(p + 1)).cloned();
    #[cfg(any(debug_assertions, feature = "debug-menu"))]
    let to_edit_mode = args.iter().any(|a| a == "--debug-menu-edit");
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--panel" => crate::windows::open_panel(app),
            "--settings" => crate::windows::open_settings(app),
            "--convert" if i + 1 < args.len() => {
                let target = args[i + 1].to_lowercase();
                let files: Vec<PathBuf> = args[i + 2..].iter().take_while(|a| !a.starts_with("--")).map(abs).collect();
                i += 1 + files.len();
                do_convert(app, files, if target == "jpeg" { "jpg" } else { &target });
            }
            "--edit" if i + 1 < args.len() => {
                let files: Vec<PathBuf> = args[i + 1..].iter().take_while(|a| !a.starts_with("--")).map(abs).collect();
                i += files.len();
                let files = menu::only_files(&files);
                let available = formats::edits_for(&files);
                let tool = tool_arg.as_deref().and_then(|w| available.iter().find(|a| **a == w).copied()).or_else(|| available.first().copied()).unwrap_or("crop");
                crate::windows::open_editor(app, files, tool);
            }
            #[cfg(any(debug_assertions, feature = "debug-menu"))]
            "--debug-show-menu" => {
                let files: Vec<PathBuf> = args[i + 1..].iter().take_while(|a| !a.starts_with("--")).map(abs).collect();
                i += files.len();
                debug_show_menu(app, menu::only_files(&files), to_edit_mode);
            }
            _ => {}
        }
        i += 1;
    }
}

/// Test aid: shows the menu at the pointer (or the middle of the screen) for the given files, as if they were being dragged.
#[cfg(any(debug_assertions, feature = "debug-menu"))]
fn debug_show_menu(app: &AppHandle, files: Vec<PathBuf>, edit_mode: bool) {
    let (x, y) = app
        .cursor_position()
        .map(|p| (p.x as i32, p.y as i32))
        .unwrap_or_else(|_| app.primary_monitor().ok().flatten().map(|m| (m.position().x + m.size().width as i32 / 2, m.position().y + m.size().height as i32 / 2)).unwrap_or((800, 500)));
    let app2 = app.clone();
    std::thread::spawn(move || {
        menu::show(&app2, x, y, std::time::Instant::now(), files);
        if edit_mode {
            std::thread::sleep(std::time::Duration::from_millis(700));
            let _ = tauri::Emitter::emit_to(&app2, "menu", "menu:mode", ());
        }
        std::thread::sleep(std::time::Duration::from_secs(45));
        menu::close(&app2);
    });
}

// ───────────────────────────── state ─────────────────────────────

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    pub found: bool,
    pub version: String,
    pub path: String,
    pub download_mb: u64,
}

fn ffmpeg_status(app: &AppHandle) -> FfmpegStatus {
    let t = state::tools(app);
    FfmpegStatus {
        found: t.is_some(),
        version: t.as_ref().map(|t| t.version.clone()).unwrap_or_default(),
        path: t.as_ref().map(|t| t.ffmpeg.to_string_lossy().into_owned()).unwrap_or_default(),
        download_mb: ffmpeg::download_for_platform().size / 1_048_576,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitData {
    config: Config,
    language: String,
    version: &'static str,
    data_dir: String,
    platform: &'static str,
    sandboxed: bool,
    ffmpeg: FfmpegStatus,
    autostart_actual: bool,
    update: Option<String>,
    repo: &'static str,
    support_url: &'static str,
    build_tag: &'static str,
}

#[tauri::command]
pub fn init_state(app: AppHandle) -> InitData {
    InitData {
        config: state::cfg(&app),
        language: state::lang(&app),
        version: env!("CARGO_PKG_VERSION"),
        data_dir: config::data_dir().to_string_lossy().into_owned(),
        platform: if cfg!(windows) { "windows" } else { "linux" },
        sandboxed: config::sandboxed(),
        ffmpeg: ffmpeg_status(&app),
        autostart_actual: crate::autostart::is_set(),
        update: shared(&app).update_tag.lock().ok().and_then(|g| g.clone()),
        repo: REPO,
        support_url: SUPPORT_URL,
        build_tag: ffmpeg::BUILD_TAG,
    }
}

/// Stores the settings from the settings window and applies what can change without a restart.
#[tauri::command]
pub fn save_config(app: AppHandle, config: Config) -> Config {
    let mut c = config;
    c.sanitize();
    let old = state::cfg(&app);
    if c.language.is_none() {
        c.language = old.language.clone().or(Some("en".into()));
    }
    let _ = config::save(&c);
    if let Ok(mut g) = shared(&app).cfg.write() {
        *g = c.clone();
    }
    if c.autostart != old.autostart {
        crate::autostart::set(c.autostart);
    }
    if c.trigger != old.trigger {
        menu::set_trigger(&c.trigger);
    }
    if c.language != old.language {
        crate::tray::refresh(&app);
    }
    if c.ffmpeg_path != old.ffmpeg_path {
        state::refresh_tools(&app);
    }
    if c.menu_prewarm != old.menu_prewarm {
        if c.menu_prewarm {
            menu::prewarm(&app);
        } else if !menu::is_visible(&app) {
            if let Some(w) = app.get_webview_window("menu") {
                let _ = w.destroy();
            }
        }
    }
    let _ = app.emit("config:changed", c.clone());
    c
}

// ───────────────────────────── menu and panel ─────────────────────────────

#[tauri::command]
pub fn menu_ready(app: AppHandle) -> MenuInit {
    menu::init_payload(&app)
}

/// The ring has been drawn and painted. With the test feature this logs how long the menu took from the trigger
/// to the first painted frame (`<data>/menu-timing.log`); otherwise it does nothing.
#[tauri::command]
pub fn menu_painted(app: AppHandle) {
    #[cfg(any(debug_assertions, feature = "debug-menu"))]
    {
        let s = shared(&app);
        let m = s.menu.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t0) = m.triggered_at {
            let line = format!("show_ms={} painted_ms={} prewarm={}\n", m.shown_ms.unwrap_or(0), t0.elapsed().as_millis(), state::cfg(&app).menu_prewarm);
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(config::data_dir().join("menu-timing.log")) {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
    #[cfg(not(any(debug_assertions, feature = "debug-menu")))]
    let _ = app;
}

#[tauri::command]
pub fn menu_close(app: AppHandle) {
    menu::close(&app);
}

#[tauri::command]
pub fn lists(files: Vec<String>) -> Lists {
    menu::lists_for(&menu::only_files(&paths(&files)))
}

/// A segment was chosen in the menu or the panel: `kind` is `convert` or `edit`, `id` the format or the edit action.
#[tauri::command]
pub fn run_action(app: AppHandle, kind: String, id: String, files: Vec<String>) {
    let files = paths(&files);
    if menu::is_visible(&app) {
        menu::close(&app);
    }
    match kind.as_str() {
        "convert" => do_convert(&app, files, &id),
        "edit" => {
            let files = menu::only_files(&files);
            if formats::edits_for(&files).contains(&id.as_str()) {
                crate::windows::open_editor(&app, files, &id);
            }
        }
        _ => {}
    }
}

#[tauri::command(async)]
pub fn pick_files(app: AppHandle) -> Vec<String> {
    let all: Vec<&str> = formats::IMAGE_EXT.iter().chain(formats::VIDEO_EXT).chain(formats::AUDIO_EXT).copied().collect();
    app.dialog().file().add_filter("Media", &all).blocking_pick_files().map(|v| v.into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

#[tauri::command(async)]
pub fn pick_save(app: AppHandle, name: String, ext: String) -> Option<String> {
    app.dialog().file().set_file_name(name).add_filter(ext.to_uppercase(), &[ext.as_str()]).blocking_save_file().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command(async)]
pub fn pick_ffmpeg(app: AppHandle) -> Option<String> {
    app.dialog().file().blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned())
}

// ───────────────────────────── queue ─────────────────────────────

#[tauri::command]
pub fn queue_snapshot(app: AppHandle) -> Vec<JobView> {
    shared(&app).queue.snapshot()
}

#[tauri::command]
pub fn cancel_job(app: AppHandle, id: u64) {
    shared(&app).queue.cancel(id);
}

#[tauri::command]
pub fn reveal(path: String) {
    crate::notify::reveal(Path::new(&path));
}

// ───────────────────────────── FFmpeg ─────────────────────────────

#[tauri::command]
pub fn ffmpeg_info(app: AppHandle) -> FfmpegStatus {
    ffmpeg_status(&app)
}

/// Looks for FFmpeg again (after the path in the settings changed or a copy was placed by hand).
#[tauri::command]
pub fn ffmpeg_check(app: AppHandle, path: Option<String>) -> FfmpegStatus {
    if let Some(p) = path {
        let found = ffmpeg::locate(&p, &config::data_dir());
        return FfmpegStatus {
            found: found.is_some(),
            version: found.as_ref().map(|t| t.version.clone()).unwrap_or_default(),
            path: found.map(|t| t.ffmpeg.to_string_lossy().into_owned()).unwrap_or_default(),
            download_mb: ffmpeg::download_for_platform().size / 1_048_576,
        };
    }
    state::refresh_tools(&app);
    ffmpeg_status(&app)
}

#[tauri::command]
pub fn ffmpeg_download(app: AppHandle) {
    crate::ffmpeg_dl::start(&app);
}

#[tauri::command]
pub fn ffmpeg_download_state(app: AppHandle) -> state::Download {
    shared(&app).download.lock().map(|d| d.clone()).unwrap_or_default()
}

// ───────────────────────────── windows ─────────────────────────────

#[tauri::command]
pub fn close_window(app: AppHandle, label: String) {
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.destroy();
    }
}

#[tauri::command]
pub fn open_settings(app: AppHandle) {
    crate::windows::open_settings(&app);
}

#[tauri::command]
pub fn exit_app(app: AppHandle) {
    shared(&app).queue.cancel_all();
    app.exit(0);
}

// ───────────────────────────── editors ─────────────────────────────

#[derive(Serialize)]
pub struct SessionInfo {
    pub files: Vec<menu::FileInfo>,
    pub tool: String,
    pub kind: Option<Kind>,
}

#[tauri::command]
pub fn editor_init(app: AppHandle, label: String) -> Result<SessionInfo, String> {
    let s = shared(&app);
    let g = s.sessions.lock().map_err(|e| e.to_string())?;
    let sess = g.get(&label).ok_or("no such editor")?;
    let l = menu::lists_for(&sess.files);
    Ok(SessionInfo { files: l.files, tool: sess.tool.clone(), kind: sess.kind })
}

#[tauri::command(async)]
pub fn photo_open(app: AppHandle, label: String) -> Result<editor::PhotoInfo, String> {
    editor::photo_load(&app, &label)
}

#[tauri::command(async)]
pub fn photo_preview(app: AppHandle, label: String, max_side: u32) -> Result<tauri::ipc::Response, String> {
    editor::photo_preview(&app, &label, max_side).map(tauri::ipc::Response::new)
}

#[tauri::command(async)]
pub fn photo_estimate(app: AppHandle, label: String, spec: PhotoSpec) -> Result<u64, String> {
    editor::photo_estimate(&app, &label, &spec)
}

#[tauri::command(async)]
pub fn media_open(app: AppHandle, label: String) -> Result<editor::MediaInfo, String> {
    editor::media_open(&app, &label)
}

#[tauri::command]
pub fn media_proxy(app: AppHandle, label: String) {
    editor::media_proxy(&app, &label);
}

#[tauri::command]
pub fn media_thumbs(app: AppHandle, label: String, count: u32) {
    editor::media_thumbs(&app, &label, count);
}

#[tauri::command]
pub fn media_wave(app: AppHandle, label: String) {
    editor::media_wave(&app, &label);
}

/// Saves a picture edit: next to the source as `name_edit.ext`, or to `dest` ("Save as").
#[tauri::command(async)]
pub fn photo_save(app: AppHandle, label: String, spec: PhotoSpec, dest: Option<String>) -> Result<String, String> {
    let src = editor::session_path(&app, &label)?;
    let dst = dest.map(PathBuf::from);
    if dst.as_deref() == Some(src.as_path()) {
        return Err("the original is never overwritten".into());
    }
    let image = shared(&app).sessions.lock().map_err(|e| e.to_string())?.get(&label).and_then(|s| s.image.clone());
    let out = queue::enqueue(&app, vec![NewJob { kind: JobKind::Photo { src, spec, image }, dst }]);
    Ok(out.first().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}

#[tauri::command(async)]
pub fn media_save(app: AppHandle, label: String, spec: MediaSpec, dest: Option<String>) -> Result<String, String> {
    let src = editor::session_path(&app, &label)?;
    let dst = dest.map(PathBuf::from);
    if dst.as_deref() == Some(src.as_path()) {
        return Err("the original is never overwritten".into());
    }
    let out = queue::enqueue(&app, vec![NewJob { kind: JobKind::Media { src, spec }, dst }]);
    Ok(out.first().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchParams {
    /// `resize` or `compress`.
    pub op: String,
    pub percent: Option<f32>,
    pub quality: Option<u8>,
    pub max_height: Option<u32>,
    pub crf: Option<u8>,
}

/// Several files at once: Resize (percent) and Compress (quality / CRF), saved as `name_edit.ext`.
#[tauri::command(async)]
pub fn batch_run(app: AppHandle, files: Vec<String>, params: BatchParams) -> Result<usize, String> {
    let files = menu::only_files(&paths(&files));
    if files.is_empty() {
        return Err("no files".into());
    }
    let kind = formats::common_kind(&files).ok_or("the files are of different kinds")?;
    if queue::needs_ffmpeg(&files, None) && state::tools(&app).is_none() {
        shared(&app).pending.lock().map(|mut p| p.push(Pending::Edit { files, tool: params.op.clone() })).ok();
        crate::windows::open_ffmpeg_dialog(&app);
        return Ok(0);
    }
    let jobs: Vec<NewJob> = files
        .into_iter()
        .filter_map(|src| {
            let ext = formats::canon_ext(&src);
            match kind {
                Kind::Image => {
                    // jpg and webp stay as they are, png stays png; formats nobody wants to write become png or jpg
                    let format = match ext.as_str() {
                        "jpg" | "webp" | "png" | "bmp" | "tiff" => ext.clone(),
                        _ => "png".to_string(),
                    };
                    let spec = PhotoSpec {
                        format,
                        scale_pct: if params.op == "resize" { params.percent } else { None },
                        quality: if params.op == "compress" { params.quality } else { None },
                        ..Default::default()
                    };
                    Some(NewJob { kind: JobKind::Photo { src, spec, image: None }, dst: None })
                }
                Kind::Video => {
                    let spec = MediaSpec {
                        format: "mp4".into(),
                        crf: Some(params.crf.unwrap_or(28)),
                        max_height: params.max_height,
                        ..Default::default()
                    };
                    Some(NewJob { kind: JobKind::Media { src, spec }, dst: None })
                }
                Kind::Audio => None,
            }
        })
        .collect();
    let n = jobs.len();
    queue::enqueue(&app, jobs);
    Ok(n)
}

// ───────────────────────────── updates (NIMVORO contract) ─────────────────────────────

/// Folder that holds `launcher.json`: `%APPDATA%\NIMVORO` on Windows, `~/.config/NIMVORO` on Linux.
#[cfg(windows)]
fn nimvoro_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("NIMVORO"))
}

#[cfg(not(windows))]
fn nimvoro_dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("NIMVORO"))
}

/// Path to the launcher (NIMVORO.exe, or the AppImage / binary on Linux), which it records in `launcher.json`.
pub fn launcher_path() -> Option<PathBuf> {
    let text = config::read_text(&nimvoro_dir()?.join("launcher.json"))?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let p = PathBuf::from(v.get("path")?.as_str()?);
    p.exists().then_some(p)
}

#[derive(Serialize, Deserialize)]
pub struct Latest {
    tag: String,
    url: String,
}

/// Release found by the last check, and the progress of a running self-update.
pub struct Upd {
    release: Mutex<Option<Release>>,
    phase: selfupdate::Shared,
}

impl Default for Upd {
    fn default() -> Self {
        Self { release: Mutex::new(None), phase: std::sync::Arc::new(Mutex::new(Phase::Idle)) }
    }
}

/// Latest release tag of the repo through curl without the GitHub API, or None when the check failed.
#[tauri::command(async)]
pub fn check_update(app: AppHandle) -> Option<Latest> {
    do_check(&app)
}

/// The check itself, also used by the startup check. A newer tag is remembered for the tray menu.
pub fn do_check(app: &AppHandle) -> Option<Latest> {
    let upd = app.state::<Upd>();
    let r = selfupdate::fetch_latest(TOOL_ID, REPO)?;
    let latest = Latest { tag: r.tag.clone(), url: r.html_url.clone() };
    *upd.release.lock().ok()? = Some(r);
    if config::is_newer(&latest.tag, env!("CARGO_PKG_VERSION")) {
        if let Ok(mut g) = shared(app).update_tag.lock() {
            *g = Some(latest.tag.clone());
        }
    }
    Some(latest)
}

/// Starts the update. Returns `"launcher"` (handed to `<launcher> --update <id>`, the app should exit),
/// `"self"` (the app updates itself in the background: poll `update_phase`) or `"page"` (the release page was opened).
#[tauri::command]
pub fn apply_update(upd: State<Upd>) -> &'static str {
    let busy = !matches!(upd.phase.lock().map(|p| p.clone()), Ok(Phase::Idle | Phase::Failed(_)) | Err(_));
    if busy {
        return "self";
    }
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from));
    let writable = dir.as_deref().is_some_and(selfupdate::dir_writable);
    match selfupdate::choose_route(launcher_path(), writable) {
        Route::Launcher(exe) => {
            if Command::new(&exe).args(["--update", TOOL_ID]).spawn().is_ok() {
                return "launcher";
            }
        }
        Route::SelfUpdate => {
            let release = upd.release.lock().ok().and_then(|g| g.clone());
            if let (Some(r), true) = (release, config::valid_repo(REPO)) {
                selfupdate::set_phase(&upd.phase, Phase::Downloading { done: 0, total: 0 });
                selfupdate::run(TOOL_ID, REPO.to_string(), r, upd.phase.clone(), selfupdate::Restart::default());
                return "self";
            }
        }
        Route::OpenPage => {}
    }
    open_in_browser(&format!("https://github.com/{REPO}/releases/latest"));
    "page"
}

/// Progress of the self-update for the UI: `{ phase, done, total, error }`.
#[tauri::command]
pub fn update_phase(upd: State<Upd>) -> serde_json::Value {
    let p = upd.phase.lock().map(|p| p.clone()).unwrap_or(Phase::Idle);
    let (name, done, total, error) = match p {
        Phase::Idle => ("idle", 0, 0, None),
        Phase::Downloading { done, total } => ("downloading", done, total, None),
        Phase::Verifying => ("verifying", 0, 0, None),
        Phase::Installing => ("installing", 0, 0, None),
        Phase::Restarting => ("restarting", 0, 0, None),
        Phase::Failed(e) => ("failed", 0, 0, Some(error_code(e))),
    };
    serde_json::json!({ "phase": name, "done": done, "total": total, "error": error })
}

fn error_code(e: UpdateError) -> &'static str {
    match e {
        UpdateError::Download => "download",
        UpdateError::BadDigest => "digest",
        UpdateError::NoDigest => "nodigest",
        UpdateError::NoAsset | UpdateError::Extract | UpdateError::BadPackage => "package",
        UpdateError::SwapFailed => "install",
        UpdateError::Restart => "restart",
        UpdateError::SaveFailed => "save",
    }
}

#[cfg(windows)]
fn open_in_browser(url: &str) {
    let _ = Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).creation_flags(CREATE_NO_WINDOW).spawn();
}

/// Linux: the default browser through xdg-open (callers already restrict the URL).
#[cfg(not(windows))]
fn open_in_browser(url: &str) {
    let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Only a few known links are opened.
#[tauri::command]
pub fn open_url(url: String) {
    const ALLOWED: &[&str] = &["https://github.com/", "https://donatello.to/MicsGame", "https://ffmpeg.org/", "https://lucide.dev/"];
    if ALLOWED.iter().any(|a| url.starts_with(a)) {
        open_in_browser(&url);
    }
}
