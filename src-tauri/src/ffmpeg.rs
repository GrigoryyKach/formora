//! FFmpeg: finding it, reading `ffprobe` output, building command lines and running them.
//!
//! The functions that build arguments and parse output are pure and covered by `tests/logic.rs`;
//! `tests/media.rs` runs real encodes when `ffmpeg` is on PATH.
//!
//! Time convention. All times that cross the Rust/JS border are "media time": seconds since the start of
//! the file (`format.start_time`), which is also what `ffmpeg -ss` before `-i` counts from. A file whose first
//! frame sits at 1.4 s (MPEG-TS) therefore has its first frame at media time 0.0 + (stream start - format start).

use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ───────────────────────────── pinned download ─────────────────────────────

/// FFmpeg build offered for download when none is installed (BtbN/FFmpeg-Builds, GPL, pinned by date).
/// The digest is the SHA-256 GitHub shows for the asset.
pub struct Download {
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub archive: &'static str,
}

pub const BUILD_TAG: &str = "autobuild-2026-12-12-12-49";

/// The "shared" flavour of the same GPL build: `ffmpeg` and `ffprobe` share their libraries instead of each carrying
/// a copy, so the install is about half the size. Same codecs and options.
pub const WIN64: Download = Download {
    url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-12-12-12-49/ffmpeg-N-129927-g09108af8f4-win64-gpl-shared.zip",
    sha256: "e58c1eeefd7bdcdf04494b64dbc48a8a60a6e643fbc916500b7d4d1ab5b19fbf",
    size: 92_616_001,
    archive: "ffmpeg-win64-shared.zip",
};

pub const LINUX64: Download = Download {
    url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-12-12-12-49/ffmpeg-N-129927-g09108af8f4-linux64-gpl-shared.tar.xz",
    sha256: "46959c8751ea47b7e6855996c48f8dcc7dfb9edc8050612974603c12258ce3aa",
    size: 55_097_220,
    archive: "ffmpeg-linux64-shared.tar.xz",
};

/// Written next to our own copy; a copy without it is an older (static) install and is removed.
pub const INSTALL_MARK: &str = "formora-install.txt";

pub fn install_mark() -> String {
    format!("{BUILD_TAG} shared")
}

/// Removes an older copy of ours in `<data_dir>/ffmpeg` (the static build of 1.0.0) so that the next need asks
/// for the new one. Only our own folder is touched, never the PATH or a configured copy.
pub fn drop_outdated_own_copy(data_dir: &Path) -> bool {
    let own = data_dir.join("ffmpeg");
    if !own.is_dir() {
        return false;
    }
    let current = std::fs::read_to_string(own.join(INSTALL_MARK)).map(|s| s.trim() == install_mark()).unwrap_or(false);
    if current {
        return false;
    }
    std::fs::remove_dir_all(&own).is_ok()
}

pub fn download_for_platform() -> &'static Download {
    if cfg!(windows) { &WIN64 } else { &LINUX64 }
}

// ───────────────────────────── locating ─────────────────────────────

#[derive(Clone, Debug, Serialize)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub version: String,
}

pub fn exe_name(base: &str) -> String {
    if cfg!(windows) { format!("{base}.exe") } else { base.to_string() }
}

/// Major version from the banner of `ffmpeg -version` (`ffmpeg version 9.0.2-full_build ...`).
/// Git builds (`N-129927-g09108af8f4`) have no release number and count as new enough.
pub fn parse_version(banner: &str) -> Option<(u32, u32)> {
    let line = banner.lines().next()?;
    let rest = line.split("version ").nth(1)?;
    let word = rest.split_whitespace().next()?;
    if word.starts_with("N-") || word.starts_with("git-") {
        return Some((99, 0));
    }
    let word = word.trim_start_matches(['n', 'N']);
    let mut it = word.split(|c: char| !c.is_ascii_digit());
    let major = it.next()?.parse().ok()?;
    let minor = it.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

pub fn version_ok(banner: &str) -> bool {
    parse_version(banner).is_some_and(|(major, _)| major >= 6)
}

pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let exe = exe_name(name);
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&exe)).find(|p| p.is_file())
}

