//! What the editor windows ask Rust for: the picture (decoded once, edited at full resolution), and the video
//! (probe, exact frame times, a preview proxy for formats the WebView cannot play, thumbnails, the sound wave).

use crate::ffmpeg::{self, FrameIndex, Probe};
use crate::imaging::{self, PhotoSpec, Quality};
use crate::state::{self, shared};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

pub fn session_path(app: &AppHandle, label: &str) -> Result<PathBuf, String> {
    let s = shared(app);
    let g = s.sessions.lock().map_err(|e| e.to_string())?;
    g.get(label).and_then(|x| x.files.first().cloned()).ok_or_else(|| "no such editor".to_string())
}

// ───────────────────────────── pictures ─────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoInfo {
    pub width: u32,
    pub height: u32,
    pub name: String,
    pub path: String,
    pub ext: String,
    pub size: u64,
    pub has_alpha: bool,
}

/// Decodes the original (with EXIF orientation) and keeps it for the window.
pub fn photo_load(app: &AppHandle, label: &str) -> Result<PhotoInfo, String> {
    let path = session_path(app, label)?;
    let img = if imaging::natively_readable(&path) {
        imaging::load_oriented(&path)?
    } else {
        let tools = state::tools(app).ok_or("FFmpeg is not installed")?;
        let png = std::env::temp_dir().join(format!("formora-{}-{label}-open.png", std::process::id()));
        let step = ffmpeg::Step { args: ffmpeg::image_args(&path, &png, "png"), secs: 1.0 };
        ffmpeg::run_step(&tools, &step, &std::sync::atomic::AtomicBool::new(false), &std::sync::atomic::AtomicU32::new(0), &mut |_| {}).map_err(|e| e.message())?;
        let r = imaging::load_oriented(&png);
        let _ = std::fs::remove_file(&png);
        r?
    };
    let info = PhotoInfo {
        width: img.width(),
        height: img.height(),
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        ext: crate::formats::canon_ext(&path),
        size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        has_alpha: img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] < 255),
    };
    if let Ok(mut g) = shared(app).sessions.lock() {
        if let Some(s) = g.get_mut(label) {
            s.image = Some(Arc::new(img));
        }
    }
    Ok(info)
}

fn session_image(app: &AppHandle, label: &str) -> Result<Arc<image::DynamicImage>, String> {
    shared(app).sessions.lock().map_err(|e| e.to_string())?.get(label).and_then(|s| s.image.clone()).ok_or_else(|| "the picture is not loaded".to_string())
}

pub fn photo_preview(app: &AppHandle, label: &str, max_side: u32) -> Result<Vec<u8>, String> {
    let img = session_image(app, label)?;
    imaging::preview(&img, max_side.clamp(256, 4096)).map(|(b, _, _)| b)
}

/// Size in bytes of the picture as it would be saved now (the real encode, so the number is exact).
pub fn photo_estimate(app: &AppHandle, label: &str, spec: &PhotoSpec) -> Result<u64, String> {
    if spec.format == "avif" {
        return Ok(0);
    }
    let img = session_image(app, label)?;
    let edited = imaging::apply_edits(&img, spec);
    let c = state::cfg(app);
    let q = Quality { jpg: spec.quality.unwrap_or(c.jpg_quality), webp: spec.quality.unwrap_or(c.webp_quality) };
    imaging::encode(&edited, &spec.format, q).map(|b| b.len() as u64)
}

// ───────────────────────────── video and audio ─────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    pub probe: Probe,
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Presentation time of every video frame and of the key frames, in media time (file time minus the file start).
    pub frames: Vec<f64>,
    pub keys: Vec<f64>,
    pub variable: bool,
    /// The WebView can play the file itself; otherwise a proxy is made for the preview.
    pub playable: bool,
    pub fast_ok: bool,
}

