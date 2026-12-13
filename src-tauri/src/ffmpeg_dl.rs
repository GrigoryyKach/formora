//! Downloading FFmpeg on request: a pinned build, checked against its SHA-256, unpacked into `<data_dir>/ffmpeg`.
//! Nothing is bundled with Formora and nothing is downloaded without the user's consent in the install dialog.

use crate::config;
use crate::ffmpeg::{self, Download};
use crate::selfupdate;
use crate::state::{self, shared, Pending};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

fn set(app: &AppHandle, phase: &str, done: u64, total: u64, error: Option<String>) {
    let d = state::Download { phase: phase.into(), done, total, error };
    if let Ok(mut g) = shared(app).download.lock() {
        *g = d.clone();
    }
    let _ = app.emit("ffmpeg:download", d);
}

fn curl() -> std::process::Command {
    ffmpeg::command(Path::new(if cfg!(windows) { "curl.exe" } else { "curl" }))
}

/// Finds `ffmpeg` and `ffprobe` anywhere under `root` (archives wrap them in a folder, usually `bin`).
fn find_binaries(root: &Path) -> Option<(PathBuf, PathBuf)> {
    fn walk(dir: &Path, depth: u32, out: &mut (Option<PathBuf>, Option<PathBuf>)) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && depth < 4 {
                walk(&p, depth + 1, out);
            } else if let Some(n) = p.file_name().map(|n| n.to_string_lossy().to_lowercase()) {
                if n == ffmpeg::exe_name("ffmpeg") {
                    out.0 = Some(p);
                } else if n == ffmpeg::exe_name("ffprobe") {
                    out.1 = Some(p);
                }
            }
        }
    }
    let mut r = (None, None);
    walk(root, 0, &mut r);
    Some((r.0?, r.1?))
}

/// Downloads and installs the pinned build. `url_override` / `digest_override` exist for tests only.
pub fn install(app: &AppHandle, dl: &Download, url: &str, sha256: &str) -> Result<(), String> {
    let dir = config::data_dir().join("ffmpeg");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let archive = dir.join(dl.archive);
    let part = dir.join(format!("{}.download", dl.archive));
    let _ = std::fs::remove_file(&part);
    set(app, "downloading", 0, dl.size, None);
    let mut child = curl().args(["-L", "--fail", "--silent", "--show-error", "-o"]).arg(&part).arg(url).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("curl: {e}"))?;
    // Progress from the size of the file on disk; no timer outside this download.
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                let done = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                set(app, "downloading", done, dl.size, None);
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    if !status.success() {
        let mut err = String::new();
        if let Some(mut s) = child.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut s, &mut err);
        }
        let _ = std::fs::remove_file(&part);
        return Err(format!("download failed: {}", err.trim()));
    }
    set(app, "verifying", dl.size, dl.size, None);
    let got = selfupdate::sha256_file(&part).map_err(|e| e.to_string())?;
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(&part);
        return Err("the downloaded file does not match its SHA-256".into());
    }
    std::fs::rename(&part, &archive).map_err(|e| e.to_string())?;
    set(app, "extracting", dl.size, dl.size, None);
    let stage = dir.join("extract");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    // bsdtar reads zip on Windows, tar reads .tar.xz on Linux. Only `bin/` (and `lib/` on Linux) and the licence are unpacked.
    let tar = if cfg!(windows) { "tar.exe" } else { "tar" };
    let mut cmd = ffmpeg::command(Path::new(tar));
    cmd.arg("-xf").arg(&archive).arg("-C").arg(&stage);
    if cfg!(windows) {
        cmd.args(["--include", "*/bin/*", "--include", "*/LICENSE.txt"]);
    } else {
        cmd.args(["--wildcards", "*/bin/*", "*/lib/*", "*/LICENSE.txt"]);
    }
    let out = cmd.output().map_err(|e| format!("tar: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(format!("extract failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let (a, _b) = find_binaries(&stage).ok_or("the archive has no ffmpeg and ffprobe")?;
    let bin_src = a.parent().ok_or("bad archive layout")?.to_path_buf();
    // Windows: everything from bin/ (exe + dll) goes next to each other. Linux: keep `bin/` and `lib/` side by side.
    let (bin_dst, root_src) = if cfg!(windows) { (dir.clone(), None) } else { (dir.join("bin"), bin_src.parent().map(Path::to_path_buf)) };
    std::fs::create_dir_all(&bin_dst).map_err(|e| e.to_string())?;
    copy_dir(&bin_src, &bin_dst)?;
    if let Some(root) = root_src {
        let lib = root.join("lib");
        if lib.is_dir() {
            let dst = dir.join("lib");
            let _ = std::fs::remove_dir_all(&dst);
            std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
            copy_dir(&lib, &dst)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for n in ["ffmpeg", "ffprobe"] {
            let _ = std::fs::set_permissions(bin_dst.join(n), std::fs::Permissions::from_mode(0o755));
        }
    }
    if let Some(lic) = find_license(&stage) {
        let _ = std::fs::copy(lic, dir.join("LICENSE.txt"));
    }
    let _ = std::fs::write(dir.join(ffmpeg::INSTALL_MARK), ffmpeg::install_mark());
    let _ = std::fs::remove_dir_all(&stage);
    let _ = std::fs::remove_file(&archive);
    Ok(())
}

/// Copies the files of `from` into `to`, keeping symlinks as plain copies of their targets.
fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        let dst = to.join(e.file_name());
        if p.is_dir() {
            std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
            copy_dir(&p, &dst)?;
        } else {
            let _ = std::fs::remove_file(&dst);
            std::fs::copy(&p, &dst).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn find_license(root: &Path) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: u32) -> Option<PathBuf> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() && depth < 3 {
                if let Some(f) = walk(&p, depth + 1) {
                    return Some(f);
                }
            } else if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("LICENSE.txt")) {
                return Some(p);
            }
        }
        None
    }
    walk(root, 0)
}

/// Runs the install in the background, then continues the work that was waiting for it.
pub fn start(app: &AppHandle) {
    {
        let s = shared(app);
        let mut d = s.download.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(d.phase.as_str(), "downloading" | "verifying" | "extracting") {
            return;
        }
        d.phase = "downloading".into();
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let dl = ffmpeg::download_for_platform();
        let url = std::env::var("FORMORA_FFMPEG_URL").ok().filter(|_| config::sandboxed()).unwrap_or_else(|| dl.url.to_string());
        let sha = std::env::var("FORMORA_FFMPEG_SHA256").ok().filter(|_| config::sandboxed()).unwrap_or_else(|| dl.sha256.to_string());
        match install(&app, dl, &url, &sha) {
            Ok(()) => {
                state::refresh_tools(&app);
                set(&app, "done", dl.size, dl.size, None);
                let pending: Vec<Pending> = shared(&app).pending.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
                for p in pending {
                    match p {
                        Pending::Convert { files, target } => crate::commands::do_convert(&app, files, &target),
                        Pending::Edit { files, tool } => crate::windows::open_editor(&app, files, &tool),
                    }
                }
            }
            Err(e) => set(&app, "failed", 0, dl.size, Some(e)),
        }
    });
}