pub fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    // Our own Linux copy keeps its shared libraries in `../lib`.
    #[cfg(not(windows))]
    if let Some(lib) = program.parent().and_then(|b| b.parent()).map(|r| r.join("lib")).filter(|l| l.is_dir()) {
        let old = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
        c.env("LD_LIBRARY_PATH", if old.is_empty() { lib.display().to_string() } else { format!("{}:{old}", lib.display()) });
    }
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn banner_of(ffmpeg: &Path) -> Option<String> {
    let out = command(ffmpeg).arg("-version").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A pair of `ffmpeg` and `ffprobe` next to each other, accepted when the version is at least 6.
fn tools_at(dir: &Path) -> Option<Tools> {
    let ffmpeg = dir.join(exe_name("ffmpeg"));
    let ffprobe = dir.join(exe_name("ffprobe"));
    if !ffmpeg.is_file() || !ffprobe.is_file() {
        return None;
    }
    let banner = banner_of(&ffmpeg)?;
    version_ok(&banner).then(|| Tools { version: banner.lines().next().unwrap_or("").to_string(), ffmpeg, ffprobe })
}

/// Order: the path from the settings, `PATH`, the copy in `<data_dir>/ffmpeg`.
pub fn locate(configured: &str, data_dir: &Path) -> Option<Tools> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        let dir = if p.is_dir() { Some(p) } else { p.parent().map(Path::to_path_buf) };
        if let Some(t) = dir.and_then(|d| tools_at(&d)) {
            return Some(t);
        }
    }
    if let (Some(a), Some(_)) = (find_on_path("ffmpeg"), find_on_path("ffprobe")) {
        if let Some(t) = a.parent().and_then(tools_at) {
            return Some(t);
        }
    }
    let own = data_dir.join("ffmpeg");
    tools_at(&own).or_else(|| tools_at(&own.join("bin")))
}

// ───────────────────────────── probe ─────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub codec: String,
    pub pix_fmt: String,
    /// Stored size.
    pub coded_width: u32,
    pub coded_height: u32,
    /// Size as shown (after the rotation tag is applied).
    pub width: u32,
    pub height: u32,
    pub rotation: i32,
    /// `r_frame_rate`: the lowest rate that represents every timestamp.
    pub fps: f64,
    pub avg_fps: f64,
    /// True when the frame rate is not constant.
    pub vfr: bool,
    /// First frame, in media time.
    pub start: f64,
    pub nb_frames: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub duration: f64,
    /// `format.start_time` in file time; `-ss` is relative to it.
    pub start_time: f64,
    pub format_name: String,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
}

/// `30000/1001` or `29.97` -> number; zero denominators and `0/0` give 0.
pub fn parse_rate(s: &str) -> f64 {
    if let Some((a, b)) = s.split_once('/') {
        let (a, b): (f64, f64) = (a.trim().parse().unwrap_or(0.0), b.trim().parse().unwrap_or(0.0));
        if b == 0.0 { 0.0 } else { a / b }
    } else {
        s.trim().parse().unwrap_or(0.0)
    }
}