/// Can the embedded `<video>` play this file (container and codecs)?
pub fn webview_can_play(p: &Probe) -> bool {
    let container = p.format_name.split(',').map(str::trim).any(|f| matches!(f, "mov" | "mp4" | "webm" | "mp3" | "ogg" | "flac" | "wav" | "m4a"));
    let video_ok = p.video.as_ref().is_none_or(|v| matches!(v.codec.as_str(), "h264" | "vp8" | "vp9" | "av1") && (v.pix_fmt.is_empty() || matches!(v.pix_fmt.as_str(), "yuv420p" | "yuvj420p")));
    let audio_ok = p.audio.as_ref().is_none_or(|a| matches!(a.codec.as_str(), "aac" | "mp3" | "opus" | "vorbis" | "flac") || a.codec.starts_with("pcm_"));
    container && video_ok && audio_ok
}

pub fn media_open(app: &AppHandle, label: &str) -> Result<MediaInfo, String> {
    let path = session_path(app, label)?;
    let tools = state::tools(app).ok_or("FFmpeg is not installed")?;
    let probe = ffmpeg::probe(&tools, &path)?;
    let (frames, keys, variable) = if probe.video.is_some() {
        let idx: FrameIndex = ffmpeg::frame_index(&tools, &path)?;
        let t0 = probe.start_time;
        let variable = idx.is_variable();
        (idx.times.iter().map(|t| t - t0).collect(), idx.keys.iter().map(|t| t - t0).collect(), variable)
    } else {
        (Vec::new(), Vec::new(), false)
    };
    allow_asset(app, &path);
    Ok(MediaInfo {
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        playable: webview_can_play(&probe),
        fast_ok: ffmpeg::fast_cut_available(&probe),
        frames,
        keys,
        variable,
        probe,
    })
}

/// Lets the page load a file through the asset protocol.
pub fn allow_asset(app: &AppHandle, path: &Path) {
    use tauri::Manager;
    let scope = app.asset_protocol_scope();
    if path.is_dir() {
        let _ = scope.allow_directory(path, true);
    } else {
        let _ = scope.allow_file(path);
    }
}

fn session_flags(app: &AppHandle, label: &str) -> Option<(Arc<std::sync::atomic::AtomicBool>, Arc<std::sync::atomic::AtomicU32>)> {
    shared(app).sessions.lock().ok()?.get(label).map(|s| (s.stop.clone(), s.pids.clone()))
}

fn add_temp(app: &AppHandle, label: &str, p: PathBuf) {
    if let Ok(mut g) = shared(app).sessions.lock() {
        if let Some(s) = g.get_mut(label) {
            s.temp.push(p);
        }
    }
}

/// Makes a small H.264 copy for the preview of files the WebView cannot play. Saving never uses it.
pub fn media_proxy(app: &AppHandle, label: &str) {
    let (app, label) = (app.clone(), label.to_string());
    std::thread::spawn(move || {
        let result = (|| -> Result<PathBuf, String> {
            let path = session_path(&app, &label)?;
            let tools = state::tools(&app).ok_or("FFmpeg is not installed")?;
            let probe = ffmpeg::probe(&tools, &path)?;
            let (stop, pids) = session_flags(&app, &label).ok_or("closed")?;
            let out = std::env::temp_dir().join(format!("formora-{}-{label}-proxy.mp4", std::process::id()));
            add_temp(&app, &label, out.clone());
            let mut a: Vec<String> = ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats", "-i"].iter().map(|s| s.to_string()).collect();
            a.push(path.to_string_lossy().into_owned());
            if probe.video.is_some() {
                a.extend(["-map", "0:v:0", "-map", "0:a:0?", "-vf", "scale=-2:'min(720,ih)',format=yuv420p", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "27", "-g", "6", "-fps_mode", "passthrough"].map(String::from));
            } else {
                a.extend(["-vn", "-map", "0:a:0"].map(String::from));
            }
            a.extend(["-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", "-f", "mp4"].map(String::from));
            a.push(out.to_string_lossy().into_owned());
            let step = ffmpeg::Step { args: a, secs: probe.duration };
            let app2 = app.clone();
            let l2 = label.clone();
            ffmpeg::run_step(&tools, &step, &stop, &pids, &mut |p| {
                let _ = app2.emit_to(l2.as_str(), "proxy:progress", p);
            })
            .map_err(|e| e.message())?;
            allow_asset(&app, &out);
            Ok(out)
        })();
        match result {
            Ok(p) => {
                let _ = app.emit_to(label.as_str(), "proxy:done", p.to_string_lossy().into_owned());
            }
            Err(e) => {
                let _ = app.emit_to(label.as_str(), "proxy:failed", e);
            }
        }
    });
}

