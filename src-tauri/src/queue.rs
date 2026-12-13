//! The job queue: conversions and saved edits run at most `concurrency` at a time, each in its own short-lived
//! thread (no worker threads exist while nothing runs). Results are written to `<name>.part` and renamed, the source
//! is never touched, a cancelled or failed job removes its `.part`.

use crate::ffmpeg::{self, MediaSpec, RunError};
use crate::formats::{self, Kind};
use crate::imaging::{self, PhotoSpec, Quality};
use crate::state::{self, shared};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone)]
pub enum JobKind {
    Convert { src: PathBuf, target: String },
    Photo { src: PathBuf, spec: PhotoSpec, image: Option<Arc<image::DynamicImage>> },
    Media { src: PathBuf, spec: MediaSpec },
}

pub struct NewJob {
    pub kind: JobKind,
    /// A path chosen in "Save as"; otherwise the name is made next to the source.
    pub dst: Option<PathBuf>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: u64,
    pub batch: u64,
    pub name: String,
    pub label: String,
    /// queued, running, done, failed, cancelled
    pub state: &'static str,
    pub percent: u8,
    pub out: Option<String>,
    pub error: Option<String>,
    pub details: Option<String>,
}

struct Job {
    view: JobView,
    kind: JobKind,
    dst: PathBuf,
    /// The user chose this exact path ("Save as"); an existing file there is replaced.
    explicit: bool,
    cancel: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
}

#[derive(Default)]
struct Batch {
    total: usize,
    finished: usize,
    ok: Vec<PathBuf>,
    failed: Vec<u64>,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    next_id: u64,
    next_batch: u64,
    running: usize,
    reserved: HashSet<PathBuf>,
    history: VecDeque<JobView>,
    batches: HashMap<u64, Batch>,
}

#[derive(Default)]
pub struct Queue {
    inner: Mutex<Inner>,
    last_emit: Mutex<Option<Instant>>,
}

pub struct JobError {
    pub message: String,
    pub details: String,
    pub cancelled: bool,
}

impl JobError {
    fn msg(m: impl Into<String>) -> Self {
        let m = m.into();
        Self { details: m.clone(), message: m, cancelled: false }
    }
}

impl From<RunError> for JobError {
    fn from(e: RunError) -> Self {
        match e {
            RunError::Cancelled => JobError { message: "cancelled".into(), details: String::new(), cancelled: true },
            RunError::Failed { tail, .. } => {
                let first = tail.lines().last().unwrap_or("ffmpeg failed").to_string();
                JobError { message: first, details: tail, cancelled: false }
            }
            RunError::Spawn(e) => JobError::msg(e),
        }
    }
}

fn label_of(kind: &JobKind) -> String {
    match kind {
        JobKind::Convert { target, .. } => target.to_uppercase(),
        JobKind::Photo { spec, .. } => spec.format.to_uppercase(),
        JobKind::Media { spec, .. } => spec.format.to_uppercase(),
    }
}

fn src_of(kind: &JobKind) -> &Path {
    match kind {
        JobKind::Convert { src, .. } | JobKind::Photo { src, .. } | JobKind::Media { src, .. } => src,
    }
}

impl Queue {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Jobs shown in the progress window: the running and waiting ones, then the recent results.
    pub fn snapshot(&self) -> Vec<JobView> {
        let q = self.lock();
        let mut v: Vec<JobView> = q.jobs.iter().map(|j| j.view.clone()).collect();
        v.extend(q.history.iter().cloned());
        v
    }

    pub fn busy(&self) -> bool {
        let q = self.lock();
        q.running > 0 || q.jobs.iter().any(|j| j.view.state == "queued")
    }

    pub fn cancel(&self, id: u64) {
        let q = self.lock();
        for j in q.jobs.iter().filter(|j| j.view.id == id) {
            j.cancel.store(true, Ordering::SeqCst);
            let pid = j.pid.load(Ordering::SeqCst);
            if pid != 0 {
                ffmpeg::kill_pid(pid);
            }
        }
    }

    pub fn cancel_all(&self) {
        let ids: Vec<u64> = self.lock().jobs.iter().map(|j| j.view.id).collect();
        for id in ids {
            self.cancel(id);
        }
    }
}