fn num(v: &Value) -> f64 {
    match v {
        Value::String(s) => s.trim().parse().unwrap_or(0.0),
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Rotation in degrees (0, 90, 180, 270) from a `rotate` tag or the display matrix side data.
fn rotation_of(stream: &Value) -> i32 {
    let mut r = stream.pointer("/tags/rotate").map(num).unwrap_or(0.0);
    if let Some(list) = stream.get("side_data_list").and_then(Value::as_array) {
        for sd in list {
            if let Some(x) = sd.get("rotation") {
                r = num(x);
            }
        }
    }
    // ffprobe reports the display matrix rotation counter-clockwise; the picture is turned the other way.
    (((-r).round() as i32) % 360 + 360) % 360
}

pub fn parse_probe(json: &str) -> Result<Probe, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let fmt = v.get("format").ok_or("no format")?;
    let mut p = Probe {
        duration: fmt.get("duration").map(num).unwrap_or(0.0),
        start_time: fmt.get("start_time").map(num).unwrap_or(0.0),
        format_name: fmt.get("format_name").and_then(Value::as_str).unwrap_or("").to_string(),
        ..Default::default()
    };
    for s in v.get("streams").and_then(Value::as_array).into_iter().flatten() {
        let codec = s.get("codec_name").and_then(Value::as_str).unwrap_or("").to_string();
        match s.get("codec_type").and_then(Value::as_str) {
            Some("video") if p.video.is_none() => {
                // Cover art in an mp3 is a "video" stream with one frame.
                if s.pointer("/disposition/attached_pic").map(num).unwrap_or(0.0) == 1.0 {
                    continue;
                }
                let (cw, ch) = (num(&s["width"]) as u32, num(&s["height"]) as u32);
                let rotation = rotation_of(s);
                let (w, h) = if rotation == 90 || rotation == 270 { (ch, cw) } else { (cw, ch) };
                let fps = parse_rate(s.get("r_frame_rate").and_then(Value::as_str).unwrap_or(""));
                let avg = parse_rate(s.get("avg_frame_rate").and_then(Value::as_str).unwrap_or(""));
                let vfr = fps > 0.0 && avg > 0.0 && ((fps - avg).abs() / fps) > 0.01;
                let fps_best = if vfr { avg } else if fps > 0.0 { fps } else { avg };
                p.video = Some(VideoInfo {
                    codec,
                    pix_fmt: s.get("pix_fmt").and_then(Value::as_str).unwrap_or("").to_string(),
                    coded_width: cw,
                    coded_height: ch,
                    width: w,
                    height: h,
                    rotation,
                    fps: fps_best,
                    avg_fps: avg,
                    vfr,
                    start: s.get("start_time").map(num).unwrap_or(0.0),
                    nb_frames: s.get("nb_frames").and_then(Value::as_str).and_then(|n| n.parse().ok()),
                });
            }
            Some("audio") if p.audio.is_none() => {
                p.audio = Some(AudioInfo { codec, sample_rate: num(&s["sample_rate"]) as u32, channels: num(&s["channels"]) as u32 });
            }
            _ => {}
        }
    }
    if p.duration <= 0.0 {
        // Some containers report the duration only on the streams.
        p.duration = v.get("streams").and_then(Value::as_array).into_iter().flatten().map(|s| num(&s["duration"])).fold(0.0, f64::max);
    }
    if p.video.is_none() && p.audio.is_none() {
        return Err("no audio or video stream".into());
    }
    Ok(p)
}

pub fn probe(tools: &Tools, path: &Path) -> Result<Probe, String> {
    let out = command(&tools.ffprobe)
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    parse_probe(&String::from_utf8_lossy(&out.stdout))
}

// ───────────────────────────── frames and keyframes ─────────────────────────────

/// Presentation times of all video frames (sorted) and of the key frames among them, in file time.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct FrameIndex {
    pub times: Vec<f64>,
    pub keys: Vec<f64>,
}

/// Parses `ffprobe -show_entries packet=pts_time,flags -of csv=p=0` (`0.033333,K__`). Packets of a video
/// stream carry exactly the presentation times of its frames, and `K` marks key frames.
pub fn parse_packets(csv: &str) -> FrameIndex {
    let mut idx = FrameIndex::default();
    for line in csv.lines() {
        let mut it = line.trim().split(',');
        let (Some(t), flags) = (it.next(), it.next().unwrap_or("")) else { continue };
        let Ok(t) = t.trim().parse::<f64>() else { continue };
        idx.times.push(t);
        if flags.contains('K') {
            idx.keys.push(t);
        }
    }
    let sort = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    };
    sort(&mut idx.times);
    sort(&mut idx.keys);
    idx
}

impl FrameIndex {
    /// True when the gaps between frames are not all the same (variable frame rate). Container metadata cannot be
    /// trusted for this (Matroska reports the nominal rate), so the real frame times decide.
    pub fn is_variable(&self) -> bool {
        if self.times.len() < 3 {
            return false;
        }
        let mut d: Vec<f64> = self.times.windows(2).map(|w| w[1] - w[0]).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = d[d.len() / 2];
        d.iter().any(|x| (x - median).abs() > 0.12 * median && (x - median).abs() > 0.001)
    }
}