/// One small picture per position along the timeline, made in the background and announced one by one.
pub fn media_thumbs(app: &AppHandle, label: &str, count: u32) {
    let (app, label) = (app.clone(), label.to_string());
    std::thread::spawn(move || {
        let Ok(path) = session_path(&app, &label) else { return };
        let Some(tools) = state::tools(&app) else { return };
        let Ok(probe) = ffmpeg::probe(&tools, &path) else { return };
        if probe.video.is_none() || probe.duration <= 0.0 {
            return;
        }
        let Some((stop, _)) = session_flags(&app, &label) else { return };
        let pids = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("formora-{}-{label}-thumbs", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        add_temp(&app, &label, dir.clone());
        allow_asset(&app, &dir);
        let count = count.clamp(4, 80);
        for i in 0..count {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let t = (i as f64 + 0.5) * probe.duration / count as f64;
            let out = dir.join(format!("t{i}.jpg"));
            let args: Vec<String> = ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-ss", &ffmpeg::secs(t), "-i", &path.to_string_lossy(), "-frames:v", "1", "-vf", "scale=-2:72", "-q:v", "6", &out.to_string_lossy()].iter().map(|s| s.to_string()).collect();
            let step = ffmpeg::Step { args, secs: 1.0 };
            if ffmpeg::run_step(&tools, &step, &stop, &pids, &mut |_| {}).is_ok() {
                let _ = app.emit_to(label.as_str(), "thumb", serde_json::json!({ "i": i, "count": count, "path": out.to_string_lossy() }));
            }
        }
    });
}

/// Loudness per 40 ms (25 values a second), 0..255, for the waveform under the timeline.
pub fn media_wave(app: &AppHandle, label: &str) {
    let (app, label) = (app.clone(), label.to_string());
    std::thread::spawn(move || {
        let Ok(path) = session_path(&app, &label) else { return };
        let Some(tools) = state::tools(&app) else { return };
        let Some((stop, _)) = session_flags(&app, &label) else { return };
        let pids = std::sync::atomic::AtomicU32::new(0);
        let mut child = match ffmpeg::command(&tools.ffmpeg)
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-i"])
            .arg(&path)
            .args(["-vn", "-map", "0:a:0", "-ac", "1", "-ar", "4000", "-f", "s16le", "-"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return,
        };
        pids.store(child.id(), Ordering::SeqCst);
        let mut out = child.stdout.take().unwrap();
        let mut peaks: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 8192];
        let mut tick_max = 0i32;
        let mut tick_n = 0usize;
        let mut carry: Option<u8> = None;
        while !stop.load(Ordering::SeqCst) {
            let n = match out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let mut bytes: Vec<u8> = Vec::with_capacity(n + 1);
            if let Some(c) = carry.take() {
                bytes.push(c);
            }
            bytes.extend_from_slice(&buf[..n]);
            if bytes.len() % 2 == 1 {
                carry = bytes.pop();
            }
            for pair in bytes.chunks_exact(2) {
                let v = i16::from_le_bytes([pair[0], pair[1]]) as i32;
                tick_max = tick_max.max(v.abs());
                tick_n += 1;
                if tick_n == 160 {
                    // 4000 Hz / 160 = 25 values a second
                    peaks.push(((tick_max as f64 / 32768.0).sqrt() * 255.0).min(255.0) as u8);
                    tick_max = 0;
                    tick_n = 0;
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        pids.store(0, Ordering::SeqCst);
        if !stop.load(Ordering::SeqCst) && !peaks.is_empty() {
            let _ = app.emit_to(label.as_str(), "wave", serde_json::json!({ "rate": 25, "peaks": peaks }));
        }
    });
}