/// Adds jobs as one batch and starts what the concurrency limit allows. Returns the output paths.
pub fn enqueue(app: &AppHandle, new: Vec<NewJob>) -> Vec<PathBuf> {
    let s = shared(app);
    let mut outs = Vec::new();
    {
        let mut q = s.queue.lock();
        q.next_batch += 1;
        let batch = q.next_batch;
        let total = new.len();
        for n in new {
            q.next_id += 1;
            let id = q.next_id;
            let src = src_of(&n.kind).to_path_buf();
            let dst = match (&n.dst, &n.kind) {
                (Some(d), _) => d.clone(),
                (None, JobKind::Convert { target, .. }) => formats::convert_output(&src, formats::target_ext(target), &q.reserved),
                (None, JobKind::Photo { spec, .. }) => formats::edit_output(&src, &spec.format, &q.reserved),
                (None, JobKind::Media { spec, .. }) => formats::edit_output(&src, &spec.format, &q.reserved),
            };
            q.reserved.insert(dst.clone());
            outs.push(dst.clone());
            let view = JobView {
                id,
                batch,
                name: src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                label: label_of(&n.kind),
                state: "queued",
                percent: 0,
                out: None,
                error: None,
                details: None,
            };
            q.jobs.push(Job { view, kind: n.kind, dst, explicit: n.dst.is_some(), cancel: Arc::new(AtomicBool::new(false)), pid: Arc::new(AtomicU32::new(0)) });
        }
        q.batches.insert(batch, Batch { total, ..Default::default() });
    }
    pump(app);
    outs
}

fn pump(app: &AppHandle) {
    let s = shared(app);
    let limit = state::cfg(app).concurrency as usize;
    loop {
        let start = {
            let mut q = s.queue.lock();
            if q.running >= limit {
                None
            } else {
                let next = q.jobs.iter().position(|j| j.view.state == "queued");
                next.map(|i| {
                    q.running += 1;
                    q.jobs[i].view.state = "running";
                    (q.jobs[i].view.id, q.jobs[i].kind.clone(), q.jobs[i].dst.clone(), q.jobs[i].explicit, q.jobs[i].cancel.clone(), q.jobs[i].pid.clone())
                })
            }
        };
        let Some((id, kind, dst, explicit, cancel, pid)) = start else { break };
        let app2 = app.clone();
        let spawned = std::thread::Builder::new().name(format!("formora-job-{id}")).spawn(move || {
            // The progress window appears only for work that takes a while.
            let watch = app2.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1500));
                let still = shared(&watch).queue.lock().jobs.iter().any(|j| j.view.id == id && j.view.state == "running");
                if still {
                    crate::windows::open_progress(&watch);
                }
            });
            let started = Instant::now();
            let result = {
                let app3 = app2.clone();
                let mut last = 0u8;
                let mut report = move |p: f64| {
                    let pc = (p.clamp(0.0, 1.0) * 100.0) as u8;
                    if pc != last {
                        last = pc;
                        set_percent(&app3, id, pc);
                    }
                };
                execute(&app2, &kind, &dst, explicit, &cancel, &pid, &mut report)
            };
            let _ = started;
            finish(&app2, id, result);
            pump(&app2);
        });
        if spawned.is_err() {
            finish(app, id, Err(JobError::msg("could not start a worker thread")));
        }
    }
}

fn set_percent(app: &AppHandle, id: u64, pc: u8) {
    let s = shared(app);
    {
        let mut q = s.queue.lock();
        if let Some(j) = q.jobs.iter_mut().find(|j| j.view.id == id) {
            j.view.percent = pc;
        }
    }
    emit_update(app, false);
}