pub fn frame_index(tools: &Tools, path: &Path) -> Result<FrameIndex, String> {
    let out = command(&tools.ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(parse_packets(&String::from_utf8_lossy(&out.stdout)))
}

const EPS: f64 = 1e-4;

/// The key frame at or before `t` (the place a stream-copy cut really starts), if any.
pub fn keyframe_at_or_before(keys: &[f64], t: f64) -> Option<f64> {
    keys.iter().copied().filter(|k| *k <= t + EPS).fold(None, |best, k| Some(best.map_or(k, |b: f64| b.max(k))))
}

/// Index of the frame shown at `t`: the last frame with a presentation time at or before it.
pub fn frame_at(times: &[f64], t: f64) -> usize {
    let n = times.partition_point(|x| *x <= t + EPS);
    n.saturating_sub(1)
}

/// Duration of the frame that starts at `times[i]` (the gap to the next one; the previous gap for the last frame).
pub fn frame_duration(times: &[f64], i: usize, fallback: f64) -> f64 {
    if i + 1 < times.len() {
        (times[i + 1] - times[i]).max(0.0)
    } else if i > 0 && i < times.len() {
        (times[i] - times[i - 1]).max(0.0)
    } else {
        fallback
    }
}

// ───────────────────────────── plans ─────────────────────────────

/// What to do with a video or audio file. Used both for plain conversion (everything `None`) and for the editor.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MediaSpec {
    /// Target format id: mp4, webm, mkv, mov, gif, mp3, m4a, wav, flac, ogg, opus.
    pub format: String,
    /// Start and end of the kept part, in media time. `None` keeps everything.
    pub cut_in: Option<f64>,
    pub cut_out: Option<f64>,
    /// `true`: `-c copy`, the start moves back to the previous key frame. `false`: frame-exact.
    pub fast: bool,
    /// Key frame the fast cut starts on (from `keyframe_at_or_before`); filled by the caller.
    pub keyframe: Option<f64>,
    /// Crop rectangle in displayed pixels: x, y, w, h.
    pub crop: Option<[u32; 4]>,
    pub mute: bool,
    /// Largest output height (1080, 720, 480); never upscales.
    pub max_height: Option<u32>,
    pub crf: Option<u8>,
    pub mp3_kbps: Option<u32>,
    pub gif_fps: Option<u32>,
    pub gif_width: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub args: Vec<String>,
    /// Expected media duration of this step, for the progress percentage.
    pub secs: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Temporary files to delete afterwards (the GIF palette).
    pub temp: Vec<PathBuf>,
    /// True when `-c copy` is used for the video, so a failure may be retried with `allow_copy = false`.
    pub copy: bool,
}

/// Seconds as ffmpeg likes them: plain decimal, microsecond precision, never exponent.
pub fn secs(t: f64) -> String {
    let s = format!("{:.6}", t.max(0.0));
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".into() } else { s.to_string() }
}

pub const AUDIO_ONLY: &[&str] = &["mp3", "m4a", "wav", "flac", "ogg", "opus", "mka"];

/// File extension for "Extract audio": the track is copied unchanged into the native container of its codec.
/// AC-3, E-AC-3, DTS and anything unknown cannot live in an `.m4a`, so they go into Matroska audio (`.mka`).
pub fn extract_ext(codec: &str) -> &'static str {
    match codec {
        "aac" | "alac" => "m4a",
        "mp3" => "mp3",
        "opus" => "opus",
        "vorbis" => "ogg",
        "flac" => "flac",
        "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le" | "pcm_f64le" => "wav",
        _ => "mka",
    }
}

pub fn is_audio_target(fmt: &str) -> bool {
    AUDIO_ONLY.contains(&fmt)
}

fn base_args() -> Vec<String> {
    ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats"].iter().map(|s| s.to_string()).collect()
}

fn s(x: &str) -> String {
    x.to_string()
}

fn video_copy_ok(fmt: &str, v: &VideoInfo) -> bool {
    match fmt {
        "mp4" => v.codec == "h264" && v.pix_fmt == "yuv420p",
        "mov" => matches!(v.codec.as_str(), "h264" | "hevc" | "prores" | "mpeg4"),
        "webm" => matches!(v.codec.as_str(), "vp8" | "vp9" | "av1"),
        "mkv" => true,
        _ => false,
    }
}

fn audio_copy_ok(fmt: &str, a: &AudioInfo) -> bool {
    let c = a.codec.as_str();
    match fmt {
        "mp4" => matches!(c, "aac" | "mp3"),
        "mov" => matches!(c, "aac" | "alac") || c.starts_with("pcm_"),
        "webm" => matches!(c, "opus" | "vorbis"),
        "mkv" => true,
        "mp3" => c == "mp3",
        "m4a" => matches!(c, "aac" | "alac"),
        "wav" => c.starts_with("pcm_") && c.ends_with("le") || c == "pcm_u8",
        "mka" => true,
        "flac" => c == "flac",
        "ogg" => c == "vorbis",
        "opus" => c == "opus",
        _ => false,
    }
}

fn container_flags(fmt: &str) -> Vec<String> {
    match fmt {
        "mp4" => vec![s("-movflags"), s("+faststart"), s("-f"), s("mp4")],
        "mov" => vec![s("-movflags"), s("+faststart"), s("-f"), s("mov")],
        "mkv" => vec![s("-f"), s("matroska")],
        "mka" => vec![s("-f"), s("matroska")],
        "webm" => vec![s("-f"), s("webm")],
        "mp3" => vec![s("-f"), s("mp3")],
        "m4a" => vec![s("-f"), s("ipod")],
        "wav" => vec![s("-f"), s("wav")],
        "flac" => vec![s("-f"), s("flac")],
        "ogg" => vec![s("-f"), s("ogg")],
        "opus" => vec![s("-f"), s("opus")],
        "gif" => vec![s("-f"), s("gif")],
        _ => Vec::new(),
    }
}

fn audio_codec_args(fmt: &str, mp3_kbps: u32) -> Vec<String> {
    match fmt {
        "mp3" => vec![s("-c:a"), s("libmp3lame"), s("-b:a"), format!("{mp3_kbps}k")],
        "m4a" | "mp4" | "mov" | "mkv" => vec![s("-c:a"), s("aac"), s("-b:a"), s("192k")],
        "wav" => vec![s("-c:a"), s("pcm_s16le")],
        "flac" | "mka" => vec![s("-c:a"), s("flac")],
        "ogg" => vec![s("-c:a"), s("libvorbis"), s("-q:a"), s("5")],
        "opus" | "webm" => vec![s("-c:a"), s("libopus"), s("-b:a"), s("128k")],
        _ => Vec::new(),
    }
}

fn even(x: u32) -> u32 {
    (x & !1).max(2)
}

/// Video filter chain: crop first (in displayed pixels), then the height limit.
fn video_filters(spec: &MediaSpec) -> Vec<String> {
    let mut f = Vec::new();
    if let Some([x, y, w, h]) = spec.crop {
        f.push(format!("crop={}:{}:{}:{}", even(w), even(h), x, y));
    }
    if let Some(mh) = spec.max_height {
        f.push(format!("scale=-2:'min({mh},ih)'"));
    }
    f
}