/// Sends the queue to the progress window, at most every 150 ms unless `force`.
pub fn emit_update(app: &AppHandle, force: bool) {
    let s = shared(app);
    if app.get_webview_window("progress").is_none() {
        return;
    }
    {
        let mut last = s.queue.last_emit.lock().unwrap_or_else(|e| e.into_inner());
        if !force && last.is_some_and(|t| t.elapsed() < Duration::from_millis(150)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let _ = app.emit_to("progress", "queue:update", s.queue.snapshot());
}

fn finish(app: &AppHandle, id: u64, result: Result<PathBuf, JobError>) {
    let s = shared(app);
    let mut notify: Option<(Vec<PathBuf>, Vec<JobView>, bool)> = None;
    {
        let mut guard = s.queue.lock();
        let q: &mut Inner = &mut guard;
        let Some(pos) = q.jobs.iter().position(|j| j.view.id == id) else { return };
        let job = q.jobs.remove(pos);
        q.running = q.running.saturating_sub(1);
        q.reserved.remove(&job.dst);
        let mut view = job.view;
        match result {
            Ok(out) => {
                view.state = "done";
                view.percent = 100;
                view.out = Some(out.to_string_lossy().into_owned());
            }
            Err(e) if e.cancelled => view.state = "cancelled",
            Err(e) => {
                view.state = "failed";
                view.error = Some(e.message);
                view.details = Some(e.details);
            }
        }
        q.history.push_front(view.clone());
        q.history.truncate(30);
        let batch_id = view.batch;
        if let Some(b) = q.batches.get_mut(&batch_id) {
            b.finished += 1;
            match view.state {
                "done" => b.ok.push(PathBuf::from(view.out.clone().unwrap_or_default())),
                "failed" => b.failed.push(id),
                _ => {}
            }
            if b.finished >= b.total {
                let failed_views: Vec<JobView> = b.failed.iter().filter_map(|f| q.history.iter().find(|h| h.id == *f).cloned()).collect();
                let ok = b.ok.clone();
                let cancelled = ok.is_empty() && failed_views.is_empty();
                notify = Some((ok, failed_views, cancelled));
                q.batches.remove(&batch_id);
            }
        }
    }
    emit_update(app, true);
    if let Some((ok, failed, cancelled)) = notify {
        if !cancelled {
            crate::notify::batch_result(app, &ok, &failed);
        }
    }
    if !s.queue.busy() && s.oneshot.load(Ordering::SeqCst) && app.webview_windows().is_empty() {
        std::thread::sleep(Duration::from_millis(400));
        app.exit(0);
    } else if !s.queue.busy() {
        crate::windows::trim_memory_later(app);
    }
}

// ───────────────────────────── running one job ─────────────────────────────

fn quality(app: &AppHandle) -> Quality {
    let c = state::cfg(app);
    Quality { jpg: c.jpg_quality, webp: c.webp_quality }
}

fn temp_file(tag: &str, ext: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!("formora-{}-{}-{tag}.{ext}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)))
}

fn need_tools(app: &AppHandle) -> Result<ffmpeg::Tools, JobError> {
    state::tools(app).ok_or_else(|| JobError::msg("FFmpeg is not installed"))
}

/// Gives the finished `.part` its final name; if the name was taken in the meantime a numbered one is used.
fn commit(part: &Path, dst: &Path, explicit: bool) -> Result<PathBuf, JobError> {
    let mut target = dst.to_path_buf();
    if target.exists() && !explicit {
        let dir = target.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = target.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = target.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        target = formats::unique_path(&dir, &stem, &ext, &HashSet::new());
    }
    std::fs::rename(part, &target).map_err(|e| {
        let _ = std::fs::remove_file(part);
        JobError::msg(e.to_string())
    })?;
    Ok(target)
}

fn run_ffmpeg_png(app: &AppHandle, src: &Path, cancel: &AtomicBool, pid: &AtomicU32) -> Result<PathBuf, JobError> {
    let tools = need_tools(app)?;
    let png = temp_file("decode", "png");
    let step = ffmpeg::Step { args: ffmpeg::image_args(src, &png, "png"), secs: 1.0 };
    ffmpeg::run_step(&tools, &step, cancel, pid, &mut |_| {})?;
    Ok(png)
}

fn write_avif(app: &AppHandle, png: &Path, part: &Path, cancel: &AtomicBool, pid: &AtomicU32) -> Result<(), JobError> {
    let tools = need_tools(app)?;
    let step = ffmpeg::Step { args: ffmpeg::image_args(png, part, "avif"), secs: 1.0 };
    ffmpeg::run_step(&tools, &step, cancel, pid, &mut |_| {})?;
    Ok(())
}

/// Writes a picture in `fmt` to `part`, going through ffmpeg for avif.
fn write_picture(app: &AppHandle, img: &image::DynamicImage, fmt: &str, q: Quality, part: &Path, cancel: &AtomicBool, pid: &AtomicU32) -> Result<(), JobError> {
    if fmt == "avif" {
        let png = temp_file("avif-src", "png");
        std::fs::write(&png, imaging::encode(img, "png", q).map_err(JobError::msg)?).map_err(|e| JobError::msg(e.to_string()))?;
        let r = write_avif(app, &png, part, cancel, pid);
        let _ = std::fs::remove_file(&png);
        r
    } else {
        let bytes = imaging::encode(img, fmt, q).map_err(JobError::msg)?;
        std::fs::write(part, bytes).map_err(|e| JobError::msg(e.to_string()))
    }
}

fn load_any(app: &AppHandle, src: &Path, cancel: &AtomicBool, pid: &AtomicU32) -> Result<image::DynamicImage, JobError> {
    if imaging::natively_readable(src) {
        return imaging::load_oriented(src).map_err(JobError::msg);
    }
    // heic, avif: ffmpeg turns them into a PNG first
    let png = run_ffmpeg_png(app, src, cancel, pid)?;
    let r = imaging::load_oriented(&png).map_err(JobError::msg);
    let _ = std::fs::remove_file(&png);
    r
}

fn execute(app: &AppHandle, kind: &JobKind, dst: &Path, explicit: bool, cancel: &AtomicBool, pid: &AtomicU32, progress: &mut dyn FnMut(f64)) -> Result<PathBuf, JobError> {
    let part = formats::part_path(dst);
    if let Some(dir) = dst.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let result = match kind {
        JobKind::Convert { src, target } => match formats::kind_of(src) {
            Some(Kind::Image) => {
                let q = quality(app);
                if target == "avif" && !imaging::natively_readable(src) {
                    // heic -> avif: ffmpeg reads and writes directly
                    write_avif(app, src, &part, cancel, pid)
                } else {
                    let img = load_any(app, src, cancel, pid);
                    img.and_then(|img| write_picture(app, &img, target, q, &part, cancel, pid))
                }
            }
            Some(_) => {
                let spec = MediaSpec { format: target.clone(), crf: Some(state::cfg(app).h264_crf), mp3_kbps: Some(state::cfg(app).mp3_kbps), ..Default::default() };
                run_media(app, src, &part, spec, cancel, pid, progress)
            }
            None => Err(JobError::msg("unsupported file type")),
        },
        JobKind::Photo { src, spec, image } => {
            let img = match image {
                Some(i) => Ok(i.clone()),
                None => load_any(app, src, cancel, pid).map(Arc::new),
            };
            let c = state::cfg(app);
            let q = Quality { jpg: spec.quality.unwrap_or(c.jpg_quality), webp: spec.quality.unwrap_or(c.webp_quality) };
            img.and_then(|img| {
                let edited = imaging::apply_edits(&img, spec);
                write_picture(app, &edited, &spec.format, q, &part, cancel, pid)
            })
        }
        JobKind::Media { src, spec } => {
            let mut spec = spec.clone();
            let c = state::cfg(app);
            spec.crf.get_or_insert(c.h264_crf);
            spec.mp3_kbps.get_or_insert(c.mp3_kbps);
            run_media(app, src, &part, spec, cancel, pid, progress)
        }
    };
    match result {
        Ok(()) => commit(&part, dst, explicit),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn run_media(app: &AppHandle, src: &Path, part: &Path, mut spec: MediaSpec, cancel: &AtomicBool, pid: &AtomicU32, progress: &mut dyn FnMut(f64)) -> Result<(), JobError> {
    let tools = need_tools(app)?;
    let probe = ffmpeg::probe(&tools, src).map_err(JobError::msg)?;
    if spec.fast && spec.keyframe.is_none() {
        if let (Some(c_in), Ok(idx)) = (spec.cut_in, ffmpeg::frame_index(&tools, src)) {
            let keys: Vec<f64> = idx.keys.iter().map(|k| k - probe.start_time).collect();
            spec.keyframe = ffmpeg::keyframe_at_or_before(&keys, c_in);
        }
    }
    let tmp = std::env::temp_dir();
    let plan = ffmpeg::build_plan(src, part, &probe, &spec, true, &tmp);
    let mut r = ffmpeg::run_plan(&tools, &plan, cancel, pid, progress);
    if matches!(r, Err(RunError::Failed { .. })) && plan.copy {
        // The container did not take the copied streams: encode instead.
        let _ = std::fs::remove_file(part);
        let plan2 = ffmpeg::build_plan(src, part, &probe, &spec, false, &tmp);
        r = ffmpeg::run_plan(&tools, &plan2, cancel, pid, progress);
        for t in &plan2.temp {
            let _ = std::fs::remove_file(t);
        }
    }
    for t in &plan.temp {
        let _ = std::fs::remove_file(t);
    }
    r.map_err(JobError::from)
}

/// Used by the commands: does this job need FFmpeg (video, audio, avif, heic)?
pub fn needs_ffmpeg(files: &[PathBuf], target: Option<&str>) -> bool {
    files.iter().any(|f| match formats::kind_of(f) {
        Some(Kind::Video) | Some(Kind::Audio) => true,
        Some(Kind::Image) => !imaging::natively_readable(f) || target == Some("avif"),
        None => false,
    })
}