/// Builds the ffmpeg command lines for `spec` applied to `src`, writing to `dst` (a `.part` path: the container
/// is always named with `-f`). `dur` is the duration of the whole file in seconds.
///
/// Frame-exact cut (`fast == false`): `-ss <in> -i src -t <out-in>` with decoding up to the exact frame. The start
/// is placed 1 ms before the frame (never after it), so the frame at `in` is the first one kept even when the time
/// was rounded when it was printed. `-t` is relative to the output, so the number of frames kept is exact.
pub fn build_plan(src: &Path, dst: &Path, probe: &Probe, spec: &MediaSpec, allow_copy: bool, temp_dir: &Path) -> Plan {
    let fmt = spec.format.as_str();
    let total = probe.duration.max(0.0);
    let cut = spec.cut_in.is_some() || spec.cut_out.is_some();
    let c_in = spec.cut_in.unwrap_or(0.0).max(0.0);
    let c_out = spec.cut_out.unwrap_or(total).max(c_in);
    let crf = spec.crf.unwrap_or(20);
    let kbps = spec.mp3_kbps.unwrap_or(192);
    let has_video = probe.video.is_some();
    let has_audio = probe.audio.is_some() && !spec.mute;

    // Where reading starts and how long the kept part is.
    // Containers without a real index (MPEG-TS, AVI, FLV, ASF) cannot be seeked to the frame: the demuxer may land
    // after the requested time and the first frames would be lost. For them reading starts a safe margin earlier and
    // the exact position is found by decoding (an output-side `-ss`).
    let unreliable = !seek_is_exact(&probe.format_name);
    let fast_cut = cut && spec.fast && !unreliable;
    let mut out_ss: Option<f64> = None;
    let (ss, len): (Option<f64>, Option<f64>) = if !cut {
        (None, None)
    } else if fast_cut {
        let k = spec.keyframe.unwrap_or(c_in).min(c_in);
        (Some(k), Some((c_out - k).max(0.0)))
    } else if unreliable {
        let early = (c_in - SEEK_MARGIN).max(0.0);
        let rest = c_in - early;
        out_ss = if rest > 0.0 { Some((rest - 0.001).max(0.0)) } else { None };
        (if early > 0.0 { Some(early) } else { None }, Some((c_out - c_in).max(0.0)))
    } else {
        let start = if c_in > 0.0 { Some((c_in - 0.001).max(0.0)) } else { None };
        (start, Some((c_out - c_in).max(0.0)))
    };
    let step_secs = len.unwrap_or(total);

    let mut input: Vec<String> = Vec::new();
    if let Some(ss) = ss {
        input.extend([s("-ss"), secs(ss)]);
    }
    input.extend([s("-i"), src.to_string_lossy().into_owned()]);
    // `-t` after the inputs is an output option: it counts output time, so the number of frames kept is exact.
    let mut t_arg: Vec<String> = Vec::new();
    if let Some(o) = out_ss {
        t_arg.extend([s("-ss"), secs(o)]);
    }
    if let Some(l) = len {
        t_arg.extend([s("-t"), secs(l)]);
    }

    let dst_s = dst.to_string_lossy().into_owned();
    let mut a = base_args();
    a.extend(input.clone());
    a.extend(t_arg.clone());
    let mut copy_used = false;

    if is_audio_target(fmt) {
        a.extend([s("-vn"), s("-map"), s("0:a:0")]);
        let copy = allow_copy && (!cut || fast_cut) && probe.audio.as_ref().is_some_and(|x| audio_copy_ok(fmt, x));
        if copy {
            a.extend([s("-c:a"), s("copy")]);
        } else {
            a.extend(audio_codec_args(fmt, kbps));
        }
        a.extend(container_flags(fmt));
        a.extend([s("-avoid_negative_ts"), s("make_zero")]);
        a.push(dst_s);
        return Plan { steps: vec![Step { args: a, secs: step_secs }], temp: Vec::new(), copy: false };
    }

    if fmt == "gif" {
        let fps = spec.gif_fps.unwrap_or(15).clamp(1, 60);
        let w = spec.gif_width.unwrap_or(480).clamp(16, 4096);
        let mut chain = Vec::new();
        if let Some([x, y, cw, ch]) = spec.crop {
            chain.push(format!("crop={}:{}:{}:{}", even(cw), even(ch), x, y));
        }
        chain.push(format!("fps={fps}"));
        chain.push(format!("scale='min({w},iw)':-2:flags=lanczos"));
        let base = chain.join(",");
        let palette = temp_dir.join(format!("formora-palette-{}-{}.png", std::process::id(), stem_hash(dst)));
        let mut p1 = base_args();
        p1.extend(input.clone());
        p1.extend(t_arg.clone());
        p1.extend([s("-an"), s("-vf"), format!("{base},palettegen=stats_mode=diff"), s("-frames:v"), s("1"), s("-update"), s("1"), palette.to_string_lossy().into_owned()]);
        let mut p2 = base_args();
        p2.extend(input.clone());
        p2.extend([s("-i"), palette.to_string_lossy().into_owned()]);
        p2.extend(t_arg.clone());
        p2.extend([s("-an"), s("-filter_complex"), format!("[0:v]{base}[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=5"), s("-loop"), s("0")]);
        p2.extend(container_flags("gif"));
        p2.push(dst_s);
        // Pass 1 gets a quarter of the bar: it only reads the video.
        return Plan { steps: vec![Step { args: p1, secs: step_secs }, Step { args: p2, secs: step_secs }], temp: vec![palette], copy: false };
    }

    // Video containers.
    let v = probe.video.clone().unwrap_or_default();
    let filters = video_filters(spec);
    let video_copy = has_video && allow_copy && filters.is_empty() && (!cut || fast_cut) && video_copy_ok(fmt, &v);
    a.extend([s("-map"), s("0:v:0")]);
    if has_audio {
        a.extend([s("-map"), s("0:a:0")]);
    } else {
        a.push(s("-an"));
    }
    if video_copy {
        copy_used = true;
        a.extend([s("-c:v"), s("copy")]);
    } else {
        match fmt {
            "webm" => a.extend([s("-c:v"), s("libvpx-vp9"), s("-crf"), (crf as u32 + 10).min(63).to_string(), s("-b:v"), s("0"), s("-row-mt"), s("1"), s("-cpu-used"), s("4"), s("-pix_fmt"), s("yuv420p")]),
            _ => a.extend([s("-c:v"), s("libx264"), s("-preset"), s("veryfast"), s("-crf"), crf.to_string(), s("-pix_fmt"), s("yuv420p")]),
        }
        if !filters.is_empty() {
            a.extend([s("-vf"), filters.join(",")]);
        }
        // Keep the source timestamps: no frames are duplicated or dropped, so variable frame rate stays exact.
        a.extend([s("-fps_mode"), s("passthrough")]);
    }
    if has_audio {
        let acopy = allow_copy && (!cut || fast_cut) && probe.audio.as_ref().is_some_and(|x| audio_copy_ok(fmt, x));
        if acopy {
            a.extend([s("-c:a"), s("copy")]);
        } else {
            a.extend(audio_codec_args(fmt, kbps));
        }
    }
    a.extend(container_flags(fmt));
    a.extend([s("-avoid_negative_ts"), s("make_zero")]);
    a.push(dst_s);
    Plan { steps: vec![Step { args: a, secs: step_secs }], temp: Vec::new(), copy: copy_used }
}

/// Seconds read before the cut point in containers whose seeking is approximate.
pub const SEEK_MARGIN: f64 = 20.0;

/// Containers where `-ss` before `-i` lands exactly (they carry an index of key frames).
pub fn seek_is_exact(format_name: &str) -> bool {
    format_name.split(',').any(|f| matches!(f.trim(), "mov" | "mp4" | "m4a" | "matroska" | "webm" | "ogg" | "flac" | "wav" | "mp3"))
}

/// A stream-copy cut works only where the demuxer seeks to the key frame it was asked for.
pub fn fast_cut_available(probe: &Probe) -> bool {
    seek_is_exact(&probe.format_name)
}

fn stem_hash(p: &Path) -> u32 {
    let mut h: u32 = 2166136261;
    for b in p.to_string_lossy().bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    h
}

/// FFmpeg arguments to turn an image the `image` crate cannot read (heic, avif) into a PNG, or a PNG into an AVIF.
pub fn image_args(src: &Path, dst: &Path, fmt: &str) -> Vec<String> {
    let mut a = base_args();
    a.extend([s("-i"), src.to_string_lossy().into_owned(), s("-frames:v"), s("1")]);
    match fmt {
        "avif" => a.extend([s("-c:v"), s("libaom-av1"), s("-crf"), s("30"), s("-b:v"), s("0"), s("-cpu-used"), s("6"), s("-still-picture"), s("1"), s("-f"), s("avif")]),
        _ => a.extend([s("-c:v"), s("png"), s("-f"), s("image2"), s("-update"), s("1")]),
    }
    a.push(dst.to_string_lossy().into_owned());
    a
}

// ───────────────────────────── progress ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Seconds of output written so far.
    Time(f64),
    End,
}

/// One line of `-progress pipe:1` output (`out_time_us=1234567`, `progress=end`).
pub fn parse_progress_line(line: &str) -> Option<Progress> {
    let (k, v) = line.trim().split_once('=')?;
    match k {
        // `out_time_ms` is also in microseconds in ffmpeg.
        "out_time_us" | "out_time_ms" => v.trim().parse::<f64>().ok().map(|x| Progress::Time((x / 1e6).max(0.0))),
        "out_time" => {
            let mut p = v.trim().split(':');
            let (h, m, sec): (f64, f64, f64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
            Some(Progress::Time((h * 3600.0 + m * 60.0 + sec).max(0.0)))
        }
        "progress" if v.trim() == "end" => Some(Progress::End),
        _ => None,
    }
}

// ───────────────────────────── running ─────────────────────────────

#[derive(Debug)]
pub enum RunError {
    Cancelled,
    Failed { code: Option<i32>, tail: String },
    Spawn(String),
}

impl RunError {
    pub fn message(&self) -> String {
        match self {
            RunError::Cancelled => "cancelled".into(),
            RunError::Failed { tail, .. } => tail.clone(),
            RunError::Spawn(e) => e.clone(),
        }
    }
}

/// Stops a process by id (the one this app started).
pub fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                TerminateProcess(h, 1);
                CloseHandle(h);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Last lines of stderr, enough to show "Details" for a failed job.
pub fn tail_lines(text: &str, max: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(max)..].join("\n")
}

/// Runs one ffmpeg command. `on_progress` gets 0..1 of this step. `pid_slot` holds the child's id while it runs,
/// so another thread can cancel it; `cancel` is checked between progress lines.
pub fn run_step(tools: &Tools, step: &Step, cancel: &AtomicBool, pid_slot: &AtomicU32, on_progress: &mut dyn FnMut(f64)) -> Result<(), RunError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(RunError::Cancelled);
    }
    let mut child = command(&tools.ffmpeg).args(&step.args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| RunError::Spawn(e.to_string()))?;
    pid_slot.store(child.id(), Ordering::SeqCst);
    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut buf = String::new();
        let mut bytes = Vec::new();
        let _ = stderr.by_ref().take(1 << 20).read_to_end(&mut bytes);
        buf.push_str(&String::from_utf8_lossy(&bytes));
        buf
    });
    let stdout = child.stdout.take().unwrap();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        match parse_progress_line(&line) {
            Some(Progress::Time(t)) if step.secs > 0.0 => on_progress((t / step.secs).clamp(0.0, 1.0)),
            Some(Progress::End) => on_progress(1.0),
            _ => {}
        }
    }
    if cancel.load(Ordering::SeqCst) {
        kill_pid(child.id());
    }
    let status = child.wait();
    pid_slot.store(0, Ordering::SeqCst);
    let err = err_thread.join().unwrap_or_default();
    if cancel.load(Ordering::SeqCst) {
        return Err(RunError::Cancelled);
    }
    match status {
        Ok(st) if st.success() => Ok(()),
        Ok(st) => Err(RunError::Failed { code: st.code(), tail: tail_lines(&err, 12) }),
        Err(e) => Err(RunError::Spawn(e.to_string())),
    }
}

/// Runs a plan: the steps one after another, progress spread over them. Retries without stream copy when a copy fails.
pub fn run_plan(tools: &Tools, plan: &Plan, cancel: &AtomicBool, pid_slot: &AtomicU32, on_progress: &mut dyn FnMut(f64)) -> Result<(), RunError> {
    let n = plan.steps.len().max(1) as f64;
    for (i, step) in plan.steps.iter().enumerate() {
        let base = i as f64 / n;
        run_step(tools, step, cancel, pid_slot, &mut |p| on_progress(base + p / n))?;
    }
    Ok(())
}
